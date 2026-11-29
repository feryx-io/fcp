-- Storage monitoring (docs/STORAGE_MONITORING.md T1): the platform's
-- warning and critical levels (one row), and the level last told for each
-- disk (`<site>/<host>/<device>`), so a rise is said once and a recovery
-- once.
CREATE TABLE IF NOT EXISTS storage_levels (
    id          SMALLINT PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    levels      JSONB NOT NULL,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS storage_notices (
    disk        TEXT PRIMARY KEY,
    level       TEXT NOT NULL,
    noticed_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
