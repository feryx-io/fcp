-- The platform's speech providers (docs/CONFIGURATION_IN_DATABASE.md C9e):
-- what the TTS server's [[tts.providers]] and [stt.providers] held, moved
-- here at its first start, as rows of speech_accounts without a tenant. The
-- file's entry is `settings` (its `type` in `kind`), its secrets (api_key,
-- secret_access_key, auth_token) sealed together in `secret`. `purpose`
-- says whether it speaks ('tts') or hears ('stt'); a name is unique within
-- its purpose. A row without a tenant is in no site's journal.
ALTER TABLE speech_accounts ALTER COLUMN tenant_id DROP NOT NULL;
ALTER TABLE speech_accounts ADD COLUMN IF NOT EXISTS purpose TEXT
    CHECK (purpose IS NULL OR purpose IN ('tts', 'stt'));
ALTER TABLE speech_accounts DROP CONSTRAINT IF EXISTS speech_accounts_platform_purpose;
ALTER TABLE speech_accounts ADD CONSTRAINT speech_accounts_platform_purpose
    CHECK ((tenant_id IS NULL) = (purpose IS NOT NULL));
CREATE UNIQUE INDEX IF NOT EXISTS speech_accounts_platform_name
    ON speech_accounts (purpose, name) WHERE tenant_id IS NULL;
