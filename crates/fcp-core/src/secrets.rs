//! Secrets named in a secret manager (`docs/KEY_MANAGEMENT.md` §3.4).
//!
//! A value can name a secret instead of holding it:
//!
//! ```text
//! gcp-sm://projects/<project>/secrets/<name>                 the latest version
//! gcp-sm://projects/<project>/secrets/<name>/versions/<v>
//! aws-sm://<name or ARN>                                     AWSCURRENT
//! aws-sm://<name or ARN>#<json key>                          one key of a JSON secret
//! ```
//!
//! A reference may be any environment variable a binary reads, anything a
//! `${NAME}` in its TOML resolves to, or a literal string in the TOML. Each
//! binary resolves its environment once, before its runtime starts
//! ([`resolve_environment`]); [`crate::config::parse_toml`] resolves the
//! TOML's literals. A value is held in memory only, never written or logged.
//!
//! A variable whose name ends in `_FILE`, and a TOML key ending in `_file`,
//! names a file: a reference there is left as it is and read, in place of
//! the file, by [`read_file_or_secret`] where the file is read.
//!
//! This module parses and resolves; the clients that fetch are
//! `fcp_crypto::secrets`, which installs itself with [`set_fetcher`]. A
//! process with none installed refuses a reference rather than starting on
//! the reference's text.

use std::sync::OnceLock;

/// The schemes a reference starts with.
pub const GCP_SCHEME: &str = "gcp-sm://";
pub const AWS_SCHEME: &str = "aws-sm://";

/// A secret named by a reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretRef {
    /// A Secret Manager version: `projects/<p>/secrets/<s>/versions/<v>`,
    /// `latest` when the reference named none.
    Gcp { version: String },
    /// A Secrets Manager secret by name or ARN, its `AWSCURRENT` value, or
    /// one key of it when the value is a JSON object.
    Aws { id: String, key: Option<String> },
}

impl SecretRef {
    /// The reference as written, for messages: it names a secret, never
    /// holds one.
    pub fn to_reference(&self) -> String {
        match self {
            SecretRef::Gcp { version } => format!("{GCP_SCHEME}{version}"),
            SecretRef::Aws { id, key: None } => format!("{AWS_SCHEME}{id}"),
            SecretRef::Aws { id, key: Some(k) } => format!("{AWS_SCHEME}{id}#{k}"),
        }
    }
}

impl std::fmt::Display for SecretRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_reference())
    }
}

/// Whether a value is written as a reference (its scheme), well formed or
/// not.
pub fn is_reference(value: &str) -> bool {
    let v = value.trim();
    v.starts_with(GCP_SCHEME) || v.starts_with(AWS_SCHEME)
}

/// A value as a reference: `None` when it is not one, an error when it
/// starts like one and is malformed.
pub fn parse_reference(value: &str) -> anyhow::Result<Option<SecretRef>> {
    let v = value.trim();
    if let Some(rest) = v.strip_prefix(GCP_SCHEME) {
        let parts: Vec<&str> = rest.split('/').collect();
        let ok_base = parts.len() >= 4
            && parts[0] == "projects"
            && parts[2] == "secrets"
            && parts.iter().all(|p| !p.is_empty());
        let version = match parts.len() {
            4 if ok_base => format!("{rest}/versions/latest"),
            6 if ok_base && parts[4] == "versions" => rest.to_string(),
            _ => anyhow::bail!(
                "a Secret Manager reference is {GCP_SCHEME}projects/<project>/secrets/<name>[/versions/<v>], not {v:?}"
            ),
        };
        return Ok(Some(SecretRef::Gcp { version }));
    }
    if let Some(rest) = v.strip_prefix(AWS_SCHEME) {
        let (id, key) = match rest.split_once('#') {
            Some((id, key)) => (id, Some(key)),
            None => (rest, None),
        };
        if id.is_empty() || key.is_some_and(str::is_empty) {
            anyhow::bail!(
                "a Secrets Manager reference is {AWS_SCHEME}<name or ARN>[#<json key>], not {v:?}"
            );
        }
        return Ok(Some(SecretRef::Aws {
            id: id.to_string(),
            key: key.map(str::to_string),
        }));
    }
    Ok(None)
}

/// What fetches secrets: `fcp_crypto::secrets`, over each cloud's client.
pub trait SecretFetcher: Send + Sync {
    /// Every reference's value, in order, fetched together. Blocking: it
    /// runs its own runtime, so it may be called before a binary's runtime
    /// starts or from inside it. Each answer is the secret's bytes or why
    /// it could not be had, the transient already waited out.
    fn fetch_all(&self, refs: &[SecretRef]) -> Vec<anyhow::Result<Vec<u8>>>;
}

static FETCHER: OnceLock<Box<dyn SecretFetcher>> = OnceLock::new();

