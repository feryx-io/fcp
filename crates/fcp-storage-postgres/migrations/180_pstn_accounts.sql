-- Cloud PSTN provider accounts (docs/CLOUD_PSTN_PROVIDERS.md §3.1, P1): an
-- account with Twilio or Telnyx kept by whoever pays — the platform
-- (tenant_id null) or a tenant. `credentials` is one JSON document sealed
-- with encryption at rest; `id` is TEXT so the re-encrypt pass can address
-- the row.
CREATE TABLE IF NOT EXISTS pstn_accounts (
    id             TEXT PRIMARY KEY,
    tenant_id      TEXT REFERENCES tenants(id) ON DELETE CASCADE,
    provider       TEXT NOT NULL CHECK (provider IN ('twilio', 'telnyx')),
    name           TEXT NOT NULL,
    credentials    TEXT NOT NULL,
    settings       JSONB NOT NULL DEFAULT '{}'::jsonb,
    status         TEXT NOT NULL DEFAULT 'unchecked'
                   CHECK (status IN ('unchecked', 'ok', 'failing')),
    status_reason  TEXT,
    checked_at     TIMESTAMPTZ,
    created_by     TEXT,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- One name per owner; the platform's accounts are their own owner.
CREATE UNIQUE INDEX IF NOT EXISTS pstn_accounts_owner_name
    ON pstn_accounts (COALESCE(tenant_id, ''), lower(name));

-- A platform account offered to a tenant: whether it may buy numbers from
-- it, and how many it may hold there (none: no limit).
CREATE TABLE IF NOT EXISTS pstn_account_tenants (
    account_id   TEXT NOT NULL REFERENCES pstn_accounts(id) ON DELETE CASCADE,
    tenant_id    TEXT NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    may_buy      BOOLEAN NOT NULL DEFAULT TRUE,
    max_numbers  INTEGER CHECK (max_numbers >= 0),
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (account_id, tenant_id)
);
CREATE INDEX IF NOT EXISTS pstn_account_tenants_tenant ON pstn_account_tenants (tenant_id);
