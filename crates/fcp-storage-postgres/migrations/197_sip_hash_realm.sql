-- The SIP realm the stored digest hashes were made in, out of the old
-- operational configuration (docs/CONFIGURATION_IN_DATABASE.md, after
-- C10): the admin kept it as config_settings' admin/sip/_system row, the
-- last thing it wrote there. One row; none until the admin first records
-- one. config_settings itself is dropped in the next release.
CREATE TABLE IF NOT EXISTS sip_hash_realm (
    id          BOOLEAN PRIMARY KEY DEFAULT true CHECK (id),
    realm       TEXT NOT NULL,
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

INSERT INTO sip_hash_realm (id, realm, recorded_at)
SELECT true, value->>'realm', updated_at
FROM config_settings
WHERE service = 'admin' AND section = 'sip' AND tenant_id = '_system'
  AND coalesce(value->>'realm', '') <> ''
ON CONFLICT (id) DO NOTHING;
