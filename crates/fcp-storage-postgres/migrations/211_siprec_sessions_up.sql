-- A site's SIPREC sessions shipped up its link (docs/SIPREC.md §8, S5),
-- as its recordings are (docs/HYBRID_CONTROL_PLANE.md §3.3): a shipping
-- sequence taken as the row is written and again when it changes (a
-- session is written as it starts and again as it ends), and the site a
-- shipped row came from.
ALTER TABLE siprec_sessions ADD COLUMN IF NOT EXISTS ship_seq BIGINT;
ALTER TABLE siprec_sessions ALTER COLUMN ship_seq SET DEFAULT nextval('fcp_ship_seq');
ALTER TABLE siprec_sessions ADD COLUMN IF NOT EXISTS site_id TEXT;
CREATE INDEX IF NOT EXISTS siprec_sessions_ship_seq
    ON siprec_sessions (ship_seq) WHERE ship_seq IS NOT NULL;
DROP TRIGGER IF EXISTS siprec_sessions_ship_seq ON siprec_sessions;
CREATE TRIGGER siprec_sessions_ship_seq BEFORE UPDATE ON siprec_sessions
    FOR EACH ROW EXECUTE FUNCTION fcp_bump_ship_seq();
