-- Numbering by location (docs/LOCATION_DIAL_PLANS.md L2): an extension is
-- unique within its location, or across the tenant when it has none. A
-- tenant numbering across the tenant (the default) is still held to one
-- number per tenant by the API (fcp_api_core::v1::numbers), and a
-- tenant-wide extension by both.
ALTER TABLE extensions DROP CONSTRAINT IF EXISTS extensions_tenant_id_number_key;
CREATE UNIQUE INDEX IF NOT EXISTS extensions_tenant_location_number
    ON extensions (tenant_id, (COALESCE(location_id, '')), number);
CREATE INDEX IF NOT EXISTS extensions_tenant_number ON extensions (tenant_id, number);
