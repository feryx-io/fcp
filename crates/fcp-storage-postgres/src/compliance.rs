//! PostgreSQL implementation of [`ComplianceStore`]: retention/consent
//! policies, the admin audit log, and retention run reports (migration 051).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use fcp_core::compliance::{
    AuditEvent, AuditQuery, CompliancePolicy, ComplianceStore, ConsentFailureAction, DeletionQuery,
    DeletionRecord, PendingFileDeletion, RecordingConsentMode, RetentionReport,
};
use fcp_core::TenantId;
use sqlx::{Pool, Postgres, Row};
use std::str::FromStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn to_datetime(st: SystemTime) -> DateTime<Utc> {
    let d = st.duration_since(UNIX_EPOCH).unwrap_or_default();
    DateTime::from_timestamp(d.as_secs() as i64, d.subsec_nanos()).unwrap_or_default()
}

/// A stored time to the microsecond Postgres keeps: a keyset cursor built
/// from a row read back must bound that row exactly, or a page skips the
/// rows later in the same second.
fn to_system_time(dt: DateTime<Utc>) -> SystemTime {
    if dt.timestamp() < 0 {
        return UNIX_EPOCH;
    }
    UNIX_EPOCH + Duration::new(dt.timestamp() as u64, dt.timestamp_subsec_nanos())
}

/// Whether a live row names the file at `path` (an SQL expression): a call
/// or conference recording, a file in a webinar's stream (whose row names
/// its directory), a voicemail message or greeting, a prompt, a profile
/// picture.
fn referenced_sql(path: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM call_recordings WHERE path = {path})
         OR EXISTS (SELECT 1 FROM conference_recordings WHERE path = {path})
         OR EXISTS (SELECT 1 FROM conference_recordings
                    WHERE kind = 'stream' AND starts_with({path}, path || '/'))
         OR EXISTS (SELECT 1 FROM voicemail_messages WHERE recording_path = {path})
         OR EXISTS (SELECT 1 FROM voicemail_greetings WHERE audio_path = {path})
         OR EXISTS (SELECT 1 FROM prompts WHERE audio_path = {path})
         OR EXISTS (SELECT 1 FROM users WHERE profile_picture IN ({path}, regexp_replace({path}, '^.*/', '')))"
    )
}

#[derive(Clone)]
pub struct PostgresComplianceStore {
    pool: crate::PoolGate,
}

impl PostgresComplianceStore {
    pub fn new(pool: impl Into<crate::PoolGate>) -> Self {
        Self { pool: pool.into() }
    }

    fn pool(&self) -> &Pool<Postgres> {
        self.pool.pool()
    }

    fn row_to_audit(row: sqlx::postgres::PgRow) -> anyhow::Result<AuditEvent> {
        let tenant: Option<String> = row.try_get("tenant_id")?;
        let status: i32 = row.try_get("status")?;
        let occurred_at: DateTime<Utc> = row.try_get("occurred_at")?;
        Ok(AuditEvent {
            id: row.try_get("id")?,
            tenant_id: tenant.map(|t| TenantId::from_str(&t)).transpose()?,
            actor_tenant_id: row
                .try_get::<Option<String>, _>("actor_tenant_id")?
                .map(|t| TenantId::from_str(&t))
                .transpose()?,
            actor: row.try_get("actor")?,
            actor_kind: row.try_get("actor_kind")?,
            method: row.try_get("method")?,
            path: row.try_get("path")?,
            status: status as u16,
            action: row.try_get("action")?,
            detail: row.try_get("detail")?,
            source_ip: row.try_get("source_ip")?,
            api_request_id: row.try_get("api_request_id")?,
            occurred_at: to_system_time(occurred_at),
        })
    }
}

