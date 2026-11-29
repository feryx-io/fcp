-- The database's size and its largest tables, sampled hourly by the admin
-- (docs/STORAGE_MONITORING.md T2) and kept 90 days, for the growth graph.
CREATE TABLE IF NOT EXISTS storage_samples (
    at          TIMESTAMPTZ PRIMARY KEY,
    size_bytes  BIGINT NOT NULL,
    tables      JSONB NOT NULL DEFAULT '[]'
);
