-- A site's own SNMP destinations (docs/SNMP.md §2.8, N7): made at the
-- cloud on the site's page and carried down its link, which keeps those of
-- its own site and none of its tenant's other sites'. `tenant_id` is the
-- site's tenant, so the journal names the slice they belong to; the
-- platform's destinations name none and are nobody's to sync.
ALTER TABLE snmp_destinations
    ADD COLUMN IF NOT EXISTS tenant_id TEXT REFERENCES tenants(id) ON DELETE CASCADE;
ALTER TABLE snmp_destinations
    DROP CONSTRAINT IF EXISTS snmp_destinations_site_has_tenant;
ALTER TABLE snmp_destinations
    ADD CONSTRAINT snmp_destinations_site_has_tenant
    CHECK ((site_id IS NULL) = (tenant_id IS NULL));
CREATE INDEX IF NOT EXISTS snmp_destinations_tenant
    ON snmp_destinations (tenant_id) WHERE tenant_id IS NOT NULL;

DROP TRIGGER IF EXISTS sync_journal ON snmp_destinations;
CREATE TRIGGER sync_journal AFTER INSERT OR UPDATE OR DELETE ON snmp_destinations
    FOR EACH ROW EXECUTE FUNCTION fcp_sync_journal('id', 'tenant_id');
