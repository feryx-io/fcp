-- Web sign-in lockouts kept as they happen (docs/SIGN_IN_SECURITY.md §2.4):
-- an account, a username that names no account, or an address that failed
-- too often, with the addresses the failures came from. Kept 90 days, as
-- the SIP block history is.

CREATE TABLE IF NOT EXISTS sign_in_lockouts (
    id           BIGSERIAL PRIMARY KEY,
    kind         TEXT NOT NULL CHECK (kind IN ('account', 'unknown_account', 'source')),
    tenant_id    UUID,
    user_id      UUID,
    username     TEXT,
    source_ips   TEXT[] NOT NULL DEFAULT '{}',
    usernames    TEXT[] NOT NULL DEFAULT '{}',
    attempts     INTEGER NOT NULL,
    locked_at    TIMESTAMPTZ NOT NULL,
    locked_until TIMESTAMPTZ NOT NULL,
    unlocked_at  TIMESTAMPTZ,
    unlocked_by  TEXT
);

CREATE INDEX IF NOT EXISTS sign_in_lockouts_username
    ON sign_in_lockouts (lower(username), id DESC);
CREATE INDEX IF NOT EXISTS sign_in_lockouts_source
    ON sign_in_lockouts ((source_ips[1]), id DESC) WHERE kind = 'source';
CREATE INDEX IF NOT EXISTS sign_in_lockouts_locked_at ON sign_in_lockouts (locked_at);
