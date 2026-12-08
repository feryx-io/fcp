-- Hunt groups and pickup groups per tenant
-- (docs/CONFIGURATION_IN_DATABASE.md C9c): what a call manager's
-- [pbx.hunt_groups] and [pbx.pickup_groups] held, moved here at its first
-- start. Journaled for sites, as the rest of the dial plan is.
CREATE TABLE IF NOT EXISTS hunt_groups (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    extension TEXT NOT NULL,
    name TEXT NOT NULL,
    strategy TEXT NOT NULL DEFAULT 'simultaneous',
    members JSONB NOT NULL DEFAULT '[]',
    ring_timeout_secs INTEGER NOT NULL DEFAULT 20,
    total_timeout_secs INTEGER NOT NULL DEFAULT 30,
    no_answer_destination TEXT,
    skip_busy BOOLEAN NOT NULL DEFAULT FALSE,
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_hunt_groups_tenant_extension
    ON hunt_groups (tenant_id, extension);

CREATE TABLE IF NOT EXISTS pickup_groups (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    name TEXT NOT NULL,
    members JSONB NOT NULL DEFAULT '[]',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_pickup_groups_tenant_name
    ON pickup_groups (tenant_id, lower(name));

DROP TRIGGER IF EXISTS sync_journal ON hunt_groups;
CREATE TRIGGER sync_journal AFTER INSERT OR UPDATE OR DELETE ON hunt_groups
    FOR EACH ROW EXECUTE FUNCTION fcp_sync_journal('id', 'tenant_id');
DROP TRIGGER IF EXISTS sync_journal ON pickup_groups;
CREATE TRIGGER sync_journal AFTER INSERT OR UPDATE OR DELETE ON pickup_groups
    FOR EACH ROW EXECUTE FUNCTION fcp_sync_journal('id', 'tenant_id');
