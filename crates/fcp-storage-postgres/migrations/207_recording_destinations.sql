-- Where a tenant's recordings go when what starts one does not say
-- (docs/SIPREC.md §4.3): 'file', 'siprec', or both. Never empty.
ALTER TABLE compliance_policies
    ADD COLUMN IF NOT EXISTS recording_destinations TEXT[] NOT NULL DEFAULT '{file}';
ALTER TABLE compliance_policies
    ADD CONSTRAINT compliance_policies_recording_destinations_valid
    CHECK (cardinality(recording_destinations) > 0
           AND recording_destinations <@ ARRAY['file', 'siprec']::TEXT[]);
