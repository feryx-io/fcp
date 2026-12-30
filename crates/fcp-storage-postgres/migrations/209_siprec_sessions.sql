-- Where a call's recording went (docs/SIPREC.md §4.5): the file's row
-- says whether a recording server was sent it too, and each SIPREC
-- session — or a server's refusal — is a row of its own.
ALTER TABLE call_recordings
    ADD COLUMN IF NOT EXISTS destinations TEXT[] NOT NULL DEFAULT '{file}';
ALTER TABLE call_recordings
    ADD CONSTRAINT call_recordings_destinations_valid
    CHECK (cardinality(destinations) > 0
           AND destinations <@ ARRAY['file', 'siprec']::TEXT[]);

CREATE TABLE IF NOT EXISTS siprec_sessions (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    call_id TEXT NOT NULL,
    -- The file recorded beside it; the session outlives the file's row.
    recording_id TEXT,
    node_id TEXT,
    server_name TEXT NOT NULL,
    server_uri TEXT NOT NULL,
    sip_call_id TEXT,
    session_id TEXT,
    outcome TEXT NOT NULL
        CHECK (outcome IN ('recording', 'ended', 'server_ended', 'failed')),
    reason TEXT,
    started_at TIMESTAMPTZ NOT NULL,
    ended_at TIMESTAMPTZ,
    packets BIGINT NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS siprec_sessions_tenant_started
    ON siprec_sessions (tenant_id, started_at DESC, id);
CREATE INDEX IF NOT EXISTS siprec_sessions_started ON siprec_sessions (started_at DESC, id);
CREATE INDEX IF NOT EXISTS siprec_sessions_call ON siprec_sessions (call_id);
