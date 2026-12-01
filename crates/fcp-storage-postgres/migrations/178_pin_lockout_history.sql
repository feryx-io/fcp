-- Voicemail and hoteling PINs, V2 (docs/VOICEMAIL_PIN_AND_EMAIL.md §2.3,
-- §2.7, §2.8): a PIN lockout kept in the sign-in lockout history beside the
-- web's, a hoteling PIN counted and locked as a mailbox's is, and a site's
-- lockouts shipped up its link.

-- The history takes the two PIN kinds. A lock with no end (a policy's
-- `lockout_secs` of 0) has no `locked_until`; `subject_ref` is the mailbox's
-- or the user's id, so lifting a lock finds its rows when the extension has
-- changed since.
ALTER TABLE sign_in_lockouts DROP CONSTRAINT IF EXISTS sign_in_lockouts_kind_check;
ALTER TABLE sign_in_lockouts ADD CONSTRAINT sign_in_lockouts_kind_check
    CHECK (kind IN ('account', 'unknown_account', 'source', 'voicemail_pin', 'hoteling_pin'));
ALTER TABLE sign_in_lockouts ALTER COLUMN locked_until DROP NOT NULL;
ALTER TABLE sign_in_lockouts ADD COLUMN IF NOT EXISTS subject_ref TEXT;
CREATE INDEX IF NOT EXISTS sign_in_lockouts_subject_ref
    ON sign_in_lockouts (kind, subject_ref) WHERE subject_ref IS NOT NULL;

-- Shipped up a site's link in `ship_seq` order, again when lifted; kept at
-- the cloud under the site's id and the site's own row id, once.
ALTER TABLE sign_in_lockouts ADD COLUMN IF NOT EXISTS ship_seq BIGINT;
ALTER TABLE sign_in_lockouts ALTER COLUMN ship_seq SET DEFAULT nextval('fcp_ship_seq');
ALTER TABLE sign_in_lockouts ADD COLUMN IF NOT EXISTS site_id TEXT;
ALTER TABLE sign_in_lockouts ADD COLUMN IF NOT EXISTS site_lockout_id BIGINT;
CREATE INDEX IF NOT EXISTS sign_in_lockouts_ship_seq
    ON sign_in_lockouts (ship_seq) WHERE ship_seq IS NOT NULL AND site_id IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS sign_in_lockouts_site_row
    ON sign_in_lockouts (site_id, site_lockout_id) WHERE site_id IS NOT NULL;
DROP TRIGGER IF EXISTS sign_in_lockouts_ship_seq ON sign_in_lockouts;
CREATE TRIGGER sign_in_lockouts_ship_seq BEFORE UPDATE ON sign_in_lockouts
    FOR EACH ROW EXECUTE FUNCTION fcp_bump_ship_seq();

-- The numbers wrong PINs came from, most recent last (at most ten): the
-- history's "addresses" for a PIN lockout.
ALTER TABLE voicemail_pin_locks ADD COLUMN IF NOT EXISTS callers TEXT[] NOT NULL DEFAULT '{}';

-- A user's hoteling PIN (`*88`), counted as a mailbox's is.
CREATE TABLE IF NOT EXISTS user_pin_locks (
    user_id         TEXT PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    tenant_id       TEXT NOT NULL,
    failed_attempts INTEGER NOT NULL DEFAULT 0,
    locked          BOOLEAN NOT NULL DEFAULT false,
    locked_at       TIMESTAMPTZ,
    locked_until    TIMESTAMPTZ,
    last_failed_at  TIMESTAMPTZ,
    last_caller     TEXT,
    callers         TEXT[] NOT NULL DEFAULT '{}'
);

CREATE INDEX IF NOT EXISTS user_pin_locks_tenant ON user_pin_locks (tenant_id);
