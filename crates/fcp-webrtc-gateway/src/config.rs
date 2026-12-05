//! The configuration, declared in `fcp-settings` with every setting's marks
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.1, `docs/SETTINGS.md`).
//!
//! What forge-api's server is built from stays here, beside forge-api.

use forge_api::server::ApiServerConfig;

pub use fcp_settings::webrtc_gateway::*;

/// Convert gateway config to forge-api's ApiServerConfig.
#[allow(dead_code)]
pub fn to_api_server_config(config: &GatewayConfig) -> ApiServerConfig {
    ApiServerConfig {
        bind_addr: config.http.bind_address,
        enable_cors: config.http.enable_cors,
        allowed_origins: config.http.allowed_origins.clone(),
        port_range_min: config.media.rtp_port_start,
        port_range_max: config.media.rtp_port_end,
        disable_auth: config.auth.disable_auth,
        auth_tokens: config.auth.tokens.clone(),
        rate_limit_requests_per_window: config.http.rate_limit_requests,
        rate_limit_window_secs: config.http.rate_limit_window_secs,
        trusted_proxies: Vec::new(),
        enable_https: config.tls.enabled,
        https_bind: None,
        tls_cert: config.tls.cert.clone(),
        tls_key: config.tls.key.clone(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_to_api_server_config() {
        let mut config = GatewayConfig::default();
        config.auth.disable_auth = true;
        config.auth.tokens = vec!["test-token".to_string()];
        let api_config = to_api_server_config(&config);
        assert_eq!(api_config.bind_addr, config.http.bind_address);
        assert_eq!(api_config.port_range_min, config.media.rtp_port_start);
        assert_eq!(api_config.port_range_max, config.media.rtp_port_end);
        assert!(api_config.disable_auth);
        assert_eq!(api_config.auth_tokens, vec!["test-token"]);
    }
}
