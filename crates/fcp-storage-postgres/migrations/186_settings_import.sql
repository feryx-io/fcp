-- Importing settings (docs/CONFIGURATION_IN_DATABASE.md §2.7, C2b): every
-- import kept, and the disagreements it found for an administrator to
-- settle. Nothing reads these tables to run a node.

CREATE TABLE IF NOT EXISTS settings_imports (
    id          BIGSERIAL PRIMARY KEY,
    -- `file` (a service's file), `export` (a layered document) or
    -- `config_settings` (the store before this one).
    source      TEXT NOT NULL,
    -- The service and node whose file it was.
    kind        TEXT,
    node        TEXT,
    -- An import made at most once: the upgrade's import of config_settings.
    once        TEXT UNIQUE,
    -- The change it saved; none when it wrote nothing.
    change_id   BIGINT,
    actor       TEXT NOT NULL,
    -- What it imported and left out, never a secret's value.
    report      JSONB NOT NULL DEFAULT '{}',
    at          TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS settings_conflicts (
    id          BIGSERIAL PRIMARY KEY,
    layer       TEXT NOT NULL CHECK (layer IN ('platform', 'service', 'node')),
    target      TEXT NOT NULL DEFAULT '',
    service     TEXT NOT NULL DEFAULT '',
    key         TEXT NOT NULL,
    secret      BOOLEAN NOT NULL DEFAULT false,
    -- The value in force when it was found; never a secret's.
    kept        JSONB,
    -- Every other value seen: [{source, node, value}], value never a secret's.
    seen        JSONB NOT NULL DEFAULT '[]',
    status      TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'settled')),
    import_id   BIGINT REFERENCES settings_imports (id) ON DELETE SET NULL,
    found_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    settled_at  TIMESTAMPTZ,
    settled_by  TEXT,
    -- `keep`: the value in force stands; `value`: another was set by change_id.
    resolution  TEXT CHECK (resolution IN ('keep', 'value')),
    change_id   BIGINT,
    CONSTRAINT settings_conflicts_no_secret CHECK (
        NOT secret OR (kept IS NULL AND NOT jsonb_path_exists(seen, '$[*].value ? (@ != null)'))
    ),
    CONSTRAINT settings_conflicts_settled CHECK (
        (status = 'open') = (settled_at IS NULL AND resolution IS NULL)
    )
);

-- One open conflict per key and layer; values seen later are added to it.
CREATE UNIQUE INDEX IF NOT EXISTS settings_conflicts_open_idx
    ON settings_conflicts (layer, target, service, key) WHERE status = 'open';
