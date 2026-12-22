# The D8 server

The compose stack from the nightly images on one GCE VM with a static
address and a Let's Encrypt certificate, so that real phones, a real
carrier and real push can reach it (`docs/DEEP_TESTING.md` D8). It is up
for the D8 sessions and removed after them.

```bash
bash up.sh d8.example.com          # the A record must already name the address
bash down.sh                       # VM, firewall rules and address, everything on it
```

`up.sh` reserves the address `fcp-d8` (and stops if the name does not
resolve to it yet), opens the firewall, makes the VM, copies
`deploy/docker-compose` and this directory to `/opt/d8`, and runs
`setup.sh` there. The images are public on `ghcr.io/feryx-io`, so no
registry token is needed. `setup.sh`:
- makes every `change-me` secret in `.env` random, once, into
  `/opt/d8/secrets.env`, sets `HOST_IP` to the address and runs the
  `nightly` images (`FCP_IMAGE_TAG=<sha> bash up.sh …` for another);
- puts `/opt/d8/settings.env` (`NAME=value` lines written by hand) into
  `.env` as it is: settings that are not secrets and must outlive an
  upgrade, such as the key manager and the recovery key
  (`docs/KEY_MANAGEMENT_GUIDE.md`);
- leaves compose's files as they ship — each node's file its bootstrap
  and pins, its other settings in `configs/settings/` imported into the
  settings store at its first start (below) — and edits only what stays
  true: the provisioning URL in REGISTER's 200 OK, a pin naming
  `${D8_DOMAIN}` in the call manager's file, and in the admin's seed the
  join page's URL, `sip_server` and the public URL, all the name;
- adds `/opt/d8/push/push.toml` to the call manager's seed when it exists,
  with `/opt/d8/push` mounted at `/var/lib/fcp/push`;
