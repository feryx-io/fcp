-- Voicemail PINs (docs/VOICEMAIL_PIN_AND_EMAIL.md §2.1, §2.3): a tenant's PIN
-- policy, the platform's default, and each mailbox's wrong PINs across calls
-- with its lock, kept apart from the mailbox row so saving a mailbox never
-- overwrites a count another node just made.

ALTER TABLE tenants ADD COLUMN IF NOT EXISTS voicemail_pin_json JSONB;

CREATE TABLE IF NOT EXISTS platform_policies (
    name       TEXT PRIMARY KEY,
    value      JSONB NOT NULL,
    updated_by TEXT,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS voicemail_pin_locks (
    mailbox_id      TEXT PRIMARY KEY REFERENCES voicemail_mailboxes (id) ON DELETE CASCADE,
    tenant_id       TEXT NOT NULL,
    failed_attempts INTEGER NOT NULL DEFAULT 0,
    locked          BOOLEAN NOT NULL DEFAULT false,
    locked_at       TIMESTAMPTZ,
    locked_until    TIMESTAMPTZ,
    last_failed_at  TIMESTAMPTZ,
    last_caller     TEXT
);

CREATE INDEX IF NOT EXISTS voicemail_pin_locks_tenant ON voicemail_pin_locks (tenant_id);
