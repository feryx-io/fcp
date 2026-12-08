-- Platform trunks moved out of node files (docs/CONFIGURATION_IN_DATABASE.md
-- C9a): a node's `[[trunks]]` become platform trunks (no tenant) at its
-- first start, each kept for the kind of node it came from. The SBC's trunk
-- to the PBX behind it is not a carrier for the call manager, so a platform
-- trunk names the kinds of node that route by it: `call-manager`, `sbc`,
-- `conference`, `ivr`, `voicemail`. Empty is every one, as the platform
-- trunks a provider connection makes have always been.
ALTER TABLE trunks ADD COLUMN IF NOT EXISTS used_by TEXT[] NOT NULL DEFAULT '{}';
