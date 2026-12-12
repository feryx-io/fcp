//! `#[section]`: every field of a configuration struct says what it is
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.1).
//!
//! Put it above the struct's `#[derive]`, which must include
//! `schemars::JsonSchema`. Each named field then needs a `///` description and
//! one `#[setting(...)]`:
//!
//! ```ignore
//! #[fcp_settings_macros::section]
//! #[derive(Debug, Clone, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
//! pub struct SipSection {
//!     /// UDP bind address.
//!     #[setting(node, restart = "the socket is bound at startup", because = socket)]
//!     pub udp_bind: String,
//! }
//! ```
//!
//! The marks:
//! - scope: `platform`, `service` (every node of the kind) or `node`;
//! - apply: `live`, `live = "calls"` (applied to what starts after the
//!   change: one of `calls`, `connections`, `requests`, `rooms`, `records`,
//!   `passes`), `restart = "why", because = socket`, or `bootstrap` (needed
//!   before the database is reached: never stored, so it takes no scope).
//!   A restart-only setting names one of a closed list of reasons
//!   (`docs/LIVE_SETTINGS.md` §3.1): `socket`, `pool`, `directory`,
//!   `device`, `lifeline`, `counting`, `store`, or `not_yet_live` (made live
//!   by phases L1–L5);
//! - `secret`: stored sealed, never returned;
//! - `format = "..."`: `address`, `cidr`, `url`, `duration`, `path`, `uri`;
//! - `default = "..."`: the default as the page and `docs/SETTINGS.md` show
//!   it, for a default made at run time (a random node id);
//! - `section`: a nested table whose own fields carry the marks;
//! - `unused = "why"`: never read; accepted with a warning for one release,
//!   then refused (Q11);
//! - `content = "where it goes"`: a platform's or tenant's records kept in a
//!   file (trunks, queues, push apps), which move to tables of their own
//!   rather than settings (§2.9). Its schema is any JSON, so its types need
//!   none.
//!
//! Each becomes a `#[schemars(extend("x-fcp-…" = …))]`, so the catalog reads
//! them from the struct's JSON Schema. A field without a description or a
//! mark does not compile. A field serde skips needs neither.

use proc_macro::TokenStream;
use proc_macro2::Span;
use quote::quote;
use syn::{
    parse_macro_input, punctuated::Punctuated, spanned::Spanned, Attribute, Error, Expr, ExprLit,
    Fields, ItemStruct, Lit, Meta, Token,
};

const SCOPES: [&str; 3] = ["platform", "service", "node"];
const FORMATS: [&str; 6] = ["address", "cidr", "url", "duration", "path", "uri"];
/// What a live setting is applied to when not at once (`live = "calls"`).
const NEW: [&str; 6] = [
    "calls",
    "connections",
    "requests",
    "rooms",
    "records",
    "passes",
];
/// Why a setting takes a restart (`because = socket`): the closed list of
/// `docs/LIVE_SETTINGS.md` §3.1.
const BECAUSE: [&str; 8] = [
    "socket",
    "pool",
    "directory",
    "device",
    "lifeline",
    "counting",
    "store",
    "not_yet_live",
];

