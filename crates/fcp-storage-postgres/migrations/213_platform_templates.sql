-- Platform templates (docs/PHONE_MODELS.md §3.4, phase M2): a template
-- without a tenant is the platform's and offered to every tenant. A tenant's
-- copy names the platform template it overrides; deleting the copy restores
-- the platform's, and deleting the platform's leaves the copy the tenant's
-- own. The built-in starters are seeded as platform templates when the
-- store starts (`builtin` names the starter, `builtin_body` the body it was
-- last seeded with, so a later release's fix reaches a starter nobody has
-- edited). A tenant's existing copies of the starters stay theirs.
--
-- The sync journal already skips a row without a tenant: platform templates
-- reach sites in phase M4.

ALTER TABLE config_templates ALTER COLUMN tenant_id DROP NOT NULL;

ALTER TABLE config_templates
    ADD COLUMN IF NOT EXISTS overrides TEXT
        REFERENCES config_templates (id) ON DELETE SET NULL,
    ADD COLUMN IF NOT EXISTS builtin TEXT,
    ADD COLUMN IF NOT EXISTS builtin_body TEXT;

ALTER TABLE config_templates ADD CONSTRAINT config_templates_override_is_a_tenants
    CHECK (overrides IS NULL OR tenant_id IS NOT NULL);
ALTER TABLE config_templates ADD CONSTRAINT config_templates_builtin_is_the_platforms
    CHECK (builtin IS NULL OR tenant_id IS NULL);

-- A tenant's names stay unique by (tenant_id, name); NULLs are distinct
-- there, so the platform's get their own.
CREATE UNIQUE INDEX IF NOT EXISTS config_templates_platform_name
    ON config_templates (name) WHERE tenant_id IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS config_templates_builtin
    ON config_templates (builtin) WHERE builtin IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS config_templates_one_override
    ON config_templates (tenant_id, overrides) WHERE overrides IS NOT NULL;
