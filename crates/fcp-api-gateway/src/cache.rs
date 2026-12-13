//! Caching layer using Redis for GET requests.

use axum::{
    body::Body,
    extract::State,
    http::{header::HeaderName, HeaderValue, Request, StatusCode},
    middleware::Next,
    response::Response,
};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use redis::AsyncCommands;
use serde::{Deserialize, Serialize};
use tracing::{debug, error, warn};

use crate::config::{CacheConfig, RedisConfig};
use fcp_settings::client::Settings;

/// Cache state
#[derive(Clone)]
pub struct CacheState {
    /// The Redis client, and the one connection every request shares: made
    /// at the first use, and reconnecting by itself after (before, each
    /// request opened a connection of its own; `docs/SETTINGS_AUDIT.md`
    /// §2.7).
    client: Option<redis::Client>,
    connection: std::sync::Arc<tokio::sync::OnceCell<redis::aio::ConnectionManager>>,
    /// How long connecting may take (`redis.connection_timeout`).
    connect_timeout: std::time::Duration,

    /// Configuration, read per request (live,
    /// `docs/CONFIGURATION_IN_DATABASE.md` C8).
    config: Settings<CacheConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedHeader {
    name: String,
    value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedResponse {
    status: u16,
    headers: Vec<CachedHeader>,
    body_base64: String,
}

fn cacheable_header(name: &HeaderName) -> bool {
    !matches!(
        name.as_str().to_ascii_lowercase().as_str(),
        "content-length" | "transfer-encoding" | "connection" | "x-cache"
    )
}

fn serialize_cached_response(parts: &axum::http::response::Parts, bytes: &[u8]) -> CachedResponse {
    let headers = parts
        .headers
        .iter()
        .filter(|(name, _)| cacheable_header(name))
        .filter_map(|(name, value)| {
            value.to_str().ok().map(|value| CachedHeader {
                name: name.as_str().to_string(),
                value: value.to_string(),
            })
        })
        .collect();

    CachedResponse {
        status: parts.status.as_u16(),
        headers,
        body_base64: BASE64.encode(bytes),
    }
}

fn build_cached_response(entry: CachedResponse) -> Response {
    let body = BASE64
        .decode(entry.body_base64.as_bytes())
        .unwrap_or_default();
    let mut builder =
        Response::builder().status(StatusCode::from_u16(entry.status).unwrap_or(StatusCode::OK));
    let headers = builder.headers_mut().expect("response builder has headers");
    for header in entry.headers {
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(header.name.as_bytes()),
            HeaderValue::from_str(&header.value),
        ) {
            headers.append(name, value);
        }
    }
    headers.insert("X-Cache", HeaderValue::from_static("HIT"));
    builder.body(Body::from(body)).unwrap()
}

impl CacheState {
    /// Create a new cache state
    pub fn new(redis_config: &RedisConfig, cache_config: Settings<CacheConfig>) -> Self {
        // Opened whether caching is on or not: it connects only when used,
        // and caching may be turned on while the gateway runs.
        let client = match redis::Client::open(redis_config.url.as_str()) {
            Ok(client) => {
                debug!("Redis client created successfully");
                Some(client)
            }
            Err(e) => {
                warn!(error = %e, "Failed to create Redis client, caching disabled");
                None
            }
        };

        Self {
            client,
            connection: std::sync::Arc::new(tokio::sync::OnceCell::new()),
            connect_timeout: redis_config.connection_timeout,
            config: cache_config,
        }
    }

    /// The shared connection, made the first time; an error while it cannot
    /// be made (a later request tries again).
    async fn connection(&self) -> redis::RedisResult<redis::aio::ConnectionManager> {
        let client = self.client.as_ref().ok_or_else(|| {
            redis::RedisError::from((redis::ErrorKind::ClientError, "no Redis client"))
        })?;
        let timeout = self.connect_timeout;
        self.connection
            .get_or_try_init(|| async {
                let config = redis::aio::ConnectionManagerConfig::new()
                    .set_connection_timeout(timeout)
                    .set_number_of_retries(1);
                client.get_connection_manager_with_config(config).await
            })
            .await
            .cloned()
    }

