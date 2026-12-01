-- Email relays (docs/VOICEMAIL_PIN_AND_EMAIL.md §2.5): the platform's SMTP
-- relay (id 'platform', no tenant) and a tenant's own (id the tenant's id).
-- The password is sealed with encryption at rest; `id` is TEXT so the
-- re-encrypt pass can address the row.
CREATE TABLE IF NOT EXISTS email_relays (
    id            TEXT PRIMARY KEY,
    tenant_id     TEXT UNIQUE REFERENCES tenants(id) ON DELETE CASCADE,
    host          TEXT NOT NULL,
    port          INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
    security      TEXT NOT NULL CHECK (security IN ('starttls', 'tls', 'none')),
    username      TEXT,
    password      TEXT,
    from_address  TEXT NOT NULL,
    from_name     TEXT,
    reply_to      TEXT,
    updated_by    TEXT,
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK ((id = 'platform') = (tenant_id IS NULL))
);
