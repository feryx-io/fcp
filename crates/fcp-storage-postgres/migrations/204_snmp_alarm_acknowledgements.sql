-- An alarm acknowledged on System › SNMP (docs/SNMP.md §3, N6): a note for
-- the page, never a trap. A raise at another severity takes it away, so a
-- worse alarm is looked at again.
ALTER TABLE snmp_alarms ADD COLUMN IF NOT EXISTS acknowledged_at TIMESTAMPTZ;
ALTER TABLE snmp_alarms ADD COLUMN IF NOT EXISTS acknowledged_by TEXT;
ALTER TABLE snmp_alarms ADD COLUMN IF NOT EXISTS acknowledged_note TEXT NOT NULL DEFAULT '';

-- The recent traps across every destination.
CREATE INDEX IF NOT EXISTS snmp_deliveries_recent ON snmp_deliveries (id DESC);
