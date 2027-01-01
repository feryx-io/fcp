-- Phone models (docs/PHONE_MODELS.md, phase M1): a catalog of the phones a
-- device can be, the platform's (no tenant) offered to every tenant and each
-- tenant's own. A tenant overrides a platform model by a row of its own that
-- names it in `overrides`, carrying its template or hiding it; deleting the
-- override restores the platform's.

CREATE TABLE IF NOT EXISTS phone_models (
    id TEXT PRIMARY KEY,
    tenant_id TEXT,
    vendor TEXT NOT NULL,
    name TEXT NOT NULL,
    aliases TEXT[] NOT NULL DEFAULT '{}',
    line_keys SMALLINT NOT NULL DEFAULT 1 CHECK (line_keys BETWEEN 1 AND 255),
    blf BOOLEAN NOT NULL DEFAULT FALSE,
    video BOOLEAN NOT NULL DEFAULT FALSE,
    sidecar BOOLEAN NOT NULL DEFAULT FALSE,
    template_id TEXT,
    overrides TEXT REFERENCES phone_models (id) ON DELETE CASCADE,
    hidden BOOLEAN NOT NULL DEFAULT FALSE,
    discontinued BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- An override is a tenant's, and only an override is hidden.
    CONSTRAINT phone_models_override_is_a_tenants
        CHECK (overrides IS NULL OR tenant_id IS NOT NULL),
    CONSTRAINT phone_models_only_overrides_hide
        CHECK (NOT hidden OR overrides IS NOT NULL)
);

-- A model's name is unique within its vendor, for the platform and for each
-- tenant, folded as model_matches folds (case, spaces, `-` and `_`). The API
-- also keeps a tenant's names apart from the platform's, and aliases apart
-- from every name.
CREATE UNIQUE INDEX IF NOT EXISTS phone_models_name
    ON phone_models (COALESCE(tenant_id, ''), vendor,
                     lower(regexp_replace(name, '[[:space:]_-]', '', 'g')))
    WHERE overrides IS NULL;

-- One override per tenant and platform model.
CREATE UNIQUE INDEX IF NOT EXISTS phone_models_override
    ON phone_models (tenant_id, overrides) WHERE overrides IS NOT NULL;

CREATE INDEX IF NOT EXISTS phone_models_tenant ON phone_models (tenant_id);

-- The platform's catalog: the models the six starter templates are written
-- for and that FCP reads from a User-Agent (§9 Q2). Ids are fixed, from the
-- vendor and name, so every deployment's seed has the same ones. Line keys,
-- BLF, video and sidecar are a new device's defaults, edited per device.
INSERT INTO phone_models (id, tenant_id, vendor, name, aliases, line_keys, blf, video, sidecar)
SELECT 'pm-' || md5(s.vendor || ':' || s.name)::uuid, NULL, s.vendor, s.name, s.aliases,
       s.line_keys, s.blf, s.video, s.sidecar
