//! Worker implementation for processing jobs.

use crate::config::{RetryConfig, WorkerConfig};
use crate::job::{Job, JobResult, JobType};
use crate::queue::JobQueue;
use anyhow::Result;
use fcp_settings::client::Settings;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::timeout;
use tracing::{debug, error, info, warn};

/// Worker pool for processing jobs
pub struct WorkerPool {
    queue: Arc<JobQueue>,
    /// Read per job: the poll interval and job timeout are live
    /// (`docs/CONFIGURATION_IN_DATABASE.md` C8), and the count too
    /// (`docs/LIVE_SETTINGS.md` L4): see [`WorkerPool::resize`].
    config: Settings<WorkerConfig>,
    retry_config: Settings<RetryConfig>,
    active_workers: Arc<AtomicUsize>,
    shutdown: Arc<AtomicBool>,
    /// The workers running, by number.
    running: Arc<parking_lot::Mutex<std::collections::BTreeSet<usize>>>,
    /// How many workers are wanted: set by [`WorkerPool::resize_to`] from
    /// the change that asked for it, so the workers and the pool never
    /// judge by two different readings of the settings.
    wanted: Arc<AtomicUsize>,
}

impl WorkerPool {
    /// Create a new worker pool
    pub fn new(
        queue: JobQueue,
        config: Settings<WorkerConfig>,
        retry_config: Settings<RetryConfig>,
    ) -> Self {
        Self {
            queue: Arc::new(queue),
            config,
            retry_config,
            active_workers: Arc::new(AtomicUsize::new(0)),
            shutdown: Arc::new(AtomicBool::new(false)),
            running: Arc::new(parking_lot::Mutex::new(std::collections::BTreeSet::new())),
            wanted: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Start the worker pool
    pub async fn start(&self) -> Vec<tokio::task::JoinHandle<()>> {
        let count = self.config.get().count;
        info!(worker_count = count, "Starting worker pool");
        let handles = self.resize_to(count);
        info!("Worker pool started");
        handles
    }

    /// Run `count` workers: those numbered at or past it finish the job in
    /// hand and leave; missing ones below it are started. Returns the new
    /// workers' handles.
    pub fn resize_to(&self, count: usize) -> Vec<tokio::task::JoinHandle<()>> {
        self.wanted.store(count, Ordering::SeqCst);
        if self.shutdown.load(Ordering::SeqCst) {
            return Vec::new();
        }
        let mut running = self.running.lock();
        let mut handles = Vec::new();
        for worker_id in 0..count {
            if !running.insert(worker_id) {
                continue;
            }
            let worker = Worker {
                id: worker_id,
                queue: self.queue.clone(),
                config: self.config.clone(),
                retry_config: self.retry_config.clone(),
                wanted: self.wanted.clone(),
                active_workers: self.active_workers.clone(),
                shutdown: self.shutdown.clone(),
            };
            let running = self.running.clone();
            handles.push(tokio::spawn(async move {
                worker.run().await;
                running.lock().remove(&worker.id);
            }));
        }
        handles
    }

    /// How many workers are running.
    pub fn worker_count(&self) -> usize {
        self.running.lock().len()
    }

    /// Shutdown the worker pool
    pub async fn shutdown(&self, timeout_duration: Duration) {
        info!("Shutting down worker pool");
        self.shutdown.store(true, Ordering::SeqCst);

        // Wait for workers to finish with timeout
        let start = std::time::Instant::now();
        while self.active_workers.load(Ordering::SeqCst) > 0 {
            if start.elapsed() > timeout_duration {
                warn!("Worker shutdown timeout reached, forcing shutdown");
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }

        info!("Worker pool shutdown complete");
    }

    /// Get number of active workers
    pub fn active_workers(&self) -> usize {
        self.active_workers.load(Ordering::SeqCst)
    }
}

/// Individual worker
struct Worker {
    id: usize,
    queue: Arc<JobQueue>,
    config: Settings<WorkerConfig>,
    retry_config: Settings<RetryConfig>,
    wanted: Arc<AtomicUsize>,
    active_workers: Arc<AtomicUsize>,
    shutdown: Arc<AtomicBool>,
}

impl Worker {
    /// Run the worker loop
    async fn run(&self) {
        info!(worker_id = self.id, "Worker started");

        loop {
            // Check for shutdown signal
            if self.shutdown.load(Ordering::SeqCst) {
                info!(worker_id = self.id, "Worker received shutdown signal");
                break;
            }
            // Fewer workers wanted: this one leaves between jobs.
            if self.id >= self.wanted.load(Ordering::SeqCst) {
                info!(worker_id = self.id, "Worker count lowered: worker stopped");
                break;
            }

            // Try to dequeue a job
            match self.queue.dequeue().await {
                Ok(Some(mut job)) => {
                    self.active_workers.fetch_add(1, Ordering::SeqCst);

                    debug!(
                        worker_id = self.id,
                        job_id = %job.id,
                        job_type = %job.job_type,
                        "Processing job"
                    );

                    // Process job with timeout
                    let job_timeout = self.config.get().job_timeout;
                    let result = timeout(job_timeout, self.process_job(&job)).await;

                    match result {
                        Ok(Ok(job_result)) => {
                            self.handle_job_result(&mut job, job_result).await;
                        }
                        Ok(Err(e)) => {
                            error!(
                                worker_id = self.id,
                                job_id = %job.id,
                                error = %e,
                                "Job processing error"
                            );
                            job.mark_failed(format!("Processing error: {}", e));
                            let _ = self.queue.fail_job(&job).await;
                        }
                        Err(_) => {
                            error!(
                                worker_id = self.id,
                                job_id = %job.id,
                                timeout_secs = job_timeout.as_secs(),
                                "Job processing timeout"
                            );
                            job.mark_failed(format!(
                                "Timeout after {} seconds",
                                job_timeout.as_secs()
                            ));
                            let _ = self.queue.fail_job(&job).await;
                        }
                    }

                    self.active_workers.fetch_sub(1, Ordering::SeqCst);
                }
                Ok(None) => {
                    // No jobs available, sleep before polling again
                    debug!(worker_id = self.id, "No jobs available, sleeping");
                    tokio::time::sleep(self.config.get().poll_interval).await;
                }
                Err(e) => {
                    error!(
                        worker_id = self.id,
                        error = %e,
                        "Failed to dequeue job"
                    );
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }

        info!(worker_id = self.id, "Worker stopped");
    }

    /// Process a job
    async fn process_job(&self, job: &Job) -> Result<JobResult> {
        match job.job_type {
            JobType::RecordingProcessing => self.process_recording(job).await,
            JobType::WebhookDelivery => self.process_webhook(job).await,
            JobType::CleanupTask => self.process_cleanup(job).await,
            JobType::Custom => self.process_custom(job).await,
        }
    }

    /// Handle job result
    async fn handle_job_result(&self, job: &mut Job, result: JobResult) {
        match result {
            JobResult::Success(data) => {
                job.mark_completed(data);
                if let Err(e) = self.queue.complete_job(job).await {
                    error!(job_id = %job.id, error = %e, "Failed to mark job as completed");
                }
            }
            JobResult::Failure(error) => {
                job.mark_failed(error);
                if let Err(e) = self.queue.fail_job(job).await {
                    error!(job_id = %job.id, error = %e, "Failed to mark job as failed");
                }
            }
            JobResult::Retry(reason) => {
                if job.can_retry() {
                    // Calculate retry delay with exponential backoff
                    let delay = self.calculate_retry_delay(job.retry_count);
                    let retry_at = chrono::Utc::now() + chrono::Duration::from_std(delay).unwrap();

                    job.mark_retrying(retry_at);

                    if let Err(e) = self.queue.retry_job(job).await {
                        error!(job_id = %job.id, error = %e, "Failed to schedule job retry");
                    }
                } else {
                    job.mark_failed(format!("Max retries exceeded: {}", reason));
                    if let Err(e) = self.queue.fail_job(job).await {
                        error!(job_id = %job.id, error = %e, "Failed to mark job as failed");
                    }
                }
            }
        }
    }

    /// Calculate retry delay with exponential backoff
    fn calculate_retry_delay(&self, retry_count: u32) -> Duration {
        let retry = self.retry_config.get();
        let delay =
            retry.initial_delay.as_secs_f64() * retry.backoff_multiplier.powi(retry_count as i32);

        Duration::from_secs_f64(delay.min(retry.max_delay.as_secs_f64()))
    }

    /// Process recording job by validating the recording file and returning metadata.
    async fn process_recording(&self, job: &Job) -> Result<JobResult> {
        let path = match job.payload.get("path").and_then(|v| v.as_str()) {
            Some(path) => path,
            None => return Ok(JobResult::failure("Missing recording path in payload")),
        };

        let metadata = match tokio::fs::metadata(path).await {
            Ok(metadata) => metadata,
            Err(e) => {
                warn!(job_id = %job.id, path = %path, error = %e, "Recording file unavailable");
                return Ok(JobResult::retry(format!(
                    "Recording file unavailable: {}",
                    e
                )));
            }
        };

        if !metadata.is_file() {
            return Ok(JobResult::failure("Recording path is not a file"));
        }

        let delete_after_processing = job
            .payload
            .get("delete_after_processing")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        if delete_after_processing {
            if let Err(e) = tokio::fs::remove_file(path).await {
                warn!(job_id = %job.id, path = %path, error = %e, "Failed to remove processed recording");
                return Ok(JobResult::retry(format!(
                    "Recording processed but cleanup failed: {}",
                    e
                )));
            }
        }

        Ok(JobResult::success_with_data(serde_json::json!({
            "path": path,
            "size_bytes": metadata.len(),
            "readonly": metadata.permissions().readonly(),
            "deleted_after_processing": delete_after_processing,
        })))
    }

    /// Process webhook job — delivers HTTP POST to the configured URL.
    async fn process_webhook(&self, job: &Job) -> Result<JobResult> {
        let url = match job.payload.get("url").and_then(|v| v.as_str()) {
            Some(u) => u,
            None => return Ok(JobResult::failure("Missing webhook URL in payload")),
        };
        let payload = match job.payload.get("payload") {
            Some(p) => p.to_string(),
            None => return Ok(JobResult::failure("Missing webhook payload")),
        };

        info!(job_id = %job.id, url = %url, "Delivering webhook");

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| anyhow::anyhow!("Failed to create HTTP client: {}", e))?;

        match client
            .post(url)
            .header("Content-Type", "application/json")
            .header("User-Agent", "FCP-Webhook/1.0")
            .body(payload)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() || resp.status().is_redirection() => {
                info!(job_id = %job.id, status = %resp.status(), "Webhook delivered");
                Ok(JobResult::success_with_data(serde_json::json!({
                    "webhook_delivered": true,
                    "url": url,
                    "status": resp.status().as_u16(),
                })))
            }
            Ok(resp) => {
                let status = resp.status().as_u16();
                warn!(job_id = %job.id, status, "Webhook delivery failed");
                Ok(JobResult::retry(format!(
                    "Webhook returned HTTP {}",
                    status
                )))
            }
            Err(e) => {
                warn!(job_id = %job.id, error = %e, "Webhook delivery error");
                Ok(JobResult::retry(format!("Webhook error: {}", e)))
            }
        }
    }

    /// Process cleanup job for old completed/failed queue entries.
    async fn process_cleanup(&self, job: &Job) -> Result<JobResult> {
        let retention_days = job
            .payload
            .get("retention_days")
            .and_then(|v| v.as_i64())
            .unwrap_or(30);

        if retention_days < 1 {
            return Ok(JobResult::failure("retention_days must be >= 1"));
        }

        let removed = self.queue.cleanup_old_jobs(retention_days).await?;
        info!(
            job_id = %job.id,
            retention_days,
            removed,
            "Cleanup job completed"
        );

        Ok(JobResult::success_with_data(serde_json::json!({
            "retention_days": retention_days,
            "removed_jobs": removed,
        })))
    }

    /// Process custom job as a generic passthrough task with audit-friendly output.
    async fn process_custom(&self, job: &Job) -> Result<JobResult> {
        let operation = job
            .payload
            .get("operation")
            .and_then(|v| v.as_str())
            .unwrap_or("custom");

        info!(job_id = %job.id, operation = %operation, "Custom job completed");
        Ok(JobResult::success_with_data(serde_json::json!({
            "operation": operation,
            "accepted": true,
            "payload": job.payload.clone(),
        })))
    }
}
