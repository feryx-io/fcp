-- Email deliveries (docs/VOICEMAIL_PIN_AND_EMAIL.md §2.6): every email sent
-- for a tenant or the platform, with its status, attempts and last error.
-- A voicemail's email is queued when the message is recorded and claimed by
-- an events server when due, so the wait for a transcription and the
-- retries outlive a restart. One voicemail email per message: an event
-- handed over twice queues nothing the second time.
CREATE TABLE IF NOT EXISTS email_deliveries (
    id                     BIGSERIAL PRIMARY KEY,
    tenant_id              TEXT REFERENCES tenants(id) ON DELETE CASCADE,
    kind                   TEXT NOT NULL CHECK (kind IN ('voicemail', 'test')),
    reference              TEXT,
    to_address             TEXT NOT NULL,
    subject                TEXT NOT NULL,
    status                 TEXT NOT NULL
                           CHECK (status IN ('pending', 'retrying', 'sent', 'failed')),
    attempts               INTEGER NOT NULL DEFAULT 0,
    error                  TEXT,
    awaiting_transcription BOOLEAN NOT NULL DEFAULT false,
    created_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    next_attempt_at        TIMESTAMPTZ,
    sent_at                TIMESTAMPTZ,
    updated_at             TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_email_deliveries_reference
    ON email_deliveries (kind, reference) WHERE reference IS NOT NULL AND kind <> 'test';

CREATE INDEX IF NOT EXISTS idx_email_deliveries_due
    ON email_deliveries (next_attempt_at) WHERE status IN ('pending', 'retrying');

CREATE INDEX IF NOT EXISTS idx_email_deliveries_tenant
    ON email_deliveries (tenant_id, id DESC);

-- A mailbox whose messages are deleted once emailed (Q8): for people who
-- want voicemail only in their inbox. Off by default.
ALTER TABLE voicemail_mailboxes
    ADD COLUMN IF NOT EXISTS delete_after_email BOOLEAN NOT NULL DEFAULT false;

-- A retention run's count of the emails it forgot, which go with the CDRs.
ALTER TABLE retention_runs
    ADD COLUMN IF NOT EXISTS email_deliveries_deleted BIGINT NOT NULL DEFAULT 0;
