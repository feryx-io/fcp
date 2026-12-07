//! Command-line interface for fcp-sbc.

use clap::Parser;
use std::path::PathBuf;

/// FCP SBC - Session Border Controller
#[derive(Parser, Debug)]
#[command(
    name = "fcp-sbc",
    version,
    about = "Session Border Controller for the Ferrous Communications Platform",
    long_about = "An SBC that enforces IP ACLs, message size limits, rate limiting,\n\
                  and admission control before delegating to the B2BUA handler.\n\
                  Supports trunk routing and health monitoring."
)]
pub struct Cli {
    /// SIP bind address (UDP/TCP)
    #[arg(
        short = 'b',
        long = "bind",
        value_name = "ADDR",
        default_value = "0.0.0.0:5060",
        help = "SIP UDP/TCP bind address",
        env = "FCP_SBC_BIND"
    )]
    pub bind: String,

    /// Path to configuration file
    #[arg(
        short = 'c',
        long = "config",
        value_name = "FILE",
        help = "Path to TOML configuration file",
        env = "FCP_SBC_CONFIG"
    )]
    pub config: Option<PathBuf>,

    /// Log level
    #[arg(
        short = 'l',
        long = "log-level",
        value_name = "LEVEL",
        default_value = "info",
        help = "Log level (trace, debug, info, warn, error)",
        env = "FCP_SBC_LOG_LEVEL"
    )]
    pub log_level: String,

    /// Log format
    #[arg(
        long = "log-format",
        value_name = "FORMAT",
        default_value = "json",
        help = "Log format (json, pretty, compact)",
        env = "FCP_SBC_LOG_FORMAT"
    )]
    pub log_format: String,

    /// HTTP health endpoint bind address
    #[arg(
        long = "health-bind",
        value_name = "ADDR",
        default_value = "127.0.0.1:8080",
        help = "HTTP health/readiness/metrics bind address",
        env = "FCP_SBC_HEALTH_BIND"
    )]
    pub health_bind: String,

    /// Optional bearer token protecting /metrics and /admin on the health server.
    #[arg(
        long = "health-api-token",
        value_name = "TOKEN",
        help = "Bearer token for protected SBC health/admin endpoints",
        env = "FCP_SBC_HEALTH_API_TOKEN"
    )]
    pub health_api_token: Option<String>,

    /// TLS SIP bind address (e.g. 0.0.0.0:5061)
    #[arg(
        long = "tls-bind",
        value_name = "ADDR",
        help = "SIP TLS bind address (enables TLS listener)",
        env = "FCP_SBC_TLS_BIND"
    )]
    pub tls_bind: Option<String>,

    /// WS SIP bind address (e.g. 0.0.0.0:5080)
    #[arg(
        long = "ws-bind",
        value_name = "ADDR",
        help = "SIP-over-WebSocket bind address",
        env = "FCP_SBC_WS_BIND"
    )]
    pub ws_bind: Option<String>,

    /// WSS SIP bind address (e.g. 0.0.0.0:5081)
    #[arg(
        long = "wss-bind",
        value_name = "ADDR",
        help = "Secure SIP-over-WebSocket bind address",
        env = "FCP_SBC_WSS_BIND"
    )]
    pub wss_bind: Option<String>,

    /// Path to TLS certificate (PEM)
    #[arg(
        long = "tls-cert",
        value_name = "FILE",
        help = "Path to PEM certificate file for TLS",
        env = "FCP_SBC_TLS_CERT"
    )]
    pub tls_cert: Option<String>,

    /// Path to TLS private key (PEM)
    #[arg(
        long = "tls-key",
        value_name = "FILE",
        help = "Path to PEM private key file for TLS",
        env = "FCP_SBC_TLS_KEY"
    )]
    pub tls_key: Option<String>,
    /// Load and validate the configuration, print it with every secret
    /// masked, and exit: 0 when the node would start, 1 when a startup
    /// rule refuses it, 2 when it does not parse.
    #[arg(long = "check-config")]
    pub check_config: bool,
    /// `[core.storage] database_url` from the environment, for a secret store or a compose
    /// `.env` to inject; wins over the file (`docs/SHIP_AND_OPERATE.md`
    /// phase 2).
    #[arg(
        long = "database-url",
        value_name = "URL",
        env = "FCP_SBC_DATABASE_URL",
        hide_env_values = true
    )]
    pub database_url: Option<String>,

    /// `[settings] admin_url`: the admin this node fetches its settings
    /// from (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C6).
    #[arg(
        long = "settings-admin-url",
        value_name = "URL",
        env = "FCP_SBC_SETTINGS_ADMIN_URL"
    )]
    pub settings_admin_url: Option<String>,

    /// `[settings] token`: the admin's `[settings] node_token`.
    #[arg(
        long = "settings-token",
        value_name = "TOKEN",
        env = "FCP_SBC_SETTINGS_TOKEN",
        hide_env_values = true
    )]
    pub settings_token: Option<String>,
}
