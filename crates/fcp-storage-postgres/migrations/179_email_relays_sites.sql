-- Email at a site (docs/VOICEMAIL_PIN_AND_EMAIL.md §2.7, E3): a tenant's own
-- relay is in its sites' slice, journaled by the tenant's id, its password
-- crossing the link opened and sealed again with the site's own key, as an
-- identity provider's secret is. The platform's relay (no tenant) goes down
-- with the heartbeat's answer instead.
DROP TRIGGER IF EXISTS sync_journal ON email_relays;
CREATE TRIGGER sync_journal AFTER INSERT OR UPDATE OR DELETE ON email_relays
    FOR EACH ROW EXECUTE FUNCTION fcp_sync_journal('tenant_id', 'tenant_id');
