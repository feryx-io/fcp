//! A site's admin API (`docs/HYBRID_CONTROL_PLANE.md` §4): the objects the
//! link keeps in sync from the cloud — the tenant, its users, devices,
//! numbers, routes, flows and the rest of [`SYNCED_RESOURCES`] — are the
//! cloud's to change. When [`ApiState::managed_by`] names a cloud, a
//! write to one of them is refused here with that address, so an operator
//! at the site is sent where the change belongs and the site's copy never
//! drifts from the cloud's. Reads, and the runtime actions on those
//! resources (testing a trunk, an agent logging in or pausing), go through.

use crate::error::ApiError;
use crate::state::ApiState;
use axum::{
    extract::{Request, State},
    http::Method,
    middleware::Next,
    response::{IntoResponse, Response},
};

/// The API resources whose objects the link syncs, as path prefixes under
/// `/api/v1/`; every one is a table of `fcp_core::sync::SYNC_TABLES`, and
/// sites themselves, which only the cloud keeps.
pub const SYNCED_RESOURCES: &[&str] = &[
    "tenants",
    "sites",
    "users",
    "devices",
    "extensions",
    "line-bindings",
    "phone-numbers",
    // The rules are at `/routing/rules`; this said `routing-rules`, which no
    // route is, so a site's admin took edits the link then overwrote
    // (docs/DEEP_TESTING_2.md §9, D3).
    "routing/rules",
    "lcr-routes",
    "trunks",
    "queue-configs",
    "flows",
    "prompts",
    "config-templates",
    "conferences/meetings",
    "locations",
    "emergency/config",
    "emergency/networks",
    "rate-plans",
    "schedules",
    "classes-of-service",
    "identity-providers",
    "groups",
    // A tenant's firmware targets, and the platform's images, are the
    // cloud's (docs/PROVISIONING.md §11).
    "firmware",
    // The tenant's brand and its assets (docs/BRANDING.md).
    "branding",
    // Parking lots (docs/PARKING.md phase 4); the calls parked in them are
    // the site's own (`parking/calls`).
    "parking/lots",
    // Hunt and pickup groups (C9c).
    "hunt-groups",
    "pickup-groups",
    // Account codes (C9c2).
    "account-codes",
    // The tenant's speech and its own accounts (docs/TENANT_SPEECH.md S5);
    // a preview or an account's test is the site's own.
    "speech/settings",
    "speech/accounts",
    // Speech caps (docs/SPEECH_CAPS.md C3): the cloud's, carried down as
    // `site_speech_caps`; a site sets none of its own.
    "speech/caps",
    "system/speech/caps",
    // The platform's sign-in limits and rules come from the cloud
    // (docs/SIGN_IN_SECURITY.md S4); lifting a block is the site's own.
    "system/sign-in-security",
    // The tenant's dial plan (docs/LOCATION_DIAL_PLANS.md L4); a location's
    // is under `locations`.
    "dial-plan",
    // The tenant's PIN policy and the platform's default
    // (docs/VOICEMAIL_PIN_AND_EMAIL.md §2.7): the cloud's; a PIN check, a
    // lock and its unlock are the site's own.
    "voicemail/pin-policy",
    "system/voicemail/pin-policy",
    // The email relays (docs/VOICEMAIL_PIN_AND_EMAIL.md §2.7): the cloud's;
    // a test email is the site's own.
    "email/relay",
    "system/email/relay",
    // A site's SNMP destinations are made at the cloud on the site's page
    // (docs/SNMP.md §2.8); a test trap is the site's own.
    "system/snmp/destinations",
    // The phone model catalog and the platform's templates
    // (docs/PHONE_MODELS.md §6); a tenant's templates are under
    // `config-templates`.
    "phone-models",
    "system/phone-models",
    "system/config-templates",
];

/// Whether `path` (relative to the v1 root, no leading slash) is a synced
/// resource, and which; a runtime action on one is not.
pub fn synced_resource(path: &str) -> Option<&'static str> {
    let path = path.trim_start_matches('/');
    let resource = SYNCED_RESOURCES
        .iter()
        .copied()
        .find(|r| path == *r || path.starts_with(&format!("{r}/")))?;
    // Actions on a trunk or a queue's agents are the site's own.
    if matches!(
        resource,
        "trunks"
            | "speech/accounts"
            | "email/relay"
            | "system/email/relay"
            | "system/snmp/destinations"
    ) && path.ends_with("/test")
    {
        return None;
    }
    if resource == "system/sign-in-security" && path.starts_with("system/sign-in-security/blocked")
    {
        return None;
    }
    // A lock is counted where the call or sign-in lands: lifting it is the
    // site's own (docs/VOICEMAIL_PIN_AND_EMAIL.md §2.7).
    if resource == "users" && path.ends_with("/unlock") {
        return None;
    }
    Some(resource)
}

