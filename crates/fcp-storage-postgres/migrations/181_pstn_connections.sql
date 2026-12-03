-- Cloud PSTN provider connections (docs/CLOUD_PSTN_PROVIDERS.md §3.2, P2):
-- an account's connection is the provider's trunk and FCP's, made together
-- and kept together.
--
-- A platform account's connection makes a platform trunk, stored with no
-- tenant and loaded by every node beside its own [[trunks]]. The sync
-- journal skips a row with no tenant, so a platform trunk never reaches a
-- site.
ALTER TABLE trunks ALTER COLUMN tenant_id DROP NOT NULL;
-- One name among the platform's stored trunks, as a tenant's are unique
-- within the tenant.
CREATE UNIQUE INDEX IF NOT EXISTS trunks_platform_name
    ON trunks (lower(name)) WHERE tenant_id IS NULL;

-- The account whose connection made and keeps the trunk: read-only through
-- the trunks API. An account is not removed while its connection is.
ALTER TABLE trunks ADD COLUMN IF NOT EXISTS pstn_account_id TEXT
    REFERENCES pstn_accounts(id);
-- The caller IDs the provider accepts on this trunk (§3.5): a Twilio
-- connection's trunk keeps the account's numbers; null is any.
ALTER TABLE trunks ADD COLUMN IF NOT EXISTS owned_numbers TEXT[];

CREATE TABLE IF NOT EXISTS pstn_connections (
    account_id  TEXT PRIMARY KEY REFERENCES pstn_accounts(id) ON DELETE CASCADE,
    -- The provider's objects by id (trunk_sid, credential_list_sid;
    -- connection_id, outbound_voice_profile_id).
    refs        JSONB NOT NULL DEFAULT '{}'::jsonb,
    trunk_id    TEXT REFERENCES trunks(id) ON DELETE SET NULL,
    -- What the last look found different, each named.
    drift       JSONB NOT NULL DEFAULT '[]'::jsonb,
    checked_at  TIMESTAMPTZ,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