#[async_trait]
impl ComplianceStore for PostgresComplianceStore {
    async fn get_compliance_policy(
        &self,
        tenant_id: &TenantId,
    ) -> anyhow::Result<Option<CompliancePolicy>> {
        let row = sqlx::query(
            "SELECT cdr_retention_days, sip_trace_retention_days, flow_trace_retention_days,
                    recording_retention_days, audit_retention_days, voicemail_retention_days,
                    conference_chat_retention_days, cdr_archive_required,
                    webinar_question_retention_days, webinar_registrant_retention_days,
                    recording_consent, recording_consent_prompt_id, updated_at,
                    recording_consent_on_failure, recording_notice_interval_secs,
                    subject_request_days, cdr_erasure, recording_destinations
             FROM compliance_policies WHERE tenant_id = $1",
        )
        .bind(tenant_id.to_string())
        .fetch_optional(self.pool())
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let days = |col: &str| -> anyhow::Result<Option<u32>> {
            let v: Option<i32> = row.try_get(col)?;
            Ok(v.and_then(|d| u32::try_from(d).ok()))
        };
        let consent: String = row.try_get("recording_consent")?;
        let updated_at: DateTime<Utc> = row.try_get("updated_at")?;
        Ok(Some(CompliancePolicy {
            tenant_id: *tenant_id,
            cdr_retention_days: days("cdr_retention_days")?,
            sip_trace_retention_days: days("sip_trace_retention_days")?,
            flow_trace_retention_days: days("flow_trace_retention_days")?,
            recording_retention_days: days("recording_retention_days")?,
            audit_retention_days: days("audit_retention_days")?,
            voicemail_retention_days: days("voicemail_retention_days")?,
            conference_chat_retention_days: days("conference_chat_retention_days")?,
            webinar_question_retention_days: days("webinar_question_retention_days")?,
            webinar_registrant_retention_days: days("webinar_registrant_retention_days")?,
            cdr_archive_required: row.try_get("cdr_archive_required")?,
            recording_consent: if consent == "announce" {
                RecordingConsentMode::Announce
            } else {
                RecordingConsentMode::None
            },
            recording_consent_prompt_id: row.try_get("recording_consent_prompt_id")?,
            recording_consent_on_failure: ConsentFailureAction::parse(
                &row.try_get::<String, _>("recording_consent_on_failure")?,
            )
            .unwrap_or_default(),
            recording_notice_interval_secs: days("recording_notice_interval_secs")?,
            subject_request_days: days("subject_request_days")?
                .unwrap_or(fcp_core::subject_request::DEFAULT_REQUEST_DAYS),
            cdr_erasure: fcp_core::compliance::CdrErasure::parse(
                &row.try_get::<String, _>("cdr_erasure")?,
            )
            .unwrap_or_default(),
            recording_destinations: {
                let names: Vec<String> = row.try_get("recording_destinations")?;
                let parsed: Vec<_> = names
                    .iter()
                    .filter_map(|n| fcp_core::recording::RecordingDestination::parse(n))
                    .collect();
                if parsed.is_empty() {
                    fcp_core::recording::default_recording_destinations()
                } else {
                    parsed
                }
            },
            updated_at: to_system_time(updated_at),
        }))
    }

