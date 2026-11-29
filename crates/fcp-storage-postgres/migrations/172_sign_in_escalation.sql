-- Sign-in security escalation (docs/SIGN_IN_SECURITY.md §2.1): how many
-- blocks of the same source the node knew of within the repeat window
-- before this one. The settings' new keys live in sign_in_security.sip's
-- JSON and read with their defaults from a row written before them.

ALTER TABLE sip_auth_blocks ADD COLUMN IF NOT EXISTS repeat INTEGER NOT NULL DEFAULT 0;
