-- The platform's SIPREC recording servers and selective recording rules
-- (docs/CONFIGURATION_IN_DATABASE.md C9d3): what [core.siprec] servers and
-- rules held, moved here at each SBC's first start. The SBC's own recording
-- of the calls it carries, so the platform's and not journaled for sites (a
-- site's SBC keeps its own). The policy stays each SBC's setting.
CREATE TABLE IF NOT EXISTS siprec (
    id          TEXT PRIMARY KEY,
    -- 'server' or 'rule'.
    kind        TEXT NOT NULL CHECK (kind IN ('server', 'rule')),
    name        TEXT NOT NULL,
    enabled     BOOLEAN NOT NULL DEFAULT TRUE,
    -- A server's (lower is tried first); 0 for a rule.
    priority    INTEGER NOT NULL DEFAULT 0,
    -- The whole server or rule as the file wrote it, with its kind; its
    -- name, enabled and priority mirrored above.
    entry       JSONB NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS siprec_kind_name ON siprec (kind, name);
