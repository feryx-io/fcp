-- SNMP alarms (docs/SNMP.md §2.1, §2.6): one row per raise, cleared when its
-- clear comes. The rows with no `cleared_at` are the active alarm table; a
-- raise on one events server and its clear on another pair through it. A
-- flapping alarm is held raised (`clear_pending_since`) until it has been
-- clear long enough, then cleared once.
CREATE TABLE IF NOT EXISTS snmp_alarms (
    id                   BIGSERIAL PRIMARY KEY,
    alarm_id             TEXT NOT NULL,
    trap                 TEXT NOT NULL,
    severity             TEXT NOT NULL,
    text                 TEXT NOT NULL DEFAULT '',
    node_id              TEXT NOT NULL DEFAULT '',
    service_kind         TEXT NOT NULL DEFAULT '',
    host                 TEXT NOT NULL DEFAULT '',
    region               TEXT NOT NULL DEFAULT '',
    site_id              TEXT NOT NULL DEFAULT '',
    tenant_id            TEXT,
    raised_at            TIMESTAMPTZ NOT NULL DEFAULT now(),
    changed_at           TIMESTAMPTZ NOT NULL DEFAULT now(),
    cleared_at           TIMESTAMPTZ,
    flapping             BOOLEAN NOT NULL DEFAULT false,
    clear_pending_since  TIMESTAMPTZ
);

-- An alarm is raised once at a time.
CREATE UNIQUE INDEX IF NOT EXISTS snmp_alarms_active
    ON snmp_alarms (alarm_id) WHERE cleared_at IS NULL;
-- Flapping is counted over an alarm's recent raises.
CREATE INDEX IF NOT EXISTS snmp_alarms_by_alarm ON snmp_alarms (alarm_id, raised_at);
CREATE INDEX IF NOT EXISTS snmp_alarms_cleared ON snmp_alarms (cleared_at)
    WHERE cleared_at IS NOT NULL;

-- What was sent to each destination, newest kept (docs/SNMP.md §2.6): written
-- in batches by the events servers, pruned to the last 1,000 a destination.
CREATE TABLE IF NOT EXISTS snmp_deliveries (
    id              BIGSERIAL PRIMARY KEY,
    destination_id  TEXT NOT NULL,
    at              TIMESTAMPTZ NOT NULL,
    trap            TEXT NOT NULL,
    event_type      TEXT,
    alarm_id        TEXT,
    outcome         TEXT NOT NULL CHECK (outcome IN ('sent', 'acknowledged', 'failed', 'dropped')),
    attempts        INTEGER NOT NULL DEFAULT 0,
    error           TEXT,
    sender          TEXT NOT NULL DEFAULT ''
);

CREATE INDEX IF NOT EXISTS snmp_deliveries_by_destination
    ON snmp_deliveries (destination_id, id DESC);
