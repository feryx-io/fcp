-- Dial plans at a site (docs/LOCATION_DIAL_PLANS.md L4): the tenant's and
-- each location's plan are the cloud's, journaled for the sites' links,
-- which write them into the site's own database, so a site's call manager
-- resolves a number as the cloud's does and knows which site serves each
-- location.
DROP TRIGGER IF EXISTS sync_journal ON tenant_dial_plans;
CREATE TRIGGER sync_journal AFTER INSERT OR UPDATE OR DELETE ON tenant_dial_plans
    FOR EACH ROW EXECUTE FUNCTION fcp_sync_journal('tenant_id', 'tenant_id');
DROP TRIGGER IF EXISTS sync_journal ON location_dial_plans;
CREATE TRIGGER sync_journal AFTER INSERT OR UPDATE OR DELETE ON location_dial_plans
    FOR EACH ROW EXECUTE FUNCTION fcp_sync_journal('location_id', 'tenant_id');
