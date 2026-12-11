-- The old operational configuration, dropped (docs/CONFIGURATION_IN_DATABASE.md,
-- after C10). Since v0.25.782 only the admin's import at its first start
-- read config_settings, and nothing read config_audit_log; its history
-- goes with it (agreed 2026-12-11; the settings' History has every change
-- since C2a).
--
-- A database whose service rows were never imported into the settings
-- store would lose them: refused, naming the release to run first. The
-- admin's record of the realm the SIP hashes were made with (`admin`,
-- `sip`) is not one: migration 197 moved it to `sip_hash_realm`, and up to
-- v0.25.781 the admin wrote it on a database that had nothing to import
-- (found by the nightly's upgrade from v0.25.781, which skips v0.25.782).
DO $$
BEGIN
    IF to_regclass('config_settings') IS NOT NULL
       AND EXISTS (
           SELECT 1 FROM config_settings
           WHERE tenant_id = '_system'
             AND NOT (service = 'admin' AND section = 'sip')
       )
       AND NOT EXISTS (SELECT 1 FROM settings_imports WHERE once = 'config_settings')
    THEN
        RAISE EXCEPTION 'config_settings holds rows the settings store never imported: start the admin of v0.25.782 on this database first (docs/BACKUP_AND_RESTORE.md §5.4.1)';
    END IF;
END $$;

-- fcp: contraction: config_settings, read by nothing since v0.25.782 but the admin's once-only import (checked above)
DROP TABLE IF EXISTS config_settings;
-- fcp: contraction: config_audit_log, read by nothing since v0.25.782
DROP TABLE IF EXISTS config_audit_log;
-- What migration 184 made for them alone.
DROP SEQUENCE IF EXISTS config_settings_version_seq;
DROP FUNCTION IF EXISTS fcp_config_strip_secrets(JSONB);
DROP FUNCTION IF EXISTS fcp_config_is_secret_key(TEXT);
