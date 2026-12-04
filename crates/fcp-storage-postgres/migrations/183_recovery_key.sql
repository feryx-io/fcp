-- The recovery key (docs/KEY_MANAGEMENT.md §3.3, K3b): each data encryption
-- key also wrapped to an age recipient whose private half the installer
-- keeps off the box, and the recipient it was wrapped to, so a new
-- recipient wraps every key again. Both are empty until a node with
-- FCP_RECOVERY_RECIPIENT loads the ring.
ALTER TABLE data_encryption_keys ADD COLUMN IF NOT EXISTS recovery_wrapped BYTEA;
ALTER TABLE data_encryption_keys ADD COLUMN IF NOT EXISTS recovery_recipient TEXT;
