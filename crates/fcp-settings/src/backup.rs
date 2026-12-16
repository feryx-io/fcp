//! `fcp-backup`'s configuration (`docs/SCHEDULED_BACKUPS.md` §2).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[crate::section]
#[derive(Debug, Clone, Serialize, Deserialize, Default, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupConfig {
    /// This service.
    #[setting(section)]
    #[serde(default)]
    pub service: ServiceSection,
    /// The health endpoints and the admin's API.
    #[setting(section)]
    #[serde(default)]
    pub http: HttpSection,
    /// The platform's database.
    #[setting(section)]
    #[serde(default)]
    pub storage: StorageSection,
    /// The tools runs use and the files backed up.
    #[setting(section)]
    #[serde(default)]
    pub backup: BackupSection,
    /// How the whole system is restored.
    #[setting(section)]
    #[serde(default)]
    pub restore: RestoreSection,
    /// Where run outcomes are announced.
    #[setting(section)]
    #[serde(default)]
    pub events: EventsSection,
    /// The cluster's Redis.
    #[setting(section)]
    #[serde(default)]
    pub cluster: ClusterSection,
    /// Logging, until settings arrive.
    #[setting(section)]
    #[serde(default)]
    pub logging: LoggingSection,

    /// How this node takes its settings from the admin
    /// (`docs/CONFIGURATION_IN_DATABASE.md` §2.5, C8).
    #[setting(section)]
    #[serde(default)]
    pub settings: crate::delivery::NodeSettingsSection,

    /// The read-only SNMP agent (`docs/SNMP.md` §2.7).
    #[setting(section)]
    #[serde(default)]
    pub snmp_agent: crate::snmp_agent::SnmpAgentSection,
}

#[crate::section]
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceSection {
    /// This node's id: its row on the Services page.
    #[setting(bootstrap)]
    #[serde(default = "default_node_id")]
    pub node_id: String,
}

impl Default for ServiceSection {
    fn default() -> Self {
        Self {
            node_id: default_node_id(),
        }
    }
}

fn default_node_id() -> String {
    "backup-1".into()
}

#[crate::section]
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HttpSection {
    /// `/health` and `/ready`, and the admin's API (`/v1/...`).
    #[setting(node, live = "connections", format = "address")]
    #[serde(default = "default_bind")]
    pub bind_address: String,
    /// The bearer token the admin's calls carry; unset, the API answers
    /// none. `FCP_BACKUP_API_TOKEN` wins.
    #[setting(service, live, secret)]
    #[serde(default)]
    pub token: Option<String>,
}

impl Default for HttpSection {
    fn default() -> Self {
        Self {
            bind_address: default_bind(),
            token: None,
        }
    }
}

fn default_bind() -> String {
    "127.0.0.1:8096".into()
}

#[crate::section]
#[derive(Debug, Clone, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StorageSection {
    /// The platform's database: what is backed up, and where the
    /// destinations and runs are kept. `FCP_BACKUP_DATABASE_URL` wins.
    #[setting(bootstrap, secret, format = "url")]
    pub database_url: String,
}

#[crate::section]
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupSection {
    /// The restic binary.
    #[setting(node, live, format = "path")]
    #[serde(default = "default_restic")]
    pub restic: PathBuf,
    /// `pg_dump`, of the server's major version or newer.
    #[setting(node, live, format = "path")]
    #[serde(default = "default_pg_dump")]
    pub pg_dump: PathBuf,
    /// The `ssh` client restic's SFTP backend runs.
    #[setting(node, live, format = "path")]
    #[serde(default = "default_ssh")]
    pub ssh: PathBuf,
    /// `ssh-keyscan`, which a destination's test pins its host key with.
    #[setting(node, live, format = "path")]
    #[serde(default = "default_ssh_keyscan")]
    pub ssh_keyscan: PathBuf,
    /// `rclone`, which restic runs for an rclone destination.
    #[setting(node, live, format = "path")]
    #[serde(default = "default_rclone")]
    pub rclone: PathBuf,
    /// Where keys, known hosts and restic's cache are kept.
    #[setting(
        node,
        restart = "keys and restic's cache are laid out at startup", because = directory,
        format = "path"
    )]
    #[serde(default = "default_work_dir")]
    pub work_dir: PathBuf,
    /// How often requested and scheduled runs are looked for, in seconds.
    #[setting(service, live)]
    #[serde(default = "default_poll")]
    pub poll_secs: u64,
    /// The files backed up, by name: each a directory this service has
    /// mounted (read-only), stored under `/files/<name>` in a snapshot.
    #[setting(node, live)]
    #[serde(default)]
    pub paths: BTreeMap<String, PathBuf>,
    /// The master key ring, put in a snapshot only for a destination that
    /// asks (`include_key`).
    #[setting(node, live, format = "path")]
    #[serde(default)]
    pub key_ring: Option<PathBuf>,
    /// Where a path a service writes into a row is here: the service's
    /// directory, as it names it, to where it is mounted on this service
    /// (`/app/data/recordings` = `/data/call-manager/recordings`). A tenant's
    /// lost files are found and put back through it (B3b).
    #[setting(node, live)]
    #[serde(default)]
    pub service_paths: BTreeMap<String, PathBuf>,
    /// The Docker socket, present when restores are switched on by
    /// `docker-compose.restore.yml` (for a full restore, B3c).
    #[setting(node, live = "requests", format = "path")]
    #[serde(default = "default_docker_socket")]
    pub docker_socket: PathBuf,
}

fn default_docker_socket() -> PathBuf {
    PathBuf::from("/var/run/docker.sock")
}

