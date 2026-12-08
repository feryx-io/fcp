-- Access rules (docs/CONFIGURATION_IN_DATABASE.md C9d2): the address lists
-- an SBC's [core.security] signaling_acl and a call manager's
-- [security] acl held, moved here at each node's first start. A rule
-- naming a service is an access rule for that service's SIP port: an
-- address it denies is refused, one it allows is admitted (never exempted
-- from blocking). A rule naming none is a sign-in rule, as before.
ALTER TABLE sip_source_rules
    ADD COLUMN IF NOT EXISTS service TEXT
        CHECK (service IS NULL OR service IN ('sbc', 'call-manager'));

CREATE INDEX IF NOT EXISTS sip_source_rules_service ON sip_source_rules (service);
