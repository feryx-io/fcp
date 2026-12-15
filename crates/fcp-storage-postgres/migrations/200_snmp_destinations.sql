-- SNMP destinations (docs/SNMP.md §2.6): the managers traps are sent to.
-- The community and the v3 user's passwords are sealed with encryption at
-- rest; `id` is TEXT so the re-encrypt pass can address the row. `site_id`
-- is a site's own destination (§2.8, phase N7); null is the platform's.
CREATE TABLE IF NOT EXISTS snmp_destinations (
    id                TEXT PRIMARY KEY,
    name              TEXT NOT NULL,
    host              TEXT NOT NULL,
    port              INTEGER NOT NULL DEFAULT 162 CHECK (port BETWEEN 1 AND 65535),
    version           TEXT NOT NULL CHECK (version IN ('v2c', 'v3')),
    community         TEXT,
    user_name         TEXT,
    auth              TEXT CHECK (auth IN ('sha1', 'sha224', 'sha256', 'sha384', 'sha512')),
    auth_password     TEXT,
    privacy           TEXT CHECK (privacy IN ('none', 'aes128', 'aes192', 'aes256')),
    privacy_password  TEXT,
    notify            TEXT NOT NULL DEFAULT 'trap' CHECK (notify IN ('trap', 'inform')),
    timeout_ms        INTEGER NOT NULL DEFAULT 5000 CHECK (timeout_ms BETWEEN 100 AND 60000),
    retries           INTEGER NOT NULL DEFAULT 3 CHECK (retries BETWEEN 0 AND 10),
    filter            JSONB NOT NULL DEFAULT '{}'::jsonb,
    rate_per_sec      INTEGER NOT NULL DEFAULT 50 CHECK (rate_per_sec > 0),
    burst             INTEGER NOT NULL DEFAULT 200 CHECK (burst > 0),
    enabled           BOOLEAN NOT NULL DEFAULT true,
    site_id           TEXT,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_by        TEXT,
    updated_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK ((version = 'v2c') = (community IS NOT NULL)),
    CHECK ((version = 'v3') = (user_name IS NOT NULL AND auth IS NOT NULL
                               AND auth_password IS NOT NULL AND privacy IS NOT NULL))
);

-- A name is unique among the platform's destinations and among each site's.
CREATE UNIQUE INDEX IF NOT EXISTS snmp_destinations_name
    ON snmp_destinations (COALESCE(site_id, ''), lower(name));
