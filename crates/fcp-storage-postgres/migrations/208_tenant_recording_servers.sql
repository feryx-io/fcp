-- A tenant's own SIPREC recording servers beside the platform's
-- (docs/SIPREC.md §2.3, §7 Q4), and a server's digest password sealed at
-- rest: kept apart from `entry`, which never holds it.
ALTER TABLE siprec
    ADD COLUMN IF NOT EXISTS tenant_id TEXT REFERENCES tenants(id) ON DELETE CASCADE,
    ADD COLUMN IF NOT EXISTS secret TEXT;

-- Rules stay the platform's (an SBC's).
ALTER TABLE siprec
    ADD CONSTRAINT siprec_tenant_servers_only CHECK (tenant_id IS NULL OR kind = 'server');

-- A name is unique among the platform's, and among each tenant's.
DROP INDEX IF EXISTS siprec_kind_name;
CREATE UNIQUE INDEX IF NOT EXISTS siprec_owner_kind_name
    ON siprec (COALESCE(tenant_id, ''), kind, name);
CREATE INDEX IF NOT EXISTS siprec_tenant ON siprec (tenant_id) WHERE tenant_id IS NOT NULL;
