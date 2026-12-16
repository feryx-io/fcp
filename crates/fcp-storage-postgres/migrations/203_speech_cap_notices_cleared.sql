-- A speech cap's warning is cleared as well as raised (docs/SNMP.md §2.4):
-- `speech.cap_cleared` when the month turns or the cap is raised or
-- removed, so an SNMP manager's alarm ends. A cleared notice raised again
-- is reopened.
ALTER TABLE speech_cap_notices ADD COLUMN IF NOT EXISTS cleared_at TIMESTAMPTZ;

-- The months already over are not news: cleared now, not said.
UPDATE speech_cap_notices
   SET cleared_at = NOW()
 WHERE cleared_at IS NULL
   AND month < date_trunc('month', NOW() AT TIME ZONE 'UTC')::date;
