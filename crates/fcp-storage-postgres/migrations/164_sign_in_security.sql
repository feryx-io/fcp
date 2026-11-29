-- Sign-in security (docs/SIGN_IN_SECURITY.md S2): the platform's limits
-- (one row), allow and deny rules on SIP sources, and the blocks every node
-- made, recorded by the admin from Redis's stream (90 days).

CREATE TABLE IF NOT EXISTS sign_in_security (
    id          SMALLINT PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    sip         JSONB NOT NULL,
    web         JSONB NOT NULL,
    updated_by  TEXT,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS sip_source_rules (
    id          UUID PRIMARY KEY,
    network     TEXT NOT NULL,
    action      TEXT NOT NULL CHECK (action IN ('allow', 'deny')),
    note        TEXT,
    created_by  TEXT,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at  TIMESTAMPTZ
);

CREATE TABLE IF NOT EXISTS sip_auth_blocks (
    id            BIGSERIAL PRIMARY KEY,
    stream_id     TEXT NOT NULL UNIQUE,
    source        TEXT NOT NULL,
    node_id       TEXT NOT NULL,
    site_id       TEXT,
    blocked_at    TIMESTAMPTZ NOT NULL,
    until         TIMESTAMPTZ NOT NULL,
    failures      INTEGER NOT NULL,
    usernames     TEXT[] NOT NULL DEFAULT '{}',
    realm         TEXT,
    unblocked_at  TIMESTAMPTZ,
    unblocked_by  TEXT
);
CREATE INDEX IF NOT EXISTS sip_auth_blocks_source ON sip_auth_blocks (source, id DESC);
CREATE INDEX IF NOT EXISTS sip_auth_blocks_blocked_at ON sip_auth_blocks (blocked_at);
