-- The configuration store made safe (docs/CONFIGURATION_IN_DATABASE.md, C0).
--
-- 1. One version sequence for every section, so "has anything changed
--    since N" is one comparison: a section's own count fell behind
--    another's, and an edit to it was never noticed.
CREATE SEQUENCE IF NOT EXISTS config_settings_version_seq;
SELECT setval(
    'config_settings_version_seq',
    GREATEST(
        COALESCE((SELECT MAX(version) FROM config_settings), 0),
        COALESCE((SELECT MAX(version) FROM config_audit_log), 0),
        1
    )
);

-- 2. Secrets out of the store and its history. Values were stored with
--    the environment's secrets in them; each node now keeps its secrets
--    from its file and environment, and stores none. A key named as a
--    secret (the rule `fcp_core::config::is_secret_key` applies) holding
--    text, a list or nothing is removed, and the password in any URL is
--    replaced by ***.
CREATE OR REPLACE FUNCTION fcp_config_is_secret_key(k TEXT) RETURNS BOOLEAN
LANGUAGE sql IMMUTABLE AS $$
    SELECT lower(k) ~ '(token|secret|password|passwd|credential|private_key|master_key|api_key|jwt|signing_key)'
       AND lower(k) !~ '(_file|_path|_secs|_enabled|_required)$'
       AND lower(k) !~ '^(require_|allow_|disable_)'
$$;

CREATE OR REPLACE FUNCTION fcp_config_strip_secrets(v JSONB) RETURNS JSONB
LANGUAGE plpgsql IMMUTABLE AS $$
BEGIN
    IF v IS NULL THEN
        RETURN NULL;
    END IF;
    CASE jsonb_typeof(v)
    WHEN 'object' THEN
        RETURN COALESCE(
            (SELECT jsonb_object_agg(key, fcp_config_strip_secrets(value))
               FROM jsonb_each(v)
              WHERE NOT (fcp_config_is_secret_key(key)
                         AND jsonb_typeof(value) IN ('string', 'array', 'null'))),
            '{}'::jsonb);
    WHEN 'array' THEN
        RETURN COALESCE(
            (SELECT jsonb_agg(fcp_config_strip_secrets(e) ORDER BY n)
               FROM jsonb_array_elements(v) WITH ORDINALITY AS t(e, n)),
            '[]'::jsonb);
    WHEN 'string' THEN
        RETURN to_jsonb(regexp_replace(
            v #>> '{}',
            '^([A-Za-z0-9+.-]+://[^:/@]*):[^@/]+@',
            '\1:***@'));
    ELSE
        RETURN v;
    END CASE;
END
$$;

UPDATE config_settings
   SET value = fcp_config_strip_secrets(value),
       seed = fcp_config_strip_secrets(seed)
 WHERE value IS DISTINCT FROM fcp_config_strip_secrets(value)
    OR seed IS DISTINCT FROM fcp_config_strip_secrets(seed);

UPDATE config_audit_log
   SET old_value = fcp_config_strip_secrets(old_value),
       new_value = fcp_config_strip_secrets(new_value)
 WHERE old_value IS DISTINCT FROM fcp_config_strip_secrets(old_value)
    OR new_value IS DISTINCT FROM fcp_config_strip_secrets(new_value);
