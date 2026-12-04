-- Numbers from cloud PSTN providers (docs/CLOUD_PSTN_PROVIDERS.md §3.4, P3):
-- the account a number is held on and what the provider says of it (its id
-- there, ordering/active/failed/releasing, the price when bought, what it
-- can do). No foreign key: numbers are synced to sites, which keep no
-- provider accounts; an account is not removed while numbers name it.
ALTER TABLE phone_numbers ADD COLUMN IF NOT EXISTS pstn_account_id TEXT;
ALTER TABLE phone_numbers ADD COLUMN IF NOT EXISTS provider JSONB;
CREATE INDEX IF NOT EXISTS idx_phone_numbers_pstn_account
    ON phone_numbers (pstn_account_id) WHERE pstn_account_id IS NOT NULL;
-- The order sweep's question: which numbers are still on order.
CREATE INDEX IF NOT EXISTS idx_phone_numbers_provider_ordering
    ON phone_numbers ((provider->>'state')) WHERE provider->>'state' = 'ordering';