/// Install the process's fetcher. The first install wins.
pub fn set_fetcher(fetcher: Box<dyn SecretFetcher>) {
    let _ = FETCHER.set(fetcher);
}

fn fetcher() -> anyhow::Result<&'static dyn SecretFetcher> {
    FETCHER.get().map(|f| f.as_ref()).ok_or_else(|| {
        anyhow::anyhow!("this program resolves no secret references (no secret manager client)")
    })
}

/// Fetch references named by labels (a variable, a TOML key) together;
/// the first that fails is the error, naming its label and reference.
fn fetch_labelled(wanted: &[(String, SecretRef)]) -> anyhow::Result<Vec<Vec<u8>>> {
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let fetcher =
        fetcher().map_err(|e| anyhow::anyhow!("{} is {}: {e}", wanted[0].0, wanted[0].1))?;
    let refs: Vec<SecretRef> = wanted.iter().map(|(_, r)| r.clone()).collect();
    let answers = fetcher.fetch_all(&refs);
    let mut out = Vec::with_capacity(answers.len());
    for ((label, r), answer) in wanted.iter().zip(answers) {
        out.push(
            answer
                .map_err(|e| anyhow::anyhow!("{label} is {r}, which could not be read: {e:#}"))?,
        );
    }
    Ok(out)
}

fn utf8(label: &str, r: &SecretRef, bytes: Vec<u8>) -> anyhow::Result<String> {
    String::from_utf8(bytes)
        .map_err(|_| anyhow::anyhow!("{label} is {r}, whose value is not text (UTF-8)"))
}

/// One value: itself when it is not a reference, else the secret it names
/// as text. `label` names where it came from in an error.
pub fn resolve_value(label: &str, value: &str) -> anyhow::Result<String> {
    match parse_reference(value).map_err(|e| anyhow::anyhow!("{label}: {e}"))? {
        None => Ok(value.to_string()),
        Some(r) => {
            let mut bytes = fetch_labelled(&[(label.to_string(), r.clone())])?;
            utf8(label, &r, bytes.remove(0))
        }
    }
}

/// Every environment variable whose value is a reference, other than a
/// `*_FILE` one, replaced by the secret it names, fetched together; then
/// every `FCP_*` variable's `${NAME}` expanded. Returns the names resolved. To be called before any other thread reads the
/// environment: at the top of `main`, before the runtime starts.
pub fn resolve_environment() -> anyhow::Result<Vec<String>> {
    let mut wanted = Vec::new();
    for (name, value) in std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
    {
        if name.ends_with("_FILE") {
            continue;
        }
        if let Some(r) = parse_reference(&value).map_err(|e| anyhow::anyhow!("{name}: {e}"))? {
            wanted.push((name, r));
        }
    }
    wanted.sort_by(|a, b| a.0.cmp(&b.0));
    let values = fetch_labelled(&wanted)?;
    let mut names = Vec::with_capacity(wanted.len());
    for ((name, r), bytes) in wanted.into_iter().zip(values) {
        let value = utf8(&name, &r, bytes)?;
        std::env::set_var(&name, value);
        names.push(name);
    }
    expand_fcp_variables()?;
    Ok(names)
}

/// Every `FCP_*` variable's `${NAME}` replaced by the variable it names, now
/// that references are read, so one secret can be part of a longer value:
/// compose passes `postgresql://fcp:$${FCP_DATABASE_PASSWORD}@postgres:5432/fcp`
/// with `FCP_DATABASE_PASSWORD` a reference. `$${…}` is a literal `${…}`; a
/// name that is not set refuses startup, naming both variables. Other
/// variables are left as they are.
fn expand_fcp_variables() -> anyhow::Result<()> {
    let lookup = |name: &str| std::env::var(name).ok();
    let mut expanded = Vec::new();
    for (name, value) in std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
    {
        if !name.starts_with("FCP_") || !value.contains('$') {
            continue;
        }
        let out = crate::config::resolve_references(&value, &name, &lookup)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        if out != value {
            expanded.push((name, out));
        }
    }
    for (name, value) in expanded {
        std::env::set_var(name, value);
    }
    Ok(())
}

/// A file FCP reads itself (a master key, an APNs key, a service account):
/// read from disk, or fetched when `path` is a reference.
pub fn read_file_or_secret(path: &str) -> anyhow::Result<Vec<u8>> {
    match parse_reference(path)? {
        Some(r) => Ok(fetch_labelled(&[(path.to_string(), r)])?.remove(0)),
        None => std::fs::read(path).map_err(|e| anyhow::anyhow!("cannot read {path}: {e}")),
    }
}

