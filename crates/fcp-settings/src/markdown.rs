//! `docs/SETTINGS.md`, rendered from the catalog and checked by CI.

use crate::catalog::{Apply, Scope, Service, Setting, Takes};
use serde_json::Value;
use std::fmt::Write;

/// The whole document.
pub fn render(services: &[Service]) -> String {
    let mut out = String::new();
    out.push_str(
        "# Settings\n\n\
         Every setting of every service, generated from the catalog in \
         `crates/fcp-settings` (`docs/CONFIGURATION_IN_DATABASE.md` §2.1). \
         Do not edit: run `FCP_WRITE_SETTINGS=1 cargo test -p fcp-settings --test catalog` \
         after changing a configuration struct, and CI compares the result.\n\n\
         Each setting is:\n\n\
         - **scope**: `platform` (one value for the deployment), `service` \
         (every node of the kind) or `node` (one machine; may be set for the \
         kind as a default);\n\
         - **applied**: `live` (taken without a restart; `live, for new calls` \
         and the like when what is running keeps the value it started with), \
         `restart (why)` (one of a closed list: `socket`, `pool`, `directory`, \
         `device`, `lifeline`, `counting`, `store`, or `not yet live` for what \
         phases L1–L5 of `docs/LIVE_SETTINGS.md` make live; then the reason a \
         running process cannot take it), `bootstrap` (needed before \
         the database is reached, so given by the node's file or environment \
         and never stored), `never read` (accepted with a warning for one \
         release, then refused) or `content` (records that move to a table of \
         their own, §2.9);\n\
         - **secret**: stored sealed and never shown.\n\n\
         A key is written as the file writes it. `[]` stands for any entry of \
         an array of tables and `*` for any name of a table of tables.\n\n",
    );
    out.push_str("| service | binary | settings | read from |\n|---|---|---|---|\n");
    for service in services {
        let count = service.settings().map(|s| s.len()).unwrap_or(0);
        let _ = writeln!(
            out,
            "| [{kind}](#{kind}) | `{binary}` | {count} | {from} |",
            kind = service.kind,
            binary = service.binary,
            from = if service.reads_store {
                "the store"
            } else {
                "its file, at startup"
            },
        );
    }
    out.push_str(
        "\n## Shared keys\n\n\
         One platform setting each, stored under its first name and read by \
         each service under its own (`docs/CONFIGURATION_IN_DATABASE.md` \
         §2.10). Set the first name; the others are refused at the platform.\n\n\
         | stored as | also read as |\n|---|---|\n",
    );
    for (shared, also) in crate::store::SHARED_KEYS {
        let names: Vec<String> = also
            .iter()
            .map(|(kind, key)| format!("{kind} `{key}`"))
            .collect();
        let _ = writeln!(out, "| `{shared}` | {} |", names.join(", "));
    }
    for service in services {
        out.push('\n');
        render_service(&mut out, service);
    }
    out
}

fn render_service(out: &mut String, service: &Service) {
    let _ = writeln!(out, "## {}\n", service.kind);
    if !service.reads_store {
        let _ = writeln!(
            out,
            "`{}` still reads its file at startup, so until it moves to the \
             store every change below takes a restart, whatever its mark says. \
             The marks are what it will do once it has moved.\n",
            service.binary
        );
    }
    let settings = match service.settings() {
        Ok(s) => s,
        Err(problems) => {
            let _ = writeln!(out, "The catalog is incomplete:\n");
            for p in problems {
                let _ = writeln!(out, "- {p}");
            }
            return;
        }
    };
    let mut table = String::new();
    for s in &settings {
        let section = section_of(&s.key);
        if section != table {
            let title = if section.is_empty() {
                "Top level".to_string()
            } else {
                format!("`[{section}]`")
            };
            let _ = writeln!(
                out,
                "\n### {title}\n\n| key | type | default | scope | applied | description |\n|---|---|---|---|---|---|"
            );
            table = section;
        }
        let _ = writeln!(
            out,
            "| `{key}` | {kind} | {default} | {scope} | {applied} | {description} |",
            key = s.key,
            kind = cell(&kind(s)),
            default = default(s),
            scope = scope(s),
            applied = cell(&applied(&s.apply)),
            description = cell(&s.description),
        );
    }
}

/// The table a key is in: all but its last part.
fn section_of(key: &str) -> String {
    key.rsplit_once('.')
        .map(|(section, _)| section.to_string())
        .unwrap_or_default()
}

fn kind(s: &Setting) -> String {
    match &s.format {
        Some(f) => format!("{} ({f})", s.kind),
        None => s.kind.clone(),
    }
}

fn default(s: &Setting) -> String {
    if s.secret {
        return "secret".into();
    }
    match &s.default {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(t)) if t.is_empty() => "`\"\"`".into(),
        Some(Value::String(t)) => format!("`{}`", t.replace('|', "\\|")),
        Some(Value::Array(a)) if a.is_empty() => "`[]`".into(),
        Some(Value::Object(o)) if o.is_empty() => "`{}`".into(),
        Some(v) => {
            let t = v.to_string();
            if t.len() > 60 {
                "(see the description)".into()
            } else {
                format!("`{}`", t.replace('|', "\\|"))
            }
        }
    }
}

fn scope(s: &Setting) -> &'static str {
    match s.scope {
        Some(Scope::Platform) => "platform",
        Some(Scope::Service) => "service",
        Some(Scope::Node) => "node",
        None => "",
    }
}

fn applied(apply: &Apply) -> String {
    match apply {
        Apply::Live(Takes::AtOnce) => "live".into(),
        Apply::Live(Takes::ForNew(new)) => format!("live, for new {new}"),
        Apply::Restart(r) => format!("restart ({}): {}", r.because.words(), r.reason),
        Apply::Bootstrap => "bootstrap".into(),
        Apply::Unused(why) => format!("never read: {why}"),
        Apply::Content(to) => format!("content: {to}"),
    }
}

/// Text fit for a table cell: one line, pipes escaped.
fn cell(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('|', "\\|")
}
