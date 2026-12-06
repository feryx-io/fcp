-- The settings store (docs/CONFIGURATION_IN_DATABASE.md §2.4, C2a): one
-- row per key and layer, and every change kept by key. Nothing reads these
-- tables to run a node yet (delivery is C3); config_settings is untouched.
--
-- A key is the catalog's key within its service (fcp_settings), as the
-- service's file writes it: `b2bua.session_timer.enabled`.
--   platform: target '' and service ''. The value applies to every service
--             whose catalog has the key as a platform setting, so a key
--             several services share (`events.auth_token`) is written once.
--   service:  target and service are the kind (`call-manager`).
--   node:     target is the node's id, service its kind.
--
-- One sequence numbers changes. A change's number is the `version` of
-- every row it writes and the `change_id` of its history, so "has anything
-- changed since N" is MAX(change_id) > N, removals included.
--
-- Not journaled for sites: a site manages its own settings (Q10).

CREATE SEQUENCE IF NOT EXISTS settings_version_seq;

CREATE TABLE IF NOT EXISTS settings (
    -- Text, so the re-encrypt pass can address a row (encryption.rs).
    id          TEXT PRIMARY KEY DEFAULT gen_random_uuid()::text,
    layer       TEXT NOT NULL CHECK (layer IN ('platform', 'service', 'node')),
    target      TEXT NOT NULL DEFAULT '',
    service     TEXT NOT NULL DEFAULT '',
    key         TEXT NOT NULL CHECK (key <> ''),
    -- Exactly one of: a plain value; a secret, its JSON text sealed with
    -- the ring (docs/ENCRYPTION.md); a secret-manager reference.
    value       JSONB,
    sealed      TEXT,
    reference   TEXT,
    version     BIGINT NOT NULL,
    updated_by  TEXT NOT NULL,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT settings_one_value CHECK (
        (value IS NOT NULL)::int + (sealed IS NOT NULL)::int + (reference IS NOT NULL)::int = 1
    ),
    CONSTRAINT settings_layer_names CHECK (
        (layer = 'platform' AND target = '' AND service = '')
        OR (layer = 'service' AND service <> '' AND target = service)
        OR (layer = 'node' AND service <> '' AND target <> '')
    ),
    CONSTRAINT settings_unique_key UNIQUE (layer, target, service, key)
);

CREATE INDEX IF NOT EXISTS settings_version_idx ON settings (version);

CREATE TABLE IF NOT EXISTS settings_history (
    id          BIGSERIAL PRIMARY KEY,
    -- The change: the keys saved together, and the version they carry.
    change_id   BIGINT NOT NULL,
    layer       TEXT NOT NULL,
    target      TEXT NOT NULL,
    service     TEXT NOT NULL,
    key         TEXT NOT NULL,
    -- A secret's values are never written, only whether it was set.
    secret      BOOLEAN NOT NULL DEFAULT false,
    old_set     BOOLEAN NOT NULL,
    new_set     BOOLEAN NOT NULL,
    old_value   JSONB,
    new_value   JSONB,
    -- The change a revert undid.
    reverts     BIGINT,
    actor       TEXT NOT NULL,
    request_id  TEXT,
    at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT settings_history_no_secret CHECK (
        NOT secret OR (old_value IS NULL AND new_value IS NULL)
    )
);

CREATE INDEX IF NOT EXISTS settings_history_change_idx ON settings_history (change_id);