#[proc_macro_attribute]
pub fn section(attr: TokenStream, item: TokenStream) -> TokenStream {
    if !attr.is_empty() {
        return Error::new(Span::call_site(), "#[section] takes no arguments")
            .to_compile_error()
            .into();
    }
    let mut item = parse_macro_input!(item as ItemStruct);
    let mut errors: Option<Error> = None;
    let mut push = |e: Error| match &mut errors {
        Some(all) => all.combine(e),
        None => errors = Some(e),
    };
    let Fields::Named(fields) = &mut item.fields else {
        return Error::new(item.span(), "#[section] is for a struct with named fields")
            .to_compile_error()
            .into();
    };
    for field in fields.named.iter_mut() {
        let name = field
            .ident
            .as_ref()
            .map(|i| i.to_string())
            .unwrap_or_default();
        let marks: Vec<Attribute> = field
            .attrs
            .iter()
            .filter(|a| a.path().is_ident("setting"))
            .cloned()
            .collect();
        field.attrs.retain(|a| !a.path().is_ident("setting"));
        if serde_skips(&field.attrs) {
            if let Some(mark) = marks.first() {
                push(Error::new(
                    mark.span(),
                    format!("`{name}` is skipped by serde: it is not a setting"),
                ));
            }
            continue;
        }
        if !field.attrs.iter().any(|a| a.path().is_ident("doc")) {
            push(Error::new(
                field.span(),
                format!("setting `{name}` needs a /// description"),
            ));
        }
        let mark = match marks.as_slice() {
            [one] => one,
            [] => {
                push(Error::new(
                    field.span(),
                    format!(
                        "setting `{name}` needs #[setting(...)]: its scope and how it is applied"
                    ),
                ));
                continue;
            }
            [_, second, ..] => {
                push(Error::new(second.span(), "one #[setting(...)] per field"));
                continue;
            }
        };
        match extensions(mark) {
            Ok((ext, true)) => field.attrs.push(syn::parse_quote!(
                #[schemars(with = "::serde_json::Value", extend(#(#ext),*))]
            )),
            Ok((ext, false)) => field
                .attrs
                .push(syn::parse_quote!(#[schemars(extend(#(#ext),*))])),
            Err(e) => push(e),
        }
    }
    match errors {
        Some(e) => {
            let e = e.to_compile_error();
            quote!(#e #item).into()
        }
        None => quote!(#item).into(),
    }
}

/// Whether serde never reads the field, so it is no setting.
fn serde_skips(attrs: &[Attribute]) -> bool {
    attrs
        .iter()
        .filter(|a| a.path().is_ident("serde"))
        .any(|a| {
            let mut skip = false;
            let _ = a.parse_nested_meta(|m| {
                if m.path.is_ident("skip") || m.path.is_ident("skip_deserializing") {
                    skip = true;
                }
                if m.input.peek(Token![=]) {
                    let _: Expr = m.value()?.parse()?;
                } else if m.input.peek(syn::token::Paren) {
                    let content;
                    syn::parenthesized!(content in m.input);
                    let _: proc_macro2::TokenStream = content.parse()?;
                }
                Ok(())
            });
            skip
        })
}

/// The `"x-fcp-…" = value` pairs one `#[setting(...)]` stands for, and
/// whether the field is content, whose schema is any JSON.
fn extensions(attr: &Attribute) -> syn::Result<(Vec<proc_macro2::TokenStream>, bool)> {
    let items = attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)?;
    let mut scope: Option<String> = None;
    let mut apply: Option<String> = None;
    let mut reason: Option<String> = None;
    let mut because: Option<String> = None;
    let mut for_new: Option<String> = None;
    let mut secret = false;
    let mut section = false;
    let mut unused: Option<String> = None;
    let mut content: Option<String> = None;
    let mut format: Option<String> = None;
    let mut default: Option<String> = None;
    for item in &items {
        let key = item
            .path()
            .get_ident()
            .map(|i| i.to_string())
            .unwrap_or_default();
        match (key.as_str(), item) {
            (s, Meta::Path(_)) if SCOPES.contains(&s) => {
                if scope.replace(s.to_string()).is_some() {
                    return Err(Error::new(item.span(), "one scope per setting"));
                }
            }
            ("live" | "bootstrap", Meta::Path(_)) => {
                if apply.replace(key.clone()).is_some() {
                    return Err(Error::new(item.span(), "one of live, restart or bootstrap"));
                }
            }
            ("live", Meta::NameValue(nv)) => {
                if apply.replace(key.clone()).is_some() {
                    return Err(Error::new(item.span(), "one of live, restart or bootstrap"));
                }
                let new = text(&nv.value, "live = \"calls\"")?;
                if !NEW.contains(&new.as_str()) {
                    return Err(Error::new(
                        nv.value.span(),
                        format!("live = \"...\" is one of {}", NEW.join(", ")),
                    ));
                }
                for_new = Some(new);
            }
            ("because", Meta::NameValue(nv)) => {
                let why = match &nv.value {
                    Expr::Path(p) => p.path.get_ident().map(|i| i.to_string()),
                    _ => None,
                };
                match why {
                    Some(w) if BECAUSE.contains(&w.as_str()) => because = Some(w),
                    _ => {
                        return Err(Error::new(
                            nv.value.span(),
                            format!("because = one of {}", BECAUSE.join(", ")),
                        ))
                    }
                }
            }
            ("restart", Meta::NameValue(nv)) => {
                if apply.replace(key.clone()).is_some() {
                    return Err(Error::new(item.span(), "one of live, restart or bootstrap"));
                }
                reason = Some(text(&nv.value, "restart = \"why it needs one\"")?);
            }
            ("restart", _) => {
                return Err(Error::new(
                    item.span(),
                    "restart = \"why\": a restart-only setting says why (§2.6)",
                ))
            }
            ("secret", Meta::Path(_)) => secret = true,
            ("section", Meta::Path(_)) => section = true,
            ("unused", Meta::NameValue(nv)) => {
                let why = text(&nv.value, "unused = \"why it is never read\"")?;
                if why.to_lowercase().starts_with("never read") {
                    return Err(Error::new(
                        nv.value.span(),
                        "say why it is never read; the catalog adds \"never read: \" itself",
                    ));
                }
                unused = Some(why)
            }
            ("content", Meta::NameValue(nv)) => {
                content = Some(text(&nv.value, "content = \"where it goes\"")?)
            }
            ("format", Meta::NameValue(nv)) => {
                let f = text(&nv.value, "format = \"...\"")?;
                if !FORMATS.contains(&f.as_str()) {
                    return Err(Error::new(
                        nv.value.span(),
                        format!("format is one of {}", FORMATS.join(", ")),
                    ));
                }
                format = Some(f);
            }
            ("default", Meta::NameValue(nv)) => default = Some(text(&nv.value, "default = \"...\"")?),
            _ => {
                return Err(Error::new(
                    item.span(),
                    "expected platform, service, node, live, live = \"calls\", \
                     restart = \"why\", because = socket, bootstrap, \
                     secret, section, unused = \"why\", content = \"where\", format = \"...\" or default = \"...\"",
                ))
            }
        }
    }
    match (reason.is_some(), because.is_some()) {
        (true, false) => {
            return Err(Error::new(
                attr.span(),
                "a restart-only setting names why with `because = ...`: socket, pool, \
                 directory, device, lifeline, counting, store or not_yet_live \
                 (docs/LIVE_SETTINGS.md §3.1)",
            ))
        }
        (false, true) => {
            return Err(Error::new(
                attr.span(),
                "`because` goes with `restart = \"why\"`",
            ))
        }
        _ => {}
    }
    let mut out = Vec::new();
    if section {
        // A section shared by several binaries may be held to a restart in
        // one that does not apply its live keys yet: every live key in it
        // is restart there, with this reason (`docs/LIVE_SETTINGS.md` §5).
        let held = apply.as_deref() == Some("restart");
        if scope.is_some()
            || (apply.is_some() && !held)
            || secret
            || unused.is_some()
            || content.is_some()
            || format.is_some()
            || for_new.is_some()
        {
            return Err(Error::new(
                attr.span(),
                "a section's own fields carry the marks: #[setting(section)] takes nothing else \
                 but restart = \"why\", because = ... for the live keys of a shared section \
                 this binary does not apply yet",
            ));
        }
        out.push(quote!("x-fcp-section" = true));
        if let (Some(reason), Some(because)) = (reason, because) {
            out.push(quote!("x-fcp-held-restart" = #reason));
            out.push(quote!("x-fcp-held-because" = #because));
        }
        return Ok((out, false));
    }
    if let Some(to) = content {
        if scope.is_some() || apply.is_some() || unused.is_some() {
            return Err(Error::new(
                attr.span(),
                "content is not a setting: #[setting(content = \"...\")] takes no scope or apply",
            ));
        }
        out.push(quote!("x-fcp-content" = #to));
        if secret {
            out.push(quote!("x-fcp-secret" = true));
        }
        return Ok((out, true));
    }
    if let Some(why) = unused {
        out.push(quote!("x-fcp-unused" = #why));
        if let Some(scope) = scope {
            out.push(quote!("x-fcp-scope" = #scope));
        }
        if let Some(apply) = apply {
            out.push(quote!("x-fcp-apply" = #apply));
        }
        return Ok((out, false));
    }
    let Some(apply) = apply else {
        return Err(Error::new(
            attr.span(),
            "a setting says how it is applied: live, restart = \"why\" or bootstrap",
        ));
    };
    match (&scope, apply.as_str()) {
        (Some(_), "bootstrap") => {
            return Err(Error::new(
                attr.span(),
                "a bootstrap setting is never stored, so it takes no scope",
            ))
        }
        (None, "live" | "restart") => {
            return Err(Error::new(
                attr.span(),
                "a setting has a scope: platform, service or node",
            ))
        }
        _ => {}
    }
    if let Some(scope) = scope {
        out.push(quote!("x-fcp-scope" = #scope));
    }
    out.push(quote!("x-fcp-apply" = #apply));
    if let Some(reason) = reason {
        out.push(quote!("x-fcp-restart" = #reason));
    }
    if let Some(because) = because {
        out.push(quote!("x-fcp-because" = #because));
    }
    if let Some(new) = for_new {
        out.push(quote!("x-fcp-for-new" = #new));
    }
    if secret {
        out.push(quote!("x-fcp-secret" = true));
    }
    if let Some(format) = format {
        out.push(quote!("x-fcp-format" = #format));
    }
    if let Some(default) = default {
        out.push(quote!("x-fcp-default" = #default));
    }
    Ok((out, false))
}

fn text(expr: &Expr, shape: &str) -> syn::Result<String> {
    match expr {
        Expr::Lit(ExprLit {
            lit: Lit::Str(s), ..
        }) if !s.value().trim().is_empty() => Ok(s.value()),
        _ => Err(Error::new(expr.span(), format!("expected {shape}"))),
    }
}
