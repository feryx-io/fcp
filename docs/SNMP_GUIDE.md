# Monitoring FCP over SNMP

This is the operator's guide. It covers pointing a network management
system at FCP: receiving its traps, loading its MIB, polling its agents,
and what each alarm means. The design and its reasons are in
[`SNMP.md`](SNMP.md).

## 1. What FCP sends and answers

- **Traps.** Every node sends its own traps: started, stopping, a failed
  health check, a lost dependency. The admin's watchdog sends one for a
  node whose beacon stopped. The events server sends one for everything
  else that happens on the platform. That covers the typed traps (a trunk
  down, a backup failed) and a generic `fcpEventNotification` for any
  other event.
- **Alarms.** An alarm is a raise and a later clear that share an
  `fcpAlarmId`, such as `fcpTrunkDown/trunk-7`. Every alarm trap carries
  `fcpSeverity` (X.733: critical, major, minor, warning; cleared for a
  clear), `fcpAlarmId` and `fcpProbableCause`. Every trap carries:
  - `fcpTrapSeq` and `fcpTrapTime`;
  - the sender's `fcpNodeId`, `fcpServiceKind`, `fcpHost` and
    `fcpRegion`;
  - `fcpSiteId` (empty in the cloud);
  - `fcpTenantId` (empty for the platform's own);
  - a sentence in `fcpText`.
- **Agents.** Every binary can answer GET, GETNEXT and GETBULK on UDP. It
  serves `system`, its own row of `fcpNodeTable` and `fcpNodeLoadTable`,
  and its trap counters. The admin's agent answers for the whole cluster:
  every node, sites' included, and the active alarm table. Agents are off
  until `snmp_agent.enabled` is set (§5).

Traps are SNMPv3 (USM, SHA-2 and AES) or SNMPv2c. Each destination is sent
traps or informs. Informs are acknowledged by the manager and sent again
until they are.

## 2. The MIB

Download `FCP-MIB.txt` from System › SNMP (the header's MIB button). It is
also kept in the repository at
[`docs/snmp/FCP-MIB.txt`](snmp/FCP-MIB.txt). It imports `SNMPv2-SMI`,
`SNMPv2-TC`, `SNMPv2-CONF` and `SNMP-FRAMEWORK-MIB`, so the manager needs
those too; net-snmp and most managers ship all four. Severities are FCP's
own `FcpAlarmSeverity` (X.733's, numbered as ITU-ALARM-TC numbers them),
so `ITU-ALARM-TC-MIB` itself is not needed.

**The enterprise number.** FCP's OIDs sit under `1.3.6.1.4.1.68132`,
Feryx's IANA private enterprise number. Releases before v0.25.838 used
`1.3.6.1.4.1.32473`, RFC 5612's number for documentation: a manager that
loaded that MIB loads the new one, and its v3 users are made again for the
new engine IDs (§4). Rules keyed by trap name, not by OID, survive the move.

The tree:

| OID (under `enterprises.<PEN>.1`) | What |
| --- | --- |
| `.0.1.0.n` | `fcpSystemTraps`: nodes, services, cluster, sites, backups, storage, keys, settings, SNMP itself |
| `.0.2.0.n` | `fcpTelephonyTraps`: trunks, PSTN providers, emergency calls, SIP security, billing, media |
| `.0.3.0.n` | `fcpServiceTraps`: conferences, queues, voicemail, flows, recording, speech, email, push |
| `.1.1` | `fcpTrapObjects`: the varbinds |
| `.1.2` | `fcpNodeTable` |
| `.1.3` | `fcpAlarmTable` (the admin's agent) |
| `.1.4` | `fcpCounters` |
| `.1.5` | `fcpNodeLoadTable` |
| `.3.<kind>` | each binary's `sysObjectID` |

## 3. Making a destination

In System › SNMP › Destinations, add one per manager:

- **Host and port** of the manager's trap receiver (162 by default).
- **Version.** Use v3 where the manager can: SHA-256 and AES-128 is the
  pair every manager below accepts. v2c sends the community in the clear.
- **Traps or informs.** Informs cost an answer per trap. Use them where a
  lost trap matters and the manager answers them (`snmptrapd` does).
- **Filter.** Left empty, the default sends:
  - every alarm;
  - every typed notification;
  - the generic notification for events outside the busy families
    (`call`, `media`, `registration`, `presence`, `line`, `sip`, `ivr`,
    `flow`).

  Narrow it by least severity or service kind. Add to it with *Also send*,
  and take from it with *Never send*. Both take event types
  (`call.ended`), families (`call.*`) or trap names (`fcpNodeStarted`), and
  *Never send* wins.
- **Sites.** A cloud destination hears the cloud alone unless *Also what
  happens at the tenants' sites* is on. Then each site's events and
  services, as they come up its link, are sent marked with `fcpSiteId`.

Each destination has **Test**, which sends `fcpTestTrap` from the admin,
and a history of what it was sent. System › SNMP › Recent traps shows
the last thousand across every destination.

### A site's own NOC

A customer's site sends to its own managers, which are made in the cloud on
the site's page (Sites › the site › SNMP destinations). The link carries
them down with their secrets, and the site's services send to them as they
would to the cloud's. The site's admin shows them but refuses changes, as
it does for everything synced. A test trap and the history are on the
site's own admin. While the link is down, the site goes on sending to the
destinations it has.

## 4. SNMPv3: users per engine ID

A v3 trap is sent with the sender as the authoritative engine. A manager
must know the user for **each sending engine ID**, which is one per node
and one per events server. System › SNMP › Engines lists every one in hex.
An engine ID is RFC 3411's text format: the enterprise number with its top
bit set, `04`, then the node id. It stays the same across restarts, and
`snmpEngineBoots` rises at each start.

An inform is different: the manager is the authoritative engine. FCP
discovers the manager's engine ID itself, so one user serves every sender.

## 5. Polling

Turn the agents on in System › Configuration with these settings:

- **`snmp_agent.enabled`** (per node): set it where you want an agent.
- **`snmp_agent.bind`** (per node): the agent's address. The default is
  `0.0.0.0:1161`, so the admin's agent needs no privileged port. Move it
  to `:161` where the binary may bind it.
- **`snmp_agent.community`** for v2c, or **`snmp_agent.user`** for v3,
  with `auth_protocol`, `auth_password`, `priv_protocol` and
  `priv_password`.
- **`snmp_agent.contact`** and **`snmp_agent.location`**: `sysContact`
  and `sysLocation`.

Every key is live. Poll the admin's agent for the cluster:

```sh
snmpbulkwalk -v3 -l authPriv -u noc -a SHA-256 -A '<auth>' -x AES -X '<priv>' \
  -m +FCP-MIB admin.example.net:1161 FCP-MIB::fcpNodeTable
snmpbulkwalk ... FCP-MIB::fcpAlarmTable
```

A node's own agent gives its row, its load, and how many traps it sent and
failed to send.

## 6. Managers

### net-snmp `snmptrapd`

Put the MIB where net-snmp finds it (`~/.snmp/mibs` or
`/usr/share/snmp/mibs`). Then write
`snmptrapd.conf`:

```
# v3 traps: one createUser per sending engine (System › SNMP › Engines).
createUser -e 0x80007ED90461646d696e2d31 noc SHA-256 <auth-password> AES <priv-password>
createUser -e 0x80007ED904736263   noc SHA-256 <auth-password> AES <priv-password>
# v3 informs: one user, no engine.
createUser noc SHA-256 <auth-password> AES <priv-password>
authUser log,execute noc

# v2c
authCommunity log,execute <community>
```

Start it with `snmptrapd -f -Lo -m +FCP-MIB udp:162`. In net-snmp's names
the authentication protocols are `SHA`, `SHA-224`, `SHA-256`, `SHA-384`
and `SHA-512`, and the privacy protocols are `AES`, `AES-192` and
`AES-256`. FCP makes AES-192 and AES-256 keys by the Blumenthal extension,
which is what net-snmp's `AES-192` and `AES-256` use. A manager that uses
the Reeder extension for those cannot decrypt them. Use AES-128 with such
a manager.

### Zabbix

Zabbix takes traps through `snmptrapd`:

1. Set up `snmptrapd` as above.
2. Hand it Zabbix's trap receiver, `zabbix_trap_receiver.pl` or SNMPTT, as
   Zabbix's documentation describes. Enable `StartSNMPTrapper` in the
   server's configuration.
3. Give each FCP host an SNMP interface, and an item of type *SNMP trap*
   per trap you want to see. For example, `snmptrap["fcpTrunkDown"]`, or
   `snmptrap.fallback` for everything else.
4. Make a trigger on the raise, and recover it on the matching clear.
   Zabbix's event correlation, or a trigger's recovery expression, can pair
   them by `fcpAlarmId`.

For polling, use an SNMP agent interface on the admin's host at its agent
port. Use discovery rules over `fcpNodeTable` and `fcpAlarmTable`.

### LibreNMS

LibreNMS also takes traps through `snmptrapd`, with its `snmptrap.php`
handler:

1. Copy `FCP-MIB.txt` into its `mibs` directory, and add that directory
   to the trap handler's MIB path.
2. Add each FCP node's address as a device. LibreNMS files a trap under the
   device it came from, so an unknown sender's traps are dropped.
3. Traps it has no handler for appear in the device's event log under the
   trap's name. Alert rules can match on them.

### Anything else

Any manager that receives SNMPv2c or v3 notifications and loads SMIv2 MIBs
works. Pair alarms by `fcpAlarmId`. Treat `fcpSeverity` = cleared as the
clear. Key rules by trap name, so the enterprise number's move does not
break them.

## 7. The alarms, and what to do

Severity is the default. Some alarms judge their own severity, as shown.

| Alarm (clear) | Severity | Means | Do |
| --- | --- | --- | --- |
| `fcpServiceDown` (`fcpServiceUp`) | critical | A node's beacon stopped: the node is down, or cannot reach Redis. Sent by the admin's watchdog. | Look at the node named in `fcpPeerNodeId`: process, host, its Redis connection. |
| `fcpKekUnreachable` (`fcpKekRecovered`) | critical | The key that unwraps the platform's secrets cannot be reached. Nothing sealed can be opened. | Check the KMS key, its IAM and the network to it (`KEY_MANAGEMENT_GUIDE.md`). |
| `fcpCheckFailed` (`fcpCheckRecovered`) | major for a required check, else warning | One of a node's health checks failed. | The check is in `fcpText`; the node's page in System › Services shows its checks. |
| `fcpDependencyLost` (`fcpDependencyRestored`) | major | A node cannot reach Redis, the database or the events server. The node sends it itself, so it arrives even when the events server is the one down. | Restore the dependency. Many nodes sending it at once point at the dependency. |
| `fcpClusterPartitioned` (`fcpClusterWhole`) | major | A node no longer sees its whole cluster. | Check the cluster's Redis and the links between regions (`MULTI_REGION_DEPLOYMENT.md`). |
| `fcpSiteLinkDown` (`fcpSiteLinkUp`) | major | A site's link to the cloud is down, so the site runs alone. | Check the site's network to the cloud's link listener. The site catches up when the link returns. |
| `fcpBackupFailed`, `fcpBackupOverdue` (`fcpBackupSucceeded`) | major | A backup run failed, or none to a destination succeeded within 26 hours. | System › Backups shows the run's error. Check the destination's reachability and credentials. |
| `fcpStorageLow` (`fcpStorageRecovered`) | warning, major or critical by how full | A file system a node writes to is nearly full. | Free space, or move recordings and spools (System › Storage). |
| `fcpDestinationUnreachable` (`fcpDestinationReachable`) | major | An SNMP destination has not answered an inform through all its retries. | Check the manager and its v3 user. Traps to other destinations continue. |
| `fcpProcessResourceHigh` (`fcpProcessResourceNormal`) | major | A process has used more CPU, memory, descriptors, threads or queue than its threshold for too long. | The resource is in `fcpText`. Look for a leak or load, and drain the node if needed. |
| `fcpLoadHigh` (`fcpLoadNormal`) | major | A backlog is over its threshold for too long: jobs, the CDR stream or spool, the event stream's lag, a replica's lag. | Find the stuck consumer: `fcp-jobs`, the events server, or the replica. |
| `fcpRedisMemoryHigh` (`fcpRedisMemoryNormal`) | major | The cluster's Redis is over its share of `maxmemory`. | Raise `maxmemory`, or look for a stream that is not trimmed. |
| `fcpCertificateExpiring` (`fcpCertificateRenewed`) | warning within 30 days, major within 7, critical once ended | A certificate a node presents or signs with nears its end. | Renew it. Nodes reload certificate files without a restart. |
| `fcpVersionSkew` (`fcpVersionSkewResolved`) | warning | The cluster's nodes run more than one release. | Finish the rolling upgrade (`BACKUP_AND_RESTORE.md` §5). |
| `fcpRestartPending` (`fcpRestartCompleted`) | warning | A node waits for a restart to take a settings change. | Drain and restart it from System › Configuration. |
| `fcpTrunkDown` (`fcpTrunkUp`) | major down, minor degraded | A trunk's health checks fail. | Check the carrier and the route to it. Calls fail over where other trunks exist. |
| `fcpTrunkRegistrationFailed` (`fcpTrunkRegistered`) | major | A trunk could not register with its carrier. | Check the trunk's credentials and the carrier's status. |
| `fcpTrunkFailuresHigh` (`fcpTrunkFailuresNormal`) | major | Too many of a trunk's recent calls failed. | Look at the trunk's calls in the CDRs for the carrier's answers. |
| `fcpRegistrationsDropped` (`fcpRegistrationsRecovered`) | major | The platform's registrations fell sharply within a minute. | A site's network, a firewall or a node. Look for which addresses went. |
| `fcpBalanceLow` (`fcpBalanceRecovered`) | warning | A tenant's prepaid balance fell below its threshold. | Top up, or tell the tenant. Calls stop when it is depleted (`fcpBalanceDepleted`). |
| `fcpMediaQualityPoor` (`fcpMediaQualityRecovered`) | warning | A media session's quality fell below its threshold. | Check the network path, which the call's quality record shows. |
| `fcpQueueServiceLevelLow` (`fcpQueueServiceLevelRecovered`) | warning | A queue's service level fell below its target. | Add agents, or look at the queue's overflow. |
| `fcpSpeechCapNear`, `fcpSpeechCapReached` (`fcpSpeechCapCleared`) | warning, major | Speech usage reached 80 % of a monthly cap, or the cap itself. | Raise the cap or wait for the month. At the cap, the default provider speaks and a named one is refused. |

The thresholds behind the judged alarms are the admin's `alarms.*`
settings, shown on System › SNMP › Thresholds and changed in System ›
Configuration.

Notifications carry no clear. The ones worth a rule are:

- `fcpEmergencyCall`: an emergency call was placed.
- `fcpEmergencyNotificationFailed`: a notification of one did not reach
  its contact.
- `fcpSipSourceBlocked` and `fcpSipSourceDenied`: an address was blocked
  for failed sign-ins.
- `fcpPstnAccountFailing` and `fcpPstnEmergencyRegistrationFailed`: a
  provider account or a number's emergency address needs attention.
- `fcpTrapsDropped`: a destination's rate limit dropped traps. Raise it,
  or narrow the filter.

The catalog tab lists every trap and every event, and what each becomes.

## 8. Testing the path

1. Add the destination, and press **Test**. The manager should log
   `fcpTestTrap` from the admin's engine.
2. For the events path, restart a call manager from System › Configuration.
   It drains first, and `fcpNodeDraining` arrives.
3. For the watchdog, kill a node (`docker kill`, not a stop or a restart).
   `fcpServiceDown` arrives within the beacon's timeout, and `fcpServiceUp`
   when it is back. A node stopped or restarted on purpose says so itself
   (`fcpNodeStopping`, then `fcpNodeStarted`), and the watchdog sends
   neither.
4. If nothing arrives, look at the destination's history:
   - *sent* means it left FCP. Look at the manager's user and engine ID.
   - *acknowledged* means the manager answered an inform.
   - *dropped* means its rate limit dropped it.
   - *failed* carries the reason.
