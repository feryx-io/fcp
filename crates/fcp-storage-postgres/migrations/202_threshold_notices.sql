-- Thresholds the admin judges (docs/SNMP.md §2.4): what was last told for
-- each thing judged, so a crossing is said once and its return once, and an
-- admin that takes over the sweep knows what the last one raised. The key
-- names the thing (`process/<site>/<service>/<resource>`,
-- `certificate/<site>/<service>/<name>/<path>`); `level` is what was told
-- (`high`, `warning`, `major`, `expired`). A row is deleted when its thing
-- is normal again.
CREATE TABLE IF NOT EXISTS threshold_notices (
    key         TEXT PRIMARY KEY,
    level       TEXT NOT NULL,
    detail      JSONB NOT NULL DEFAULT '{}'::jsonb,
    noticed_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