FROM (VALUES
    ('yealink', 'T31P', ARRAY['Yealink T31P', 'SIP-T31P'], 2, TRUE, FALSE, FALSE),
    ('yealink', 'T33G', ARRAY['Yealink T33G', 'SIP-T33G'], 4, TRUE, FALSE, FALSE),
    ('yealink', 'T43U', ARRAY['Yealink T43U', 'SIP-T43U'], 12, TRUE, FALSE, TRUE),
    ('yealink', 'T46U', ARRAY['Yealink T46U', 'SIP-T46U'], 16, TRUE, FALSE, TRUE),
    ('yealink', 'T48U', ARRAY['Yealink T48U', 'SIP-T48U'], 16, TRUE, FALSE, TRUE),
    ('yealink', 'T53W', ARRAY['Yealink T53W', 'SIP-T53W'], 12, TRUE, FALSE, TRUE),
    ('yealink', 'T54W', ARRAY['Yealink T54W', 'SIP-T54W'], 16, TRUE, FALSE, TRUE),
    ('yealink', 'T57W', ARRAY['Yealink T57W', 'SIP-T57W'], 16, TRUE, FALSE, TRUE),
    ('yealink', 'T58W', ARRAY['Yealink T58W', 'SIP-T58W'], 16, TRUE, TRUE, TRUE),
    ('polycom', 'VVX 150', ARRAY['Polycom VVX 150', 'Poly VVX 150'], 2, TRUE, FALSE, FALSE),
    ('polycom', 'VVX 250', ARRAY['Polycom VVX 250', 'Poly VVX 250'], 4, TRUE, FALSE, FALSE),
    ('polycom', 'VVX 350', ARRAY['Polycom VVX 350', 'Poly VVX 350'], 6, TRUE, FALSE, TRUE),
    ('polycom', 'VVX 450', ARRAY['Polycom VVX 450', 'Poly VVX 450'], 12, TRUE, FALSE, TRUE),
    ('polycom', 'VVX 501', ARRAY['Polycom VVX 501', 'Poly VVX 501'], 12, TRUE, TRUE, TRUE),
    ('polycom', 'VVX 601', ARRAY['Polycom VVX 601', 'Poly VVX 601'], 16, TRUE, TRUE, TRUE),
    ('grandstream', 'GRP2612', ARRAY['Grandstream GRP2612'], 2, TRUE, FALSE, FALSE),
    ('grandstream', 'GRP2614', ARRAY['Grandstream GRP2614'], 4, TRUE, FALSE, FALSE),
    ('grandstream', 'GRP2616', ARRAY['Grandstream GRP2616'], 6, TRUE, FALSE, FALSE),
    ('grandstream', 'GXP2160', ARRAY['Grandstream GXP2160'], 6, TRUE, FALSE, TRUE),
    ('grandstream', 'GXP2170', ARRAY['Grandstream GXP2170'], 6, TRUE, FALSE, TRUE),
    ('grandstream', 'GXV3350', ARRAY['Grandstream GXV3350'], 16, TRUE, TRUE, FALSE),
    ('cisco', 'SPA303', ARRAY['Cisco SPA303'], 3, TRUE, FALSE, FALSE),
    ('cisco', 'SPA504G', ARRAY['Cisco SPA504G'], 4, TRUE, FALSE, TRUE),
    ('cisco', 'SPA508G', ARRAY['Cisco SPA508G'], 8, TRUE, FALSE, TRUE),
    ('cisco', 'SPA509G', ARRAY['Cisco SPA509G'], 12, TRUE, FALSE, TRUE),
    ('cisco', 'SPA525G2', ARRAY['Cisco SPA525G2'], 5, TRUE, FALSE, TRUE),
    ('fanvil', 'X3U', ARRAY['Fanvil X3U'], 6, TRUE, FALSE, FALSE),
    ('fanvil', 'X4U', ARRAY['Fanvil X4U'], 12, TRUE, FALSE, TRUE),
    ('fanvil', 'X5U', ARRAY['Fanvil X5U'], 16, TRUE, FALSE, TRUE),
    ('fanvil', 'X6U', ARRAY['Fanvil X6U'], 20, TRUE, FALSE, TRUE),
    ('snom', 'D385', ARRAY['Snom D385'], 12, TRUE, FALSE, TRUE),
    ('snom', 'D717', ARRAY['Snom D717'], 6, TRUE, FALSE, TRUE),
    ('snom', 'D735', ARRAY['Snom D735'], 12, TRUE, FALSE, TRUE),
    ('snom', 'D785', ARRAY['Snom D785'], 12, TRUE, FALSE, TRUE),
    ('snom', 'D865', ARRAY['Snom D865'], 12, TRUE, FALSE, TRUE)
) AS s (vendor, name, aliases, line_keys, blf, video, sidecar)
ON CONFLICT (id) DO NOTHING;

-- A device names its catalog entry; `model` stays as the text it was given.
-- No foreign key: a site's devices arrive before its catalog does (phase M4).
ALTER TABLE devices ADD COLUMN IF NOT EXISTS phone_model_id TEXT;
CREATE INDEX IF NOT EXISTS devices_phone_model ON devices (phone_model_id)
    WHERE phone_model_id IS NOT NULL;

-- Every device whose model names a platform model by name or alias: of its
-- vendor, or, without a vendor, of the one vendor whose model answers to it.
-- Nothing a phone is served changes (§7): a catalog model picks its template
-- by the same patterns, against its name and aliases.
WITH folded AS (
    SELECT m.id, m.vendor, lower(regexp_replace(n, '[[:space:]_-]', '', 'g')) AS f
    FROM phone_models m, unnest(array_prepend(m.name, m.aliases)) AS n
    WHERE m.tenant_id IS NULL
),
hits AS (
    SELECT d.id AS device_id, f.id AS model_id, f.vendor
    FROM devices d
    JOIN folded f ON f.f = lower(regexp_replace(d.model, '[[:space:]_-]', '', 'g'))
    WHERE d.phone_model_id IS NULL AND d.model IS NOT NULL
      AND (d.vendor IS NULL OR d.vendor = f.vendor)
),
single AS (
    SELECT device_id, min(model_id) AS model_id
    FROM hits
    GROUP BY device_id
    HAVING count(DISTINCT vendor) = 1
)
UPDATE devices d SET phone_model_id = s.model_id
FROM single s
WHERE d.id = s.device_id;
