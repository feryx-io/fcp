-- A user's own changes at a site reach the cloud (#623), as contacts and
-- presence do (docs/RECORD_AND_CONTACTS.md §3, docs/PRESENCE.md §3).
--
-- Calling settings (DND, forwards, find-me, call waiting, …) set at a site
-- by the app, the portal or a feature code ship up with a ship_seq; each
-- side takes the other's copy only when its updated_at is newer, so an
-- echo is let go and the later change wins.
ALTER TABLE user_calling_settings ADD COLUMN IF NOT EXISTS ship_seq BIGINT;
ALTER TABLE user_calling_settings ALTER COLUMN ship_seq SET DEFAULT nextval('fcp_ship_seq');
CREATE INDEX IF NOT EXISTS idx_user_calling_settings_ship_seq
    ON user_calling_settings (ship_seq) WHERE ship_seq IS NOT NULL;
DROP TRIGGER IF EXISTS user_calling_settings_ship_seq ON user_calling_settings;
CREATE TRIGGER user_calling_settings_ship_seq BEFORE UPDATE ON user_calling_settings
    FOR EACH ROW EXECUTE FUNCTION fcp_bump_ship_seq();

-- A user's profile (the fields /me/profile sets) is part of their users
-- row, which carries much the cloud alone decides; only the profile ships
-- up. profile_updated_at says when it last changed: a write that changes
-- a profile field without naming a new time is stamped now, and every
-- profile change is numbered for shipping. Each side keeps the newer
-- profile when it takes the other's row. NULL (rows from before) is the
-- oldest. The picture is not part of it: its file stays where it was
-- uploaded.
ALTER TABLE users ADD COLUMN IF NOT EXISTS profile_updated_at TIMESTAMPTZ;
ALTER TABLE users ADD COLUMN IF NOT EXISTS profile_ship_seq BIGINT;
CREATE INDEX IF NOT EXISTS idx_users_profile_ship_seq
    ON users (profile_ship_seq) WHERE profile_ship_seq IS NOT NULL;

CREATE OR REPLACE FUNCTION fcp_user_profile_changed() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF (NEW.display_name, NEW.first_name, NEW.last_name, NEW.email,
        NEW.phone_number, NEW.timezone)
       IS DISTINCT FROM
       (OLD.display_name, OLD.first_name, OLD.last_name, OLD.email,
        OLD.phone_number, OLD.timezone) THEN
        IF NEW.profile_updated_at IS NOT DISTINCT FROM OLD.profile_updated_at THEN
            NEW.profile_updated_at := clock_timestamp();
        END IF;
        NEW.profile_ship_seq := nextval('fcp_ship_seq');
    END IF;
    RETURN NEW;
END
$$;
DROP TRIGGER IF EXISTS users_profile_changed ON users;
CREATE TRIGGER users_profile_changed BEFORE UPDATE ON users
    FOR EACH ROW EXECUTE FUNCTION fcp_user_profile_changed();
