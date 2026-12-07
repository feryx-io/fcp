//! Per-client rate limiting middleware using token bucket algorithm.

use axum::{
    body::Body,
    extract::{ConnectInfo, State},
    http::{Request, StatusCode},
    middleware::Next,
    response::Response,
};
use dashmap::DashMap;
use fcp_settings::client::Settings;
use governor::{
    clock::DefaultClock,
    state::{InMemoryState, NotKeyed},
    Quota, RateLimiter,
};
use std::net::{IpAddr, SocketAddr};
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use tracing::warn;

use crate::config::RateLimitConfig;

/// A single client's token bucket.
type ClientRateLimiter = Arc<RateLimiter<NotKeyed, InMemoryState, DefaultClock>>;

/// Per-client rate limiter state.
///
/// Each unique client IP gets its own token bucket, preventing one noisy
/// client from exhausting the quota for everyone else.
#[derive(Clone)]
pub struct RateLimiterState {
    /// Per-IP rate limiters
    per_ip: Arc<DashMap<IpAddr, ClientRateLimiter>>,

    /// Configuration, read per request (live,
    /// `docs/CONFIGURATION_IN_DATABASE.md` C8).
    pub config: Settings<RateLimitConfig>,

    /// The configuration the buckets were made with: when it changes they
    /// are made again, and every client's count starts over.
    made_with: Arc<Mutex<Option<Arc<RateLimitConfig>>>>,
}

impl RateLimiterState {
    /// Create a new per-client rate limiter.
    pub fn new(config: Settings<RateLimitConfig>) -> Self {
        Self {
            per_ip: Arc::new(DashMap::new()),
            config,
            made_with: Arc::default(),
        }
    }

    /// Check if a request from the given IP is allowed.
    pub fn check_ip(&self, ip: IpAddr) -> bool {
        let config = self.config.get();
        if !config.enabled {
            return true;
        }
        {
            let mut made = self.made_with.lock().unwrap_or_else(|e| e.into_inner());
            if !made.as_ref().is_some_and(|m| Arc::ptr_eq(m, &config)) {
                self.per_ip.clear();
                *made = Some(Arc::clone(&config));
            }
        }

        let limiter = self
            .per_ip
            .entry(ip)
            .or_insert_with(|| {
                let quota = Quota::per_minute(
                    NonZeroU32::new(config.default_requests_per_minute.max(1)).unwrap(),
                )
                .allow_burst(NonZeroU32::new(config.burst_size.max(1)).unwrap());
                Arc::new(RateLimiter::direct(quota))
            })
            .clone();

        limiter.check().is_ok()
    }
}

/// Rate limiting middleware — per-client IP.
pub async fn rate_limit_middleware(
    State(rate_limiter): State<RateLimiterState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    req: Request<Body>,
    next: Next,
) -> Result<Response, StatusCode> {
    // Extract client IP from ConnectInfo, X-Forwarded-For, or X-Real-IP
    let client_ip = connect_info
        .map(|ci| ci.0.ip())
        .or_else(|| {
            req.headers()
                .get("X-Forwarded-For")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.split(',').next())
                .and_then(|s| s.trim().parse::<IpAddr>().ok())
        })
        .or_else(|| {
            req.headers()
                .get("X-Real-IP")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<IpAddr>().ok())
        })
        .unwrap_or(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED));

    if !rate_limiter.check_ip(client_ip) {
        warn!(
            client_ip = %client_ip,
            path = %req.uri().path(),
            method = %req.method(),
            "Rate limit exceeded"
        );
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }

    Ok(next.run(req).await)
}
