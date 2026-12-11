-- The platform's push apps (docs/CONFIGURATION_IN_DATABASE.md C9e): what
-- [push] apns, fcm and relay held on the call managers and registrars, moved
-- here at each node's first start. An Apple team's key, a Firebase project's
-- service account, or a site's relay to its link; the key, service account
-- or token sealed in `secret` and never returned. Not journaled: a site
-- keeps its own (its apps listed without keys, and its relay), the cloud's
-- keys never leave it. (193 is C9d3's.)
CREATE TABLE IF NOT EXISTS push_apps (
    id          TEXT PRIMARY KEY,
    -- 'apns', 'fcm' or 'relay'.
    provider    TEXT NOT NULL CHECK (provider IN ('apns', 'fcm', 'relay')),
    -- The team, the project, or 'relay'.
    app_id      TEXT NOT NULL,
    -- The entry without its secret, with its provider.
    entry       JSONB NOT NULL,
    secret      TEXT,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS push_apps_provider_app ON push_apps (provider, app_id);
