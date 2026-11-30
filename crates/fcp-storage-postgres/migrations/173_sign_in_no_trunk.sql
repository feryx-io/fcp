-- A source blocked for sending INVITEs from an address no trunk names
-- (docs/SIGN_IN_SECURITY.md §2.3): a third reason, never denied
-- automatically.

ALTER TABLE sip_auth_blocks DROP CONSTRAINT IF EXISTS sip_auth_blocks_reason_check;
ALTER TABLE sip_auth_blocks ADD CONSTRAINT sip_auth_blocks_reason_check
    CHECK (reason IN ('wrong_credentials', 'unanswered', 'no_trunk'));