    /// Get cached response from Redis
    async fn get_cached(&self, key: &str) -> Option<CachedResponse> {
        self.client.as_ref()?;

        match self.connection().await {
            Ok(mut conn) => match conn.get::<_, Vec<u8>>(key).await {
                Ok(data) => match serde_json::from_slice::<CachedResponse>(&data) {
                    Ok(entry) => {
                        debug!(key = %key, size = data.len(), "Cache hit");
                        Some(entry)
                    }
                    Err(e) => {
                        warn!(key = %key, error = %e, "Failed to deserialize cached response");
                        None
                    }
                },
                Err(_) => None,
            },
            Err(e) => {
                error!(error = %e, "Failed to get Redis connection");
                None
            }
        }
    }

    /// Store response in Redis
    async fn set_cached(&self, key: &str, value: CachedResponse) {
        if self.client.is_none() {
            return;
        }

        let ttl_secs = self.config.get().default_ttl.as_secs();
        let serialized = match serde_json::to_vec(&value) {
            Ok(serialized) => serialized,
            Err(e) => {
                error!(error = %e, "Failed to serialize cached response");
                return;
            }
        };

        match self.connection().await {
            Ok(mut conn) => {
                if let Err(e) = conn.set_ex::<_, _, ()>(key, serialized, ttl_secs).await {
                    error!(error = %e, "Failed to cache response");
                }
            }
            Err(e) => {
                error!(error = %e, "Failed to get Redis connection for caching");
            }
        }
    }

    /// Generate cache key from request, incorporating auth context to prevent cross-user leakage.
    fn cache_key(&self, req: &Request<Body>) -> String {
        // Include Authorization header hash in cache key for tenant/user isolation
        let auth_hash = req
            .headers()
            .get("Authorization")
            .and_then(|v| v.to_str().ok())
            .map(|auth| {
                use std::hash::{Hash, Hasher};
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                auth.hash(&mut hasher);
                format!(":{:x}", hasher.finish())
            })
            .unwrap_or_default();

        // Include X-Tenant-Id if present
        let tenant = req
            .headers()
            .get("X-Tenant-Id")
            .and_then(|v| v.to_str().ok())
            .map(|t| format!(":t={}", t))
            .unwrap_or_default();

        format!(
            "gateway:cache:{}{}{}{}",
            req.uri().path(),
            req.uri()
                .query()
                .map(|q| format!("?{}", q))
                .unwrap_or_default(),
            auth_hash,
            tenant,
        )
    }
}

/// Paths that must NEVER be cached (user-specific or sensitive).
const UNCACHEABLE_PREFIXES: &[&str] = &["/api/v1/auth/", "/api/v1/me/", "/api/v1/events"];

/// Cache middleware
pub async fn cache_middleware(
    State(cache): State<CacheState>,
    req: Request<Body>,
    next: Next,
) -> Result<Response, StatusCode> {
    // Skip caching if disabled, or if get_only mode and request is not GET
    let config = cache.config.get();
    if !config.enabled || (config.get_only && req.method() != "GET") {
        return Ok(next.run(req).await);
    }

    // Never cache auth/user-specific endpoints
    let path = req.uri().path();
    if UNCACHEABLE_PREFIXES
        .iter()
        .any(|prefix| path.starts_with(prefix))
    {
        return Ok(next.run(req).await);
    }

    // Generate cache key (includes auth + tenant context)
    let cache_key = cache.cache_key(&req);

    // Check cache
    if let Some(cached_response) = cache.get_cached(&cache_key).await {
        debug!(key = %cache_key, "Serving from cache");
        return Ok(build_cached_response(cached_response));
    }

    // Cache miss - forward to backend
    let response = next.run(req).await;

    // Cache successful GET responses
    if response.status().is_success() {
        // Extract body bytes for caching
        let (parts, body) = response.into_parts();
        match axum::body::to_bytes(body, usize::MAX).await {
            Ok(bytes) => {
                // Cache the response
                let cache_clone = cache.clone();
                let key_clone = cache_key.clone();
                let cache_entry = serialize_cached_response(&parts, &bytes);
                tokio::spawn(async move {
                    cache_clone.set_cached(&key_clone, cache_entry).await;
                });

                // Return response with cache miss header
                let mut response = Response::from_parts(parts, Body::from(bytes));
                response
                    .headers_mut()
                    .insert("X-Cache", "MISS".parse().unwrap());
                Ok(response)
            }
            Err(e) => {
                error!(error = %e, "Failed to read response body for caching");
                // Return error response
                Ok(Response::builder()
                    .status(StatusCode::INTERNAL_SERVER_ERROR)
                    .body(Body::from("Failed to process response"))
                    .unwrap())
            }
        }
    } else {
        // Don't cache non-success responses
        Ok(response)
    }
}
