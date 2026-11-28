-- Dial plans (docs/LOCATION_DIAL_PLANS.md L1): a tenant's (numbering,
-- site prefix, operator, default extension length) and each location's
-- (extension length, operator on 0, site code, outside prefix), as JSON.
CREATE TABLE IF NOT EXISTS tenant_dial_plans (
    tenant_id   TEXT PRIMARY KEY REFERENCES tenants(id) ON DELETE CASCADE,
    plan        JSONB NOT NULL,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS location_dial_plans (
    location_id TEXT PRIMARY KEY,
    tenant_id   TEXT NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    plan        JSONB NOT NULL,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS location_dial_plans_tenant ON location_dial_plans (tenant_id);