- gets the certificate with certbot and installs it (`install-certs.sh`,
  also certbot's renewal hook) for the proxy, the call manager's SIPS and
  WSS, the WebRTC gateway and the SBC's TLS, in place of the compose CA's;
- pulls the images and starts the stack (text to speech is Piper,
  part of it now);
- puts the address on the loopback (the services reach one another at it)
  and has the default tenant claim the name.

What is open to the world: HTTPS 8443–8445 (gateway, admin, events)
and 8095 (WebRTC), SIP on 5060/5061/5081 (call manager) and 5078/5079
(SBC), the RTP ranges, and 80 for Let's Encrypt. Postgres, Redis and the
operator ports are not; SSH is through IAP.

## After an upgrade

```bash
bash deploy/gcp-d8/smoke.sh d8.feryx.io
```

This checks the server from outside, as its phones and operators reach
it (`docs/DEEP_TESTING_2.md` D8a, `crates/fcp-testkit/tests/d8.rs`):
- two phones register over TLS and call each other, the flow, voicemail
  and a room, with audio both ways;
- the admin's API answers a round of reads, including the calls' records;
- an SNMP test trap reaches a listener on the VM.

It works in a tenant of its own, `d8-smoke` (`smoke.<domain>`), made by
the first run and kept for the next. It leaves nothing else behind. The
admin's token is read over IAP SSH and never printed. The script needs
outbound 5061/TCP, 8444/TCP and UDP for RTP.

## Push

To wake Anvil, put the publisher's keys on the VM and run `up.sh` again:

```bash
sudo install -m 600 AuthKey_XXXXXXXXXX.p8 service-account.json /opt/d8/push/
sudo tee /opt/d8/push/push.toml <<'EOF'
[push]
[[push.apns]]
team_id = "TEAMID"
key_id = "XXXXXXXXXX"
key_file = "/var/lib/fcp/push/AuthKey_XXXXXXXXXX.p8"
topics = ["com.example.anvil.voip"]
sandbox = true            # a development build

[[push.fcm]]
project_id = "my-project"
service_account_file = "/var/lib/fcp/push/service-account.json"
EOF
```

The call manager moves the apps into the database at its next start,
reading the key files then (System › Push Apps; a seed's apps not yet
moved are moved whenever it starts). After that, change apps on that page:
editing `push.toml` again changes nothing.

## Configuration

Since v0.25.756–780 (`docs/CONFIGURATION_IN_DATABASE.md`) every service
takes its settings from the admin's settings store, edited at **System ›
Configuration** (`https://<domain>:8444/admin/configuration`). The files
on the VM are bootstrap: node id, database, Redis, logging and
`[settings]` (where the admin is). `.env`'s `FCP_*` values and
`/opt/d8/settings.env` are pins: they win over the store, and the page
shows them as pinned. `configs/settings/*.toml`, the seeds, are read once,
at each node's first start; `up.sh` copying them again changes nothing
after that. Change a setting on the page, not in a file: a store key
still set in a node's file is drift, reported and not applied.

### Moving a D8 that ran an earlier release

A D8 from before v0.25.756 ran on its files. Moving it is one upgrade, by
hand, from a checkout of the release:

1. Back it up first: `sudo bash scripts/backup.sh <directory>` in
   `/opt/d8/docker-compose`, or a run at System › Backups
   (`docs/BACKUP_AND_RESTORE.md`). Read `docs/BACKUP_AND_RESTORE.md` §5.4.1
   from the release the D8 runs to this one.
2. `bash up.sh --secrets gcp <domain>` (the secrets are in Secret Manager
   and the master key in Cloud KMS since K7; `/opt/d8/settings.env` is
   kept). It copies the new compose project, which has the reduced files,
   pulls the images and starts them; every service waits for a healthy
   admin.
3. What happens at the first start:
   - the admin migrates the database, imports the rows the services kept
     in the old configuration store (`config_settings`) once, then its own
     file and seed;
   - each node imports its file and its seed once, through the admin:
     values that differ from the defaults go to the platform, the
     service's kind or the node; where a platform or kind value is already
     there and this node's differs, the first stands and a conflict is
     listed;
   - each node moves its records to their tables once: the SBC's trunk to
     the call manager (System › Platform Trunks), the TTS server's
     providers (Speech › Platform providers), push apps (System › Push
     Apps), and on a D8 whose files were edited by hand, queues, groups,
     account codes, header rules, address lists, SIPREC, webhooks, LCR and
     DID routes. A move that does not check is refused whole and the node
     runs on its file, asking again at each poll; the log says why.
4. Check System › Configuration:
   - **By node**: every node listed, its applied version not behind, no
     error, and no **Drift** but the TTS server's `tts.providers` (left in
     compose's file after the move; harmless). **Pinned** lists the `.env`
     values.
   - **Import and export**: settle each open **conflict** (keep, or save a
     value).
   - **Pending restarts** (a `restart` badge): restart the node with
     **Drain and restart**, one node of a kind at a time.
   - **History**: the imports, each a change that can be read back.
5. Make a call and a registration as the D8 checklist does.

If a stored setting stops the admin starting, it says so and names the
way out: `docker compose run --rm fcp-admin fcp-admin --config
/app/fcp-admin.toml --reset-setting <key> [--service <kind>] [--node
<id>]`, or one start on its file and defaults: `docker compose stop
fcp-admin && docker compose run --rm --service-ports -e
FCP_SETTINGS=bootstrap-only fcp-admin`, fix the setting on the page, stop
it and `docker compose up -d fcp-admin`. A node keeps the settings it last applied in its `*-data` volume
and starts on them while the admin is down.

**A restore keeps what was imported.** The seeds' `${HOST_IP}` (the
admin's public URL, `sip_server`, the link's SIP host, the join page) was
resolved when it was imported, and absolute paths set on the page are
stored as written. A backup restored onto a VM with another address or
other paths brings those values with it: check System › Configuration
after a restore and change them there. A new seed does not import again.
