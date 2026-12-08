-- The platform's header manipulation rules (docs/CONFIGURATION_IN_DATABASE.md
-- C9d): what [core.header_manipulation] rules (SBC) and [header_manipulation]
-- rules (call manager) held, moved here at each node's first start. A
-- trunk's `header_rules` names them; the platform's, so not journaled for
-- sites (a site keeps its own).
CREATE TABLE IF NOT EXISTS header_rules (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    priority    INTEGER NOT NULL,
    enabled     BOOLEAN NOT NULL DEFAULT TRUE,
    -- The whole rule as the file wrote it (direction, message type,
    -- methods, conditions, actions), its name and priority mirrored above.
    rule        JSONB NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- Names are matched exactly where a trunk names one.
CREATE UNIQUE INDEX IF NOT EXISTS header_rules_name ON header_rules (name);