    async fn put_compliance_policy(&self, policy: &CompliancePolicy) -> anyhow::Result<()> {
        let days = |d: Option<u32>| d.map(|v| v as i32);
        sqlx::query(
            "INSERT INTO compliance_policies
                (tenant_id, cdr_retention_days, sip_trace_retention_days,
                 flow_trace_retention_days, recording_retention_days, audit_retention_days,
                 recording_consent, recording_consent_prompt_id, updated_at, cdr_archive_required,
                 voicemail_retention_days, recording_consent_on_failure,
                 recording_notice_interval_secs, subject_request_days, cdr_erasure,
                 conference_chat_retention_days, webinar_question_retention_days,
                 webinar_registrant_retention_days, recording_destinations)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16,
                     $17, $18, $19)
             ON CONFLICT (tenant_id) DO UPDATE SET
                cdr_retention_days = EXCLUDED.cdr_retention_days,
                sip_trace_retention_days = EXCLUDED.sip_trace_retention_days,
                flow_trace_retention_days = EXCLUDED.flow_trace_retention_days,
                recording_retention_days = EXCLUDED.recording_retention_days,
                audit_retention_days = EXCLUDED.audit_retention_days,
                recording_consent = EXCLUDED.recording_consent,
                recording_consent_prompt_id = EXCLUDED.recording_consent_prompt_id,
                updated_at = EXCLUDED.updated_at,
                cdr_archive_required = EXCLUDED.cdr_archive_required,
                voicemail_retention_days = EXCLUDED.voicemail_retention_days,
                recording_consent_on_failure = EXCLUDED.recording_consent_on_failure,
                recording_notice_interval_secs = EXCLUDED.recording_notice_interval_secs,
                subject_request_days = EXCLUDED.subject_request_days,
                cdr_erasure = EXCLUDED.cdr_erasure,
                conference_chat_retention_days = EXCLUDED.conference_chat_retention_days,
                webinar_question_retention_days = EXCLUDED.webinar_question_retention_days,
                webinar_registrant_retention_days = EXCLUDED.webinar_registrant_retention_days,
                recording_destinations = EXCLUDED.recording_destinations",
        )
        .bind(policy.tenant_id.to_string())
        .bind(days(policy.cdr_retention_days))
        .bind(days(policy.sip_trace_retention_days))
        .bind(days(policy.flow_trace_retention_days))
        .bind(days(policy.recording_retention_days))
        .bind(days(policy.audit_retention_days))
        .bind(policy.recording_consent.to_string())
        .bind(&policy.recording_consent_prompt_id)
        .bind(to_datetime(policy.updated_at))
        .bind(policy.cdr_archive_required)
        .bind(days(policy.voicemail_retention_days))
        .bind(policy.recording_consent_on_failure.as_str())
        .bind(days(policy.recording_notice_interval_secs))
        .bind(policy.subject_request_days as i32)
        .bind(policy.cdr_erasure.as_str())
        .bind(days(policy.conference_chat_retention_days))
        .bind(days(policy.webinar_question_retention_days))
        .bind(days(policy.webinar_registrant_retention_days))
        .bind(
            policy
                .recording_destinations
                .iter()
                .map(|d| d.as_str().to_string())
                .collect::<Vec<_>>(),
        )
        .execute(self.pool())
        .await?;
        Ok(())
    }

    async fn record_audit_event(&self, event: &AuditEvent) -> anyhow::Result<i64> {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO admin_audit_log
                (tenant_id, actor, actor_kind, method, path, status, action, detail,
                 source_ip, occurred_at, actor_tenant_id, api_request_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
             RETURNING id",
        )
        .bind(event.tenant_id.map(|t| t.to_string()))
        .bind(&event.actor)
        .bind(&event.actor_kind)
        .bind(&event.method)
        .bind(&event.path)
        .bind(i32::from(event.status))
        .bind(&event.action)
        .bind(&event.detail)
        .bind(&event.source_ip)
        .bind(to_datetime(event.occurred_at))
        .bind(event.actor_tenant_id.map(|t| t.to_string()))
        .bind(&event.api_request_id)
        .fetch_one(self.pool())
        .await?;
        Ok(id)
    }

    async fn list_audit_events(&self, query: &AuditQuery) -> anyhow::Result<Vec<AuditEvent>> {
        let mut sql = String::from(
            "SELECT id, tenant_id, actor, actor_kind, method, path, status, action, detail,
                    source_ip, occurred_at, actor_tenant_id, api_request_id
             FROM admin_audit_log WHERE 1 = 1",
        );
        let mut n = 0;
        let mut next = || {
            n += 1;
            n
        };
        if query.tenant_id.is_some() {
            sql.push_str(&format!(" AND tenant_id = ${}", next()));
        } else if query.platform_only {
            sql.push_str(" AND tenant_id IS NULL");
        }
        if query.actor.is_some() {
            sql.push_str(&format!(" AND actor = ${}", next()));
        }
        if query.action_prefix.is_some() {
            sql.push_str(&format!(" AND action LIKE ${}", next()));
        }
        if query.since.is_some() {
            sql.push_str(&format!(" AND occurred_at >= ${}", next()));
        }
        if query.until.is_some() {
            sql.push_str(&format!(" AND occurred_at < ${}", next()));
        }
        if query.api_request_id.is_some() {
            sql.push_str(&format!(" AND api_request_id = ${}", next()));
        }
        if query.before.is_some() {
            let (at, id) = (next(), next());
            sql.push_str(&format!(" AND (occurred_at, id) < (${at}, ${id})"));
        }
        sql.push_str(" ORDER BY occurred_at DESC, id DESC LIMIT ");
        sql.push_str(&query.limit.clamp(1, 1000).to_string());

        let mut q = sqlx::query(sqlx::AssertSqlSafe(&*sql));
        if let Some(t) = &query.tenant_id {
            q = q.bind(t.to_string());
        }
        if let Some(a) = &query.actor {
            q = q.bind(a.clone());
        }
        if let Some(p) = &query.action_prefix {
            q = q.bind(format!("{p}%"));
        }
        if let Some(since) = query.since {
            q = q.bind(to_datetime(since));
        }
        if let Some(until) = query.until {
            q = q.bind(to_datetime(until));
        }
        if let Some(request) = &query.api_request_id {
            q = q.bind(request.clone());
        }
        if let Some((at, id)) = query.before {
            q = q.bind(to_datetime(at)).bind(id);
        }
        let rows = q.fetch_all(self.pool()).await?;
        rows.into_iter().map(Self::row_to_audit).collect()
    }

    async fn delete_audit_events_before(
        &self,
        tenant_id: &TenantId,
        before: SystemTime,
    ) -> anyhow::Result<u64> {
        Ok(crate::deletion::execute(
            self.pool(),
            sqlx::query(
                "DELETE FROM admin_audit_log
                 WHERE tenant_id = $1 AND occurred_at < $2
                   AND fcp_audit_event_hold(tenant_id, occurred_at, actor) IS NULL",
            )
            .bind(tenant_id.to_string())
            .bind(to_datetime(before)),
        )
        .await?)
    }

    async fn delete_conference_chat_before(
        &self,
        tenant_id: &TenantId,
        before: SystemTime,
    ) -> anyhow::Result<u64> {
        Ok(crate::deletion::execute(
            self.pool(),
            sqlx::query(
                "DELETE FROM conference_chat
                 WHERE tenant_id = $1 AND sent_at < $2
                   AND fcp_conference_chat_hold(tenant_id, sent_at, sender_address, sender_name)
                       IS NULL",
            )
            .bind(tenant_id.to_string())
            .bind(to_datetime(before)),
        )
        .await?)
    }

    async fn delete_webinar_questions_before(
        &self,
        tenant_id: &TenantId,
        before: SystemTime,
    ) -> anyhow::Result<u64> {
        Ok(crate::deletion::execute(
            self.pool(),
            sqlx::query(
                "DELETE FROM webinar_questions
                 WHERE tenant_id = $1 AND asked_at < $2
                   AND fcp_webinar_question_hold(tenant_id, asked_at, asker_address, asker_name)
                       IS NULL",
            )
            .bind(tenant_id.to_string())
            .bind(to_datetime(before)),
        )
        .await?)
    }

    async fn delete_webinar_registrants_before(
        &self,
        tenant_id: &TenantId,
        before: SystemTime,
    ) -> anyhow::Result<u64> {
        Ok(crate::deletion::execute(
            self.pool(),
            sqlx::query(
                "DELETE FROM webinar_registrants
                 WHERE tenant_id = $1 AND created_at < $2
                   AND fcp_webinar_registrant_hold(tenant_id, created_at, email, name) IS NULL",
            )
            .bind(tenant_id.to_string())
            .bind(to_datetime(before)),
        )
        .await?)
    }

    async fn record_retention_run(&self, report: &RetentionReport) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO retention_runs
                (tenant_id, ran_at, cdrs_deleted, sip_traces_deleted, flow_traces_deleted,
                 recordings_deleted, conference_recordings_deleted, audit_events_deleted,
                 errors, voicemail_messages_deleted, held, conference_chat_deleted,
                 webinar_questions_deleted, webinar_registrants_deleted,
                 email_deliveries_deleted)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
        )
        .bind(report.tenant_id.to_string())
        .bind(to_datetime(report.ran_at))
        .bind(report.cdrs_deleted as i64)
        .bind(report.sip_traces_deleted as i64)
        .bind(report.flow_traces_deleted as i64)
        .bind(report.recordings_deleted as i64)
        .bind(report.conference_recordings_deleted as i64)
        .bind(report.audit_events_deleted as i64)
        .bind(&report.errors)
        .bind(report.voicemail_messages_deleted as i64)
        .bind(serde_json::to_value(&report.held)?)
        .bind(report.conference_chat_deleted as i64)
        .bind(report.webinar_questions_deleted as i64)
        .bind(report.webinar_registrants_deleted as i64)
        .bind(report.email_deliveries_deleted as i64)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    async fn list_deletions(&self, query: &DeletionQuery) -> anyhow::Result<Vec<DeletionRecord>> {
        let mut sql = String::from(
            "SELECT id, tenant_id, class, item, detail, cause, actor, request_id,
                    api_request_id, via, deleted_at
             FROM deletion_log WHERE 1=1",
        );
        let mut n = 0;
        let mut next = || {
            n += 1;
            n
        };
        if query.tenant_id.is_some() {
            sql.push_str(&format!(" AND tenant_id = ${}", next()));
        }
        if query.class.is_some() {
            sql.push_str(&format!(" AND class = ${}", next()));
        }
        if query.since.is_some() {
            sql.push_str(&format!(" AND deleted_at >= ${}", next()));
        }
        if query.until.is_some() {
            sql.push_str(&format!(" AND deleted_at < ${}", next()));
        }
        if query.request_id.is_some() {
            sql.push_str(&format!(" AND request_id = ${}", next()));
        }
        if query.api_request_id.is_some() {
            sql.push_str(&format!(" AND api_request_id = ${}", next()));
        }
        if query.before.is_some() {
            let (at, id) = (next(), next());
            sql.push_str(&format!(" AND (deleted_at, id) < (${at}, ${id})"));
        }
        sql.push_str(&format!(
            " ORDER BY deleted_at DESC, id DESC LIMIT ${}",
            next()
        ));
        let mut q = sqlx::query(sqlx::AssertSqlSafe(&*sql));
        if let Some(t) = &query.tenant_id {
            q = q.bind(t.to_string());
        }
        if let Some(c) = &query.class {
            q = q.bind(c);
        }
        if let Some(since) = query.since {
            q = q.bind(to_datetime(since));
        }
        if let Some(until) = query.until {
            q = q.bind(to_datetime(until));
        }
        if let Some(request) = &query.request_id {
            q = q.bind(request);
        }
        if let Some(request) = &query.api_request_id {
            q = q.bind(request);
        }
        if let Some((at, id)) = query.before {
            q = q.bind(to_datetime(at)).bind(id);
        }
        q = q.bind(query.limit.clamp(1, 1000) as i64);
        q.fetch_all(self.pool())
            .await?
            .into_iter()
            .map(|row| {
                let tenant: Option<String> = row.try_get("tenant_id")?;
                let at: DateTime<Utc> = row.try_get("deleted_at")?;
                Ok(DeletionRecord {
                    id: row.try_get("id")?,
                    tenant_id: tenant.and_then(|t| TenantId::from_str(&t).ok()),
                    class: row.try_get("class")?,
                    item: row.try_get("item")?,
                    detail: row.try_get("detail")?,
                    cause: row.try_get("cause")?,
                    actor: row.try_get("actor")?,
                    request_id: row.try_get("request_id")?,
                    api_request_id: row.try_get("api_request_id")?,
                    via: row.try_get("via")?,
                    deleted_at: to_system_time(at),
                })
            })
            .collect()
    }

    async fn record_deletion(&self, record: &DeletionRecord) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO deletion_log (tenant_id, class, item, detail, cause, actor, deleted_at,
                                       request_id, api_request_id, via)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(record.tenant_id.map(|t| t.to_string()))
        .bind(&record.class)
        .bind(&record.item)
        .bind(&record.detail)
        .bind(&record.cause)
        .bind(&record.actor)
        .bind(to_datetime(record.deleted_at))
        .bind(&record.request_id)
        .bind(&record.api_request_id)
        .bind(&record.via)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    async fn due_file_deletions(&self, limit: usize) -> anyhow::Result<Vec<PendingFileDeletion>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT p.id, p.tenant_id, p.class, p.path, p.attempts, p.site_id,
                    ({REFERENCED}) AS still_referenced
             FROM pending_file_deletions p
             WHERE p.next_attempt_at <= now()
             ORDER BY p.next_attempt_at, p.id
             LIMIT $1",
            REFERENCED = referenced_sql("p.path")
        )))
        .bind(limit.clamp(1, 10_000) as i64)
        .fetch_all(self.pool())
        .await?;
        rows.into_iter()
            .map(|row| {
                let tenant: Option<String> = row.try_get("tenant_id")?;
                let attempts: i32 = row.try_get("attempts")?;
                Ok(PendingFileDeletion {
                    id: row.try_get("id")?,
                    tenant_id: tenant.and_then(|t| TenantId::from_str(&t).ok()),
                    class: row.try_get("class")?,
                    path: row.try_get("path")?,
                    site_id: row
                        .try_get::<Option<String>, _>("site_id")?
                        .and_then(|s| fcp_core::SiteId::from_str(&s).ok()),
                    attempts: attempts.max(0) as u32,
                    still_referenced: row.try_get("still_referenced")?,
                })
            })
            .collect()
    }

    async fn deletions_after(
        &self,
        after: i64,
        limit: usize,
    ) -> anyhow::Result<Vec<DeletionRecord>> {
        sqlx::query(
            "SELECT id, tenant_id, class, item, detail, cause, actor, request_id,
                    api_request_id, via, deleted_at
             FROM deletion_log WHERE id > $1 ORDER BY id LIMIT $2",
        )
        .bind(after)
        .bind(limit.clamp(1, 10_000) as i64)
        .fetch_all(self.pool())
        .await?
        .into_iter()
        .map(|row| {
            let tenant: Option<String> = row.try_get("tenant_id")?;
            let at: DateTime<Utc> = row.try_get("deleted_at")?;
            Ok(DeletionRecord {
                id: row.try_get("id")?,
                tenant_id: tenant.and_then(|t| TenantId::from_str(&t).ok()),
                class: row.try_get("class")?,
                item: row.try_get("item")?,
                detail: row.try_get("detail")?,
                cause: row.try_get("cause")?,
                actor: row.try_get("actor")?,
                request_id: row.try_get("request_id")?,
                api_request_id: row.try_get("api_request_id")?,
                via: row.try_get("via")?,
                deleted_at: to_system_time(at),
            })
        })
        .collect()
    }

    async fn file_deletion_done(&self, id: i64) -> anyhow::Result<()> {
        sqlx::query("DELETE FROM pending_file_deletions WHERE id = $1")
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    async fn file_deletion_failed(
        &self,
        id: i64,
        error: &str,
        retry_in: Duration,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "UPDATE pending_file_deletions
             SET attempts = attempts + 1, last_error = $2,
                 next_attempt_at = now() + make_interval(secs => $3)
             WHERE id = $1",
        )
        .bind(id)
        .bind(error)
        .bind(retry_in.as_secs_f64())
        .execute(self.pool())
        .await?;
        Ok(())
    }

    async fn referenced_paths(&self, paths: &[String]) -> anyhow::Result<Vec<String>> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT p FROM unnest($1::text[]) AS p WHERE {}",
            referenced_sql("p")
        )))
        .bind(paths)
        .fetch_all(self.pool())
        .await?)
    }

    async fn create_subject_request(
        &self,
        request: &fcp_core::subject_request::SubjectRequest,
    ) -> anyhow::Result<()> {
        crate::subject_requests::create(self.pool(), request).await
    }

    async fn get_subject_request(
        &self,
        tenant_id: &TenantId,
        id: &fcp_core::SubjectRequestId,
    ) -> anyhow::Result<Option<fcp_core::subject_request::SubjectRequest>> {
        crate::subject_requests::get(self.pool(), tenant_id, id).await
    }

    async fn list_subject_requests(
        &self,
        tenant_id: &TenantId,
        status: Option<fcp_core::subject_request::SubjectRequestStatus>,
        limit: usize,
    ) -> anyhow::Result<Vec<fcp_core::subject_request::SubjectRequest>> {
        crate::subject_requests::list(self.pool(), tenant_id, status, limit).await
    }

    async fn claim_subject_request(
        &self,
    ) -> anyhow::Result<Option<fcp_core::subject_request::SubjectRequest>> {
        crate::subject_requests::claim(self.pool()).await
    }

    async fn update_subject_request(
        &self,
        request: &fcp_core::subject_request::SubjectRequest,
    ) -> anyhow::Result<()> {
        crate::subject_requests::update(self.pool(), request).await
    }

    async fn requeue_running_subject_requests(&self) -> anyhow::Result<u64> {
        crate::subject_requests::requeue_running(self.pool()).await
    }

    async fn expired_subject_bundles(
        &self,
        now: SystemTime,
    ) -> anyhow::Result<Vec<fcp_core::subject_request::SubjectRequest>> {
        crate::subject_requests::expired_bundles(self.pool(), now).await
    }

    async fn subject_request_counts(
        &self,
        now: SystemTime,
    ) -> anyhow::Result<Vec<(String, u64, u64)>> {
        crate::subject_requests::counts(self.pool(), now).await
    }

    async fn place_hold(&self, hold: &fcp_core::legal_hold::LegalHold) -> anyhow::Result<()> {
        crate::holds::place(self.pool(), hold).await
    }

    async fn get_hold(
        &self,
        tenant_id: &TenantId,
        id: &fcp_core::LegalHoldId,
    ) -> anyhow::Result<Option<fcp_core::legal_hold::LegalHold>> {
        crate::holds::get(self.pool(), tenant_id, id).await
    }

    async fn list_holds(
        &self,
        tenant_id: &TenantId,
        include_released: bool,
    ) -> anyhow::Result<Vec<fcp_core::legal_hold::LegalHold>> {
        crate::holds::list(self.pool(), tenant_id, include_released).await
    }

    async fn release_hold(
        &self,
        tenant_id: &TenantId,
        id: &fcp_core::LegalHoldId,
        release: &fcp_core::legal_hold::HoldRelease,
    ) -> anyhow::Result<bool> {
        crate::holds::release(self.pool(), tenant_id, id, release).await
    }

    async fn held_counts(
        &self,
        tenant_id: &TenantId,
        id: &fcp_core::LegalHoldId,
    ) -> anyhow::Result<Vec<(fcp_core::legal_hold::DataClass, Option<u64>)>> {
        crate::holds::counts(self.pool(), tenant_id, id).await
    }

    async fn hold_on(
        &self,
        tenant_id: &TenantId,
        class: fcp_core::legal_hold::DataClass,
        item: &str,
    ) -> anyhow::Result<Option<fcp_core::LegalHoldId>> {
        crate::holds::hold_on(self.pool(), tenant_id, class, item).await
    }

    async fn held_before(
        &self,
        tenant_id: &TenantId,
        class: fcp_core::legal_hold::DataClass,
        before: SystemTime,
    ) -> anyhow::Result<u64> {
        crate::holds::held_before(self.pool(), tenant_id, class, before).await
    }

    async fn list_retention_runs(
        &self,
        tenant_id: &TenantId,
        limit: usize,
    ) -> anyhow::Result<Vec<RetentionReport>> {
        let rows = sqlx::query(
            "SELECT ran_at, cdrs_deleted, sip_traces_deleted, flow_traces_deleted,
                    recordings_deleted, conference_recordings_deleted, audit_events_deleted,
                    errors, voicemail_messages_deleted, held, conference_chat_deleted,
                    webinar_questions_deleted, webinar_registrants_deleted,
                    email_deliveries_deleted
             FROM retention_runs WHERE tenant_id = $1
             ORDER BY ran_at DESC, id DESC LIMIT $2",
        )
        .bind(tenant_id.to_string())
        .bind(limit.clamp(1, 1000) as i64)
        .fetch_all(self.pool())
        .await?;
        rows.into_iter()
            .map(|row| {
                let ran_at: DateTime<Utc> = row.try_get("ran_at")?;
                let n = |col: &str| -> anyhow::Result<u64> {
                    let v: i64 = row.try_get(col)?;
                    Ok(v.max(0) as u64)
                };
                Ok(RetentionReport {
                    tenant_id: *tenant_id,
                    ran_at: to_system_time(ran_at),
                    cdrs_deleted: n("cdrs_deleted")?,
                    sip_traces_deleted: n("sip_traces_deleted")?,
                    flow_traces_deleted: n("flow_traces_deleted")?,
                    recordings_deleted: n("recordings_deleted")?,
                    conference_recordings_deleted: n("conference_recordings_deleted")?,
                    voicemail_messages_deleted: n("voicemail_messages_deleted")?,
                    conference_chat_deleted: n("conference_chat_deleted")?,
                    webinar_questions_deleted: n("webinar_questions_deleted")?,
                    webinar_registrants_deleted: n("webinar_registrants_deleted")?,
                    email_deliveries_deleted: n("email_deliveries_deleted")?,
                    held: serde_json::from_value(row.try_get("held")?).unwrap_or_default(),
                    audit_events_deleted: n("audit_events_deleted")?,
                    errors: row.try_get("errors")?,
                })
            })
            .collect()
    }
}
