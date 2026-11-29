-- Each tenant's storage (docs/STORAGE_MONITORING.md T3). Sizes for the two
-- file rows that had none: a call recording's, written when it stops (and
-- filled for older ones by whoever can see the file), and a greeting's.
-- tenant_storage keeps each day's usage by kind, the day's latest count.
ALTER TABLE call_recordings ADD COLUMN IF NOT EXISTS size_bytes BIGINT;
ALTER TABLE voicemail_greetings ADD COLUMN IF NOT EXISTS size_bytes BIGINT;

CREATE TABLE IF NOT EXISTS tenant_storage (
    tenant_id      TEXT NOT NULL,
    kind           TEXT NOT NULL,
    day            DATE NOT NULL,
    bytes          BIGINT NOT NULL,
    files          BIGINT NOT NULL,
    unknown_files  BIGINT NOT NULL DEFAULT 0,
    at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, kind, day)
);
