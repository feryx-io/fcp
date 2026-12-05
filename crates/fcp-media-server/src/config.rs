//! The configuration, declared in `fcp-settings` with every setting's marks
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.1, `docs/SETTINGS.md`).
//!
//! What forge-api's server is built from stays here, beside forge-api.

use forge_api::server::ApiServerConfig;
use std::path::PathBuf;

pub use fcp_settings::media_server::*;

/// Convert FCP media server config to forge-api's ApiServerConfig.
pub fn to_api_server_config(config: &MediaServerConfig) -> ApiServerConfig {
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
        https_bind: config.tls.bind,
        tls_cert: config.tls.cert.clone(),
        tls_key: config.tls.key.clone(),
        recording_base_dir: config.recording.base_dir.clone(),
        recording_root_jail: config.recording.root_jail.clone(),
        prompts_base_dir: config.recording.prompts_dir.clone(),
        siprec_enabled: false,
        siprec_output_dir: PathBuf::from("/var/lib/fcp/media/siprec"),
        siprec_format: forge_core::AudioFormat::pcm_mono(),
        xdp_enabled: config.media.xdp_enabled,
        xdp_interface: config.media.xdp_interface.clone(),
        xdp_mode: config.media.xdp_mode.clone(),
        ai_allowed_endpoints: config.ai.allowed_endpoints.clone(),
        mixer_max_buffer_frames: config.media.mixer_max_buffer_frames,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_to_api_server_config() {
        let mut config = MediaServerConfig::default();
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
