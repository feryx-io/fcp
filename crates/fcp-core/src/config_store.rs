//! What is left of the old operational configuration (`config_settings`,
//! `docs/CONFIGURATION_IN_DATABASE.md`): its rows, read once by the admin's
//! import into the settings store when it first starts on an older
//! database, and two helpers the settings catalog still judges keys by.
//! Nothing writes the table and nothing else reads it since v0.25.782; it
//! is dropped in the next release.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::Result;

/// A row of `config_settings`: one section of one service.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigEntry {
    /// Service name (e.g. "call-manager", "admin", "_global").
    pub service: String,
    /// Section name within the service (e.g. "registrar", "media", "sip").
    pub section: String,
    /// Tenant ID. "_system" for global/default config.
    pub tenant_id: String,
    /// The configuration value as JSON.
    pub value: serde_json::Value,
    pub version: i64,
    pub updated_at: DateTime<Utc>,
    pub updated_by: Option<String>,
}

/// The old operational configuration, for the admin's once-only import.
#[async_trait]
pub trait ConfigStore: Send + Sync {
    /// Every row of `config_settings`.
    async fn config_settings_rows(&self) -> Result<Vec<ConfigEntry>>;
}

/// A key that is true of one machine and not of the service: its
/// addresses, ports, listeners, directories and files, device, region,
/// and its connections to the stores. A section every node of a service
/// shares is stored without them, and each node keeps its own from its
/// file: otherwise the node that started last rewrote them for all
/// (`docs/CONFIGURATION_IN_DATABASE.md` §1.2). Judged by name until the
/// catalog marks every setting (phase C1).
pub fn is_node_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    matches!(
        k.as_str(),
        "public_ip"
            | "local_ip"
            | "local_uri"
            | "advertised_address"
            | "region"
            | "node_id"
            | "consumer_name"
            | "bind"
            | "bind_address"
            | "host"
            | "port"
            | "dir"
            | "base_dir"
            | "root_path"
            | "video_device"
            | "video_codec_threads"
            | "redis_url"
            | "database_url"
            | "read_replica_url"
    ) || k.ends_with("_port_start")
        || k.ends_with("_port_end")
        || k.ends_with("_dir")
        || k.ends_with("_path")
        || k.ends_with("_bind")
}

/// A value the store must never hold: a string, list or unset value
/// under a secret's name, any string with a password in a URL, or a list
/// with either inside it.
fn is_secret_value(key: &str, value: &serde_json::Value) -> bool {
    use serde_json::Value;
    if crate::config::is_secret_key(key)
        && matches!(value, Value::String(_) | Value::Array(_) | Value::Null)
    {
        return true;
    }
    holds_secret(value)
}

/// Whether a value holds a secret anywhere inside it.
fn holds_secret(value: &serde_json::Value) -> bool {
    use serde_json::Value;
    match value {
        Value::String(s) => crate::config::mask_url_password(s).is_some(),
        Value::Array(items) => items.iter().any(holds_secret),
        Value::Object(map) => map.iter().any(|(k, v)| is_secret_value(k, v)),
        _ => false,
    }
}

/// A section split in two: what every node of the service shares, and
/// what stays this node's own — its node keys ([`is_node_key`]) and its
/// secrets, kept from the file and never stored. A nested table is split
/// key by key; a list holding a secret stays whole with the node.
pub fn split_section(value: &serde_json::Value) -> (serde_json::Value, serde_json::Value) {
    use serde_json::{Map, Value};
    let Value::Object(map) = value else {
        return (value.clone(), Value::Object(Map::new()));
    };
    let mut shared = Map::new();
    let mut own = Map::new();
    for (key, item) in map {
        if is_node_key(key) {
            own.insert(key.clone(), item.clone());
        } else if item.is_object() {
            let (s, o) = split_section(item);
            shared.insert(key.clone(), s);
            if o.as_object().is_some_and(|o| !o.is_empty()) {
                own.insert(key.clone(), o);
            }
        } else if is_secret_value(key, item) {
            own.insert(key.clone(), item.clone());
        } else {
            shared.insert(key.clone(), item.clone());
        }
    }
    (Value::Object(shared), Value::Object(own))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A media section as two nodes' files give it.
    #[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
    struct Media {
        rtp_port_start: u16,
        public_ip: Option<String>,
        jitter_ms: u32,
        api_key: Option<String>,
        max_tokens: u32,
        archive: Archive,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
    struct Archive {
        url: String,
        recordings_dir: String,
        secret_key: Option<String>,
    }

    fn node(port: u16, ip: &str, jitter_ms: u32) -> Media {
        Media {
            rtp_port_start: port,
            public_ip: Some(ip.into()),
            jitter_ms,
            api_key: Some(format!("key-{port}")),
            max_tokens: 100,
            archive: Archive {
                url: format!("s3://user:pw{port}@bucket"),
                recordings_dir: format!("/rec/{port}"),
                secret_key: Some("s3cret".into()),
            },
        }
    }

    #[test]
    fn node_keys_and_secrets_are_split_from_what_is_shared() {
        let (shared, own) =
            split_section(&serde_json::to_value(node(20000, "1.2.3.4", 40)).unwrap());
        assert_eq!(
            shared,
            json!({"jitter_ms": 40, "max_tokens": 100, "archive": {}}),
            "a number under a secret-like name is not a secret"
        );
        assert_eq!(own["rtp_port_start"], 20000);
        assert_eq!(own["archive"]["url"], "s3://user:pw20000@bucket");
        assert_eq!(own["archive"]["secret_key"], "s3cret");
        let (_, own) =
            split_section(&json!({"hooks": [{"url": "https://x", "secret": "s"}], "names": ["a"]}));
        assert_eq!(
            own,
            json!({"hooks": [{"url": "https://x", "secret": "s"}]}),
            "a list holding a secret stays whole"
        );
    }
}
