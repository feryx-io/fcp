-- What each node's OPTIONS to each recording server last found
-- (docs/SIPREC.md §4.2), for the admin's SIPREC page: one row per node and
-- server, written by the node's probe once a minute.
CREATE TABLE IF NOT EXISTS siprec_server_probes (
    node_id TEXT NOT NULL,
    server_uri TEXT NOT NULL,
    up BOOLEAN NOT NULL,
    status INTEGER,
    latency_ms BIGINT,
    error TEXT,
    checked_at TIMESTAMPTZ NOT NULL,
    since TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (node_id, server_uri)
);
