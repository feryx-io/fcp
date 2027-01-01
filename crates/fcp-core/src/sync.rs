//! The sync journal (`docs/HYBRID_CONTROL_PLANE.md` §3.2, phase 2): what
//! changed, per tenant, in the tables a site needs — written by triggers
//! (migration 079), read by the cloud's link to feed a site. An entry
//! names a table and a row and says it was put or deleted; the object
//! itself is read at feed time.

use crate::TenantId;
use anyhow::Result as AnyhowResult;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::time::SystemTime;

/// The tables a site's slice is made of, as the journal names them.
/// `rates` journals under its plan, so a link sees `rate_plans`.
pub const SYNC_TABLES: &[&str] = &[
    "tenants",
    "users",
    "user_calling_settings",
    "schedules",
    "classes_of_service",
    "devices",
    "extensions",
    "line_bindings",
    "phone_numbers",
    "routing_rules",
    "lcr_routes",
    "trunks",
    "queue_configs",
    "flows",
    "prompts",
    "config_templates",
    "conference_meetings",
    "locations",
    "emergency_networks",
    "emergency_configs",
    "rate_plans",
    "rates",
    // Single sign-on at a site (docs/IDENTITY_AND_DEVICES.md Q11): the
    // tenant's providers, their client secrets sealed with the site's own
    // key, and the identities its users have at them.
    "identity_providers",
    "user_identities",
    // Groups and who is in them (docs/USERS.md §5): the roles a site's
    // users hold, and a queue's agents.
    "groups",
    // Firmware targets, each carrying its image (docs/PROVISIONING.md §11);
    // the link fetches the images themselves.
    "firmware_targets",
    "group_members",
    // The tenant's brand, carrying what its assets are (docs/BRANDING.md);
    // the link fetches their bytes by hash.
    "tenant_brands",
    // Users' own contacts (docs/RECORD_AND_CONTACTS.md §3), tombstones
    // included; a site writes its own and ships them up.
    "personal_contacts",
    // Presence a person sets (docs/PRESENCE.md §3): users' own statuses
    // (tombstones included) and the one each chose; a site writes its own
    // and ships them up.
    "presence_statuses",
    "user_presence",
    // The tenant's own email relay (docs/VOICEMAIL_PIN_AND_EMAIL.md §2.7),
    // its password sealed again with the site's key; the site's voicemail
    // email goes out through it.
    "email_relays",
    // Parking lots (docs/PARKING.md phase 4); a site parks in its own Redis.
    "parking_lots",
    // Hunt and pickup groups (docs/CONFIGURATION_IN_DATABASE.md C9c).
    "hunt_groups",
    "pickup_groups",
    // Account codes (C9c2): the policy, matter codes and authorization
    // codes, an authorization code sealed again with the site's key; a site
    // asks for them as the cloud does.
    "account_code_policies",
    "client_matter_codes",
    "authorization_codes",
    // The tenant's speech and its own vendor accounts
    // (docs/TENANT_SPEECH.md S5), an account's key sealed with the site's
    // own key.
    "tenant_speech",
    "speech_accounts",
    // Speech caps (docs/SPEECH_CAPS.md C3): the cloud's cap on each capped
    // provider and the month's speech by where it was spoken; the link keeps
    // what was spoken elsewhere beside the site's own.
    "site_speech_caps",
    // Dial plans (docs/LOCATION_DIAL_PLANS.md L4): the tenant's and each
    // location's, which site serves it among them.
    "tenant_dial_plans",
    "location_dial_plans",
    // A site's own SNMP destinations (docs/SNMP.md §2.8, N7), their
    // secrets sealed again with the site's key; each link keeps its own
    // site's.
    "snmp_destinations",
    // Phone models (docs/PHONE_MODELS.md §6): the platform's, journaled
    // under every tenant with a site, and the tenant's own and overrides.
    // The platform's templates reach sites under `config_templates` the
    // same way.
    "phone_models",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncOp {
    Put,
    Delete,
}

impl SyncOp {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "put" => Some(Self::Put),
            "delete" => Some(Self::Delete),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalEntry {
    pub seq: i64,
    pub tenant_id: TenantId,
    pub table: String,
    pub row_id: String,
    pub op: SyncOp,
    pub at: SystemTime,
}

/// The journal, as the cloud's link reads it.
#[async_trait]
pub trait SyncStore: Send + Sync {
    /// The newest sequence number written, over every tenant; 0 when
    /// nothing has been journaled.
    async fn journal_head(&self) -> AnyhowResult<i64>;

    /// A tenant's entries after `since`, oldest first, at most `limit`.
    async fn journal_after(
        &self,
        tenant_id: &TenantId,
        since: i64,
        limit: usize,
    ) -> AnyhowResult<Vec<JournalEntry>>;
}
