-- Sign-in security escalation (docs/SIGN_IN_SECURITY.md §2.1): how many
-- blocks of the same source the node knew of within the repeat window
-- before this one. The settings' new keys live in sign_in_security.sip's
-- JSON and read with their defaults from a row written before them.

ALTER TABLE sip_auth_blocks ADD COLUMN IF NOT EXISTS repeat INTEGER NOT NULL DEFAULT 0;

-- Why the node blocked it (§2.2): wrong credentials, or challenges it never
-- answered.
ALTER TABLE sip_auth_blocks ADD COLUMN IF NOT EXISTS reason TEXT NOT NULL DEFAULT 'wrong_credentials'
    CHECK (reason IN ('wrong_credentials', 'unanswered'));