/// Refuse a write to a synced resource when this deployment is a site.
pub async fn refuse_synced_writes(
    State(state): State<ApiState>,
    req: Request,
    next: Next,
) -> Response {
    if let Some(cloud) = &state.managed_by {
        let method = req.method();
        if method != Method::GET && method != Method::HEAD && method != Method::OPTIONS {
            let path = req.uri().path();
            let path = path.strip_prefix("/api/v1").unwrap_or(path);
            if let Some(resource) = synced_resource(path) {
                return ApiError::Forbidden(format!(
                    "{resource} are managed by the cloud at {cloud}; make this change there and the link brings it here"
                ))
                .into_response();
            }
        }
    }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::synced_resource;

    /// A resource that names no route refuses nothing: every one is the
    /// first segments of a route the API has.
    #[test]
    fn every_synced_resource_is_a_route() {
        for resource in super::SYNCED_RESOURCES {
            let prefix = format!("/{resource}");
            assert!(
                crate::route_permissions::ROUTES.iter().any(|(_, path, _)| {
                    *path == prefix || path.starts_with(&format!("{prefix}/"))
                }),
                "SYNCED_RESOURCES names `{resource}`, which no route is"
            );
        }
    }

    #[test]
    fn synced_resources_are_matched_by_prefix_and_runtime_actions_pass() {
        assert_eq!(synced_resource("/users"), Some("users"));
        assert_eq!(synced_resource("users/alice/password"), Some("users"));
        assert_eq!(
            synced_resource("conferences/meetings/x"),
            Some("conferences/meetings")
        );
        assert_eq!(synced_resource("conferences/live/room/dial-out"), None);
        assert_eq!(synced_resource("emergency/notify-call"), None);
        assert_eq!(
            synced_resource("emergency/config"),
            Some("emergency/config")
        );
        assert_eq!(synced_resource("trunks/t1/test"), None);
        assert_eq!(synced_resource("trunks/t1"), Some("trunks"));
        assert_eq!(synced_resource("queues/sales/agents/a1/pause"), None);
        assert_eq!(
            synced_resource("queue-configs/sales"),
            Some("queue-configs")
        );
        assert_eq!(synced_resource("userspace"), None);
        assert_eq!(
            synced_resource("system/snmp/destinations/snmp-1"),
            Some("system/snmp/destinations")
        );
        assert_eq!(
            synced_resource("system/snmp/destinations/snmp-1/test"),
            None
        );
        assert_eq!(synced_resource("system/snmp/alarms/7/acknowledge"), None);
        assert_eq!(
            synced_resource("classes-of-service/cos-1"),
            Some("classes-of-service")
        );
        assert_eq!(synced_resource("schedules"), Some("schedules"));
        assert_eq!(
            synced_resource("routing/rules/rule-1"),
            Some("routing/rules")
        );
        // A site's lots are the cloud's; the calls parked in them its own.
        assert_eq!(synced_resource("parking/lots/lot-1"), Some("parking/lots"));
        assert_eq!(synced_resource("dial-plan"), Some("dial-plan"));
        assert_eq!(
            synced_resource("locations/loc-1/dial-plan"),
            Some("locations")
        );
        assert_eq!(synced_resource("parking/calls/4320/retrieve"), None);
        assert_eq!(synced_resource("speech/settings"), Some("speech/settings"));
        assert_eq!(
            synced_resource("voicemail/pin-policy"),
            Some("voicemail/pin-policy")
        );
        assert_eq!(synced_resource("users/alice/pin/unlock"), None);
        assert_eq!(synced_resource("email/relay"), Some("email/relay"));
        assert_eq!(synced_resource("system/email/relay/test"), None);
        assert_eq!(synced_resource("email/deliveries"), None);
        assert_eq!(synced_resource("users/alice/unlock"), None);
        assert_eq!(synced_resource("voicemail/mailboxes/mb-1/unlock"), None);
        assert_eq!(
            synced_resource("system/sign-in-security"),
            Some("system/sign-in-security")
        );
        assert_eq!(
            synced_resource("system/sign-in-security/rules/siprule-1"),
            Some("system/sign-in-security")
        );
        assert_eq!(
            synced_resource("system/sign-in-security/blocked/192.0.2.1"),
            None,
            "a site lifts its own blocks"
        );
        assert_eq!(
            synced_resource("speech/accounts/speech-1"),
            Some("speech/accounts")
        );
        assert_eq!(synced_resource("speech/accounts/speech-1/test"), None);
        assert_eq!(synced_resource("speech/preview"), None);
        assert_eq!(
            synced_resource("speech/caps/account:x"),
            Some("speech/caps")
        );
    }
}
