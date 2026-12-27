# The IETF's base MIB modules

`SNMPv2-SMI`, `SNMPv2-TC`, `SNMPv2-CONF` (RFC 2578–2580) and
`SNMP-FRAMEWORK-MIB` (RFC 3411), the modules `docs/snmp/FCP-MIB.txt` imports.
Debian and Ubuntu leave them out of libsmi and net-snmp, and
`crates/fcp-testkit/tests/snmp_mib.rs` needs them for `smilint` and `snmptrapd`
(`docs/SNMP.md` N1).

They are copied unchanged from net-snmp's source at its `v5.9.4` tag
(`https://github.com/net-snmp/net-snmp/tree/v5.9.4/mibs`), kept here so CI
no longer downloads them on every run (a 503 from GitHub's raw file server
failed a run on 2026-12-27). Each carries its own copyright notice; MIB
modules are code components of the RFCs that define them, which the IETF
Trust's legal provisions let anyone copy.

```
0b61ecae73be7eb8e7983f16ab8387f19574b671b9d53967e4058fb73ef7bcbb  SNMP-FRAMEWORK-MIB.txt
b3e90ba682e10c76f6de90e65a0013143f0ec531b0ed546b2b8aa5ad5c0001eb  SNMPv2-CONF.txt
ece2355fc8b6140af702f86d77bd3f7398d80375fc6278c3e30ff3a31b53e0b7  SNMPv2-SMI.txt
c1379575e6a0ad25b2d7da68294153c1fd79750827376f2aa6323d072d73f0b8  SNMPv2-TC.txt
```

`FCP_MIB_DIR` still names another directory of them, if set.
