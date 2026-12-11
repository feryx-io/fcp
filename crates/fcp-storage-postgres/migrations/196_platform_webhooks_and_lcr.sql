-- Configuration in the database, C9f1 (docs/CONFIGURATION_IN_DATABASE.md
-- §2.9): a call manager's `[events] webhooks` and an SBC's `[core.lcr]
-- routes` move out of node files into the tables tenants' webhooks and
-- least-cost routes already have, as the platform's rows: rows with no
-- tenant. Neither is journaled for sites (the journal skips a row without
-- a tenant), so a site keeps its own.

ALTER TABLE webhook_endpoints ALTER COLUMN tenant_id DROP NOT NULL;

-- One platform webhook per URL.
CREATE UNIQUE INDEX IF NOT EXISTS idx_webhook_endpoints_platform_url
    ON webhook_endpoints ((endpoint_json ->> 'url'))
    WHERE tenant_id IS NULL;

ALTER TABLE lcr_routes ALTER COLUMN tenant_id DROP NOT NULL;

-- One platform route per prefix and trunk, as a tenant has.
CREATE UNIQUE INDEX IF NOT EXISTS idx_lcr_routes_platform
    ON lcr_routes (prefix, trunk_id)
    WHERE tenant_id IS NULL;
