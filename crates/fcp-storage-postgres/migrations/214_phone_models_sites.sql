-- Phone models and templates at sites (docs/PHONE_MODELS.md §6, phase M4).
-- A tenant's models, overrides and templates journal under the tenant as
-- every synced table does. The platform's (no tenant) journal under every
-- tenant that has a site, so each site's feed carries the platform's
-- catalog and templates. A site enrolled later takes them in its snapshot.

CREATE OR REPLACE FUNCTION fcp_sync_journal_platform() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    row_json JSONB;
    tenant   TEXT;
    rid      TEXT;
    op       TEXT;
BEGIN
    IF TG_OP = 'DELETE' THEN
        row_json := to_jsonb(OLD);
        op := 'delete';
    ELSE
        row_json := to_jsonb(NEW);
        op := 'put';
    END IF;
    rid := row_json ->> 'id';
    tenant := row_json ->> 'tenant_id';
    IF rid IS NULL THEN
        RETURN NULL;
    END IF;
    IF tenant IS NULL THEN
        INSERT INTO sync_journal (tenant_id, table_name, row_id, op)
        SELECT DISTINCT s.tenant_id, TG_TABLE_NAME, rid, op FROM sites s;
    ELSE
        INSERT INTO sync_journal (tenant_id, table_name, row_id, op)
        VALUES (tenant, TG_TABLE_NAME, rid, op);
    END IF;
    RETURN NULL;
END
$$;

DROP TRIGGER IF EXISTS sync_journal ON config_templates;
CREATE TRIGGER sync_journal AFTER INSERT OR UPDATE OR DELETE ON config_templates
    FOR EACH ROW EXECUTE FUNCTION fcp_sync_journal_platform();

DROP TRIGGER IF EXISTS sync_journal ON phone_models;
CREATE TRIGGER sync_journal AFTER INSERT OR UPDATE OR DELETE ON phone_models
    FOR EACH ROW EXECUTE FUNCTION fcp_sync_journal_platform();
