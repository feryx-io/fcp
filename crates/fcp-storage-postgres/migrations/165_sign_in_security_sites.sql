-- Sign-in security at sites (docs/SIGN_IN_SECURITY.md S4). Down: the
-- platform's settings and rules ride the cloud's answer to each heartbeat
-- (they are no tenant's, so not in a site's journal slice). Up: a site's
-- own recorded blocks ship with its records, ordered by `ship_seq`, and the
-- cloud keeps them under the site's id.
ALTER TABLE sip_auth_blocks ADD COLUMN IF NOT EXISTS ship_seq BIGINT;
ALTER TABLE sip_auth_blocks ALTER COLUMN ship_seq SET DEFAULT nextval('fcp_ship_seq');
CREATE INDEX IF NOT EXISTS idx_sip_auth_blocks_ship_seq
    ON sip_auth_blocks (ship_seq) WHERE ship_seq IS NOT NULL;