/// As [`read_file_or_secret`], as text.
pub fn read_file_or_secret_to_string(path: &str) -> anyhow::Result<String> {
    String::from_utf8(read_file_or_secret(path)?)
        .map_err(|_| anyhow::anyhow!("{path} is not text (UTF-8)"))
}

/// Every string literal in a TOML tree that is a reference, other than
/// under a key ending in `_file`, replaced by the secret it names, fetched
/// together. Errors name the key.
pub fn resolve_toml_secrets(value: &mut toml::Value) -> anyhow::Result<()> {
    let mut wanted = Vec::new();
    collect(value, &mut String::new(), &mut wanted)?;
    if wanted.is_empty() {
        return Ok(());
    }
    let labelled: Vec<(String, SecretRef)> =
        wanted.iter().map(|(k, r)| (k.clone(), r.clone())).collect();
    let values = fetch_labelled(&labelled)?;
    for ((key, r), bytes) in labelled.into_iter().zip(values) {
        let text = utf8(&key, &r, bytes)?;
        if let Some(slot) = at_path(value, &key) {
            *slot = toml::Value::String(text);
        }
    }
    Ok(())
}

fn collect(
    value: &toml::Value,
    key: &mut String,
    out: &mut Vec<(String, SecretRef)>,
) -> anyhow::Result<()> {
    match value {
        toml::Value::Table(table) => {
            for (k, v) in table {
                if k.ends_with("_file") {
                    continue;
                }
                let len = key.len();
                if !key.is_empty() {
                    key.push('.');
                }
                key.push_str(k);
                collect(v, key, out)?;
                key.truncate(len);
            }
        }
        toml::Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                let len = key.len();
                key.push_str(&format!("[{i}]"));
                collect(item, key, out)?;
                key.truncate(len);
            }
        }
        toml::Value::String(s) => {
            if let Some(r) = parse_reference(s).map_err(|e| anyhow::anyhow!("{key}: {e}"))? {
                out.push((key.clone(), r));
            }
        }
        _ => {}
    }
    Ok(())
}

/// The value at a path [`collect`] wrote (`a.b[2].c`).
fn at_path<'a>(mut value: &'a mut toml::Value, path: &str) -> Option<&'a mut toml::Value> {
    for part in path.split('.') {
        let (name, indexes) = match part.find('[') {
            Some(i) => (&part[..i], &part[i..]),
            None => (part, ""),
        };
        if !name.is_empty() {
            value = value.as_table_mut()?.get_mut(name)?;
        }
        for index in indexes.split('[').filter(|s| !s.is_empty()) {
            let i: usize = index.trim_end_matches(']').parse().ok()?;
            value = value.as_array_mut()?.get_mut(i)?;
        }
    }
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_parse_as_the_console_shows_them() {
        assert_eq!(parse_reference("plain").unwrap(), None);
        assert_eq!(
            parse_reference("gcp-sm://projects/p/secrets/token").unwrap(),
            Some(SecretRef::Gcp {
                version: "projects/p/secrets/token/versions/latest".into()
            })
        );
        assert_eq!(
            parse_reference("gcp-sm://projects/p/secrets/token/versions/3").unwrap(),
            Some(SecretRef::Gcp {
                version: "projects/p/secrets/token/versions/3".into()
            })
        );
        assert_eq!(
            parse_reference(
                "aws-sm://arn:aws:secretsmanager:eu-west-1:1:secret:fcp/db-AbCd#password"
            )
            .unwrap(),
            Some(SecretRef::Aws {
                id: "arn:aws:secretsmanager:eu-west-1:1:secret:fcp/db-AbCd".into(),
                key: Some("password".into())
            })
        );
        assert_eq!(
            parse_reference("aws-sm://fcp/token").unwrap(),
            Some(SecretRef::Aws {
                id: "fcp/token".into(),
                key: None
            })
        );
        for bad in [
            "gcp-sm://projects/p",
            "gcp-sm://projects/p/secrets/",
            "gcp-sm://projects/p/secrets/s/versions",
            "gcp-sm://projects/p/keys/s",
            "aws-sm://",
            "aws-sm://name#",
        ] {
            assert!(parse_reference(bad).is_err(), "{bad} should be refused");
        }
    }

    #[test]
    fn toml_paths_find_what_they_name() {
        let mut v: toml::Value =
            toml::from_str("[a]\nb = [\"x\", { c = \"y\" }]\n[d]\ne_file = \"aws-sm://f\"\n")
                .unwrap();
        let mut found = Vec::new();
        collect(&v, &mut String::new(), &mut found).unwrap();
        assert!(
            found.is_empty(),
            "plain strings and *_file keys are not references here"
        );
        *at_path(&mut v, "a.b[1].c").unwrap() = toml::Value::String("z".into());
        assert_eq!(v["a"]["b"][1]["c"].as_str(), Some("z"));
    }
}