impl Default for BackupSection {
    fn default() -> Self {
        Self {
            restic: default_restic(),
            pg_dump: default_pg_dump(),
            ssh: default_ssh(),
            ssh_keyscan: default_ssh_keyscan(),
            rclone: default_rclone(),
            work_dir: default_work_dir(),
            poll_secs: default_poll(),
            paths: BTreeMap::new(),
            key_ring: None,
            service_paths: BTreeMap::new(),
            docker_socket: default_docker_socket(),
        }
    }
}

fn default_restic() -> PathBuf {
    "restic".into()
}
fn default_pg_dump() -> PathBuf {
    "pg_dump".into()
}
fn default_ssh() -> PathBuf {
    "ssh".into()
}
fn default_ssh_keyscan() -> PathBuf {
    "ssh-keyscan".into()
}
fn default_rclone() -> PathBuf {
    "rclone".into()
}
fn default_work_dir() -> PathBuf {
    "/var/lib/fcp-backup".into()
}
fn default_poll() -> u64 {
    30
}

#[crate::section]
#[derive(Debug, Clone, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EventsSection {
    /// The events server, for `system.backup_completed` and
    /// `system.backup_failed`; unset, none are sent.
    /// `FCP_BACKUP_EVENTS_SERVER_URL` wins: a node on another network than
    /// the services pins its own (the compose stack's bridge).
    #[setting(platform, live, format = "url")]
    #[serde(default)]
    pub server_url: Option<String>,
    /// The bearer token the events server takes from services.
    /// `FCP_BACKUP_EVENTS_AUTH_TOKEN` wins.
    #[setting(platform, live, secret)]
    #[serde(default)]
    pub auth_token: Option<String>,
}

#[crate::section]
#[derive(Debug, Clone, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClusterSection {
    /// The cluster's Redis, for this service's beacon and log lines; unset,
    /// neither.
    #[setting(bootstrap, secret, format = "url")]
    #[serde(default)]
    pub redis_url: Option<String>,
}

#[crate::section]
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LoggingSection {
    /// Log level: `error`, `warn`, `info`, `debug` or `trace`, or a filter.
    #[setting(bootstrap)]
    #[serde(default = "default_level")]
    pub level: String,
    /// Log format: `json`, `pretty` or `compact`.
    #[setting(bootstrap)]
    #[serde(default = "default_format")]
    pub format: String,
}

impl Default for LoggingSection {
    fn default() -> Self {
        Self {
            level: default_level(),
            format: default_format(),
        }
    }
}

fn default_level() -> String {
    "info".into()
}
fn default_format() -> String {
    "compact".into()
}

pub fn load_config(path: &str) -> anyhow::Result<BackupConfig> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| anyhow::anyhow!("Failed to read config '{path}': {e}"))?;
    crate::parse_file("backup", &text)
        .map_err(|e| e.context(format!("Failed to parse config '{path}'")))
}

/// What must hold before the service starts.
pub fn validate(config: &BackupConfig) -> anyhow::Result<()> {
    if config.storage.database_url.trim().is_empty() {
        anyhow::bail!("[storage] database_url names the platform's database");
    }
    for (name, path) in &config.backup.paths {
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            anyhow::bail!("[backup.paths] {name:?}: a name is letters, digits, '-' or '_'");
        }
        if !path.is_absolute() {
            anyhow::bail!(
                "[backup.paths] {name}: {} is not an absolute path",
                path.display()
            );
        }
    }
    if config.backup.poll_secs == 0 {
        anyhow::bail!("[backup] poll_secs is at least 1");
    }
    Ok(())
}

/// `[restore]`: how the whole system is restored (`docs/SCHEDULED_BACKUPS.md`
/// B3c). With the Docker socket, the services are the compose project's
/// containers; without it, `stop_commands` and `start_commands` stop and
/// start them (from source, on Kubernetes).
#[crate::section]
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RestoreSection {
    /// `pg_restore`, of the server's major version or newer.
    #[setting(node, live, format = "path")]
    #[serde(default = "default_pg_restore")]
    pub pg_restore: PathBuf,
    /// How long a service is given to drain (calls let finish, new ones
    /// refused) before it is stopped, seconds.
    #[setting(service, live)]
    #[serde(default = "default_drain_secs")]
    pub drain_secs: u64,
    /// The compose services left running: the database the restore writes
    /// to, Redis, and this one.
    #[setting(service, live)]
    #[serde(default = "default_keep_running")]
    pub keep_running: Vec<String>,
    /// The compose project whose services are stopped; unset, this
    /// container's own, from its labels.
    #[setting(node, live)]
    #[serde(default)]
    pub compose_project: Option<String>,
    /// Shell commands run in order to stop the services, in place of
    /// Docker; and to start them again.
    #[setting(node, live)]
    #[serde(default)]
    pub stop_commands: Vec<String>,
    /// Shell commands run in order to start the services again, in place of Docker.
    #[setting(node, live)]
    #[serde(default)]
    pub start_commands: Vec<String>,
}

fn default_pg_restore() -> PathBuf {
    PathBuf::from("/usr/lib/postgresql/16/bin/pg_restore")
}

fn default_drain_secs() -> u64 {
    60
}

fn default_keep_running() -> Vec<String> {
    vec!["postgres".into(), "redis".into(), "fcp-backup".into()]
}

impl Default for RestoreSection {
    fn default() -> Self {
        Self {
            pg_restore: default_pg_restore(),
            drain_secs: default_drain_secs(),
            keep_running: default_keep_running(),
            compose_project: None,
            stop_commands: Vec::new(),
            start_commands: Vec::new(),
        }
    }
}
