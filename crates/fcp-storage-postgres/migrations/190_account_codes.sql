-- Account codes per tenant (docs/CONFIGURATION_IN_DATABASE.md C9c2): what a
-- call manager's [pbx.cmc] and [pbx.fac] held, moved here at its first
-- start, and asked for on the calls they name. An authorization code is a
-- credential: `code` is sealed by the field cipher when encryption at rest
-- is on. Journaled for sites, which ask for them too.
CREATE TABLE IF NOT EXISTS account_code_policies (
    tenant_id TEXT PRIMARY KEY,
    cmc JSONB NOT NULL,
    fac JSONB NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS client_matter_codes (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    code TEXT NOT NULL,
    description TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_client_matter_codes_tenant_code
    ON client_matter_codes (tenant_id, code);

CREATE TABLE IF NOT EXISTS authorization_codes (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    name TEXT NOT NULL,
    code TEXT NOT NULL,
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_authorization_codes_tenant_name
    ON authorization_codes (tenant_id, lower(name));
CREATE INDEX IF NOT EXISTS idx_authorization_codes_tenant
    ON authorization_codes (tenant_id);

DROP TRIGGER IF EXISTS sync_journal ON account_code_policies;
CREATE TRIGGER sync_journal AFTER INSERT OR UPDATE OR DELETE ON account_code_policies
    FOR EACH ROW EXECUTE FUNCTION fcp_sync_journal('tenant_id', 'tenant_id');
DROP TRIGGER IF EXISTS sync_journal ON client_matter_codes;
CREATE TRIGGER sync_journal AFTER INSERT OR UPDATE OR DELETE ON client_matter_codes
    FOR EACH ROW EXECUTE FUNCTION fcp_sync_journal('id', 'tenant_id');
DROP TRIGGER IF EXISTS sync_journal ON authorization_codes;
CREATE TRIGGER sync_journal AFTER INSERT OR UPDATE OR DELETE ON authorization_codes
    FOR EACH ROW EXECUTE FUNCTION fcp_sync_journal('id', 'tenant_id');
