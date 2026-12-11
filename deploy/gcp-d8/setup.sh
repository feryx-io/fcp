#!/bin/bash
# Run on the D8 server as root by up.sh:
#   setup.sh [--secrets gcp|aws] <domain> <email, or empty> <public address>
# Idempotent: the secrets are made once into /opt/d8/secrets.env and kept,
# the configurations are edited again from the copy up.sh just unpacked.
# With --secrets, the secrets are in a secret manager instead: up.sh made
# them there and left only their references, /opt/d8/secrets.refs, which
# go into .env (docs/KEY_MANAGEMENT_GUIDE.md).
set -euo pipefail
SECRETS=
if [ "${1:-}" = --secrets ]; then SECRETS=$2; shift 2; fi
DOMAIN=$1 EMAIL=$2 IP=$3
D8=/opt/d8
COMPOSE=$D8/docker-compose
# Text to speech is part of the stack from v0.25.425; an image before it
# still has it under the `tts` profile.
export COMPOSE_PROFILES=tts
cd "$COMPOSE"

# The public address on the loopback: GCE maps it at the edge, so without
# this a service's own public address (each one's Contact and SDP) is
# unreachable from the host itself, and every in-dialog request between
# two services on it (a BYE to voicemail, a transfer) is lost.
ip addr show dev lo | grep -q " $IP/32" || ip addr add "$IP/32" dev lo
cat > /etc/systemd/system/fcp-d8-loopback.service <<UNIT
[Unit]
Description=The D8 server's public address on the loopback
Before=docker.service
[Service]
Type=oneshot
ExecStart=/bin/sh -c 'ip addr show dev lo | grep -q " $IP/32" || ip addr add $IP/32 dev lo'
RemainAfterExit=yes
[Install]
WantedBy=multi-user.target
UNIT
systemctl enable fcp-d8-loopback.service >/dev/null 2>&1

if [ -n "$SECRETS" ]; then
    # Secrets: references to the manager, which the stack reads at startup
    # with the VM's own account. Postgres keeps the password it was made
    # with, so a stack that ran on secrets.env moves only with its values
    # (secrets-to-manager.sh --values, docs/KEY_MANAGEMENT_GUIDE.md).
    case "$SECRETS" in gcp|aws) ;; *) echo "--secrets takes gcp or aws" >&2; exit 2 ;; esac
    [ -f $D8/secrets.refs ] || { echo "no $D8/secrets.refs: up.sh --secrets makes it" >&2; exit 1; }
    if [ -f $D8/secrets.env ] && ! grep -q '^# moved' $D8/secrets.env; then
        echo "$D8/secrets.env holds this stack's secrets: move them with secrets-to-manager.sh --values first" >&2
        exit 1
    fi
    while IFS='=' read -r key value; do
        if grep -q "^$key=" .env; then sed -i "s|^$key=.*|$key=$value|" .env; else echo "$key=$value" >> .env; fi
    done < $D8/secrets.refs
    if grep -qE '^(POSTGRES_PASSWORD|[A-Z0-9_]+_(TOKEN|TOKENS|SECRET))=.*change-me' .env; then
        echo "a secret in .env has no reference: run up.sh --secrets again" >&2; exit 1
    fi
else
    # Secrets: every `change-me` in the stack's .env made random, once each —
    # a key a later release adds is made on the upgrade that brings it.
    (umask 077; touch $D8/secrets.env)
    grep -E '^[A-Z_]+=.*change-me' .env | while IFS='=' read -r key _; do
        grep -q "^$key=" $D8/secrets.env || echo "$key=$(openssl rand -hex 24)" >> $D8/secrets.env
    done
    while IFS='=' read -r key value; do
        sed -i "s|^$key=.*|$key=$value|" .env
    done < $D8/secrets.env
fi
# Settings that are not secrets and must outlive an upgrade, which unpacks a
# fresh .env: the key manager and the recovery key's public half
# (docs/KEY_MANAGEMENT_GUIDE.md). /opt/d8/settings.env, NAME=value lines,
# written by hand and applied as they are.
if [ -f $D8/settings.env ]; then
    while IFS='=' read -r key value; do
        case "$key" in ''|'#'*) continue ;; esac
        if grep -q "^$key=" .env; then sed -i "s|^$key=.*|$key=$value|" .env; else echo "$key=$value" >> .env; fi
    done < $D8/settings.env
fi
# Prometheus scrapes the WebRTC gateway over HTTPS, whose certificate here
# is Let's Encrypt's for the name (install-certs.sh), not the compose CA's.
for kv in FCP_SCRAPE_WEBRTC_GW_CA=/etc/ssl/certs/ca-certificates.crt FCP_SCRAPE_WEBRTC_GW_NAME=$DOMAIN; do
    key=${kv%%=*}
    if grep -q "^$key=" .env; then sed -i "s|^$key=.*|$kv|" .env; else echo "$kv" >> .env; fi
done
sed -i "s|^HOST_IP=.*|HOST_IP=$IP|; s|^FCP_IMAGE_TAG=.*|FCP_IMAGE_TAG=${FCP_IMAGE_TAG:-nightly}|" .env
chmod 600 .env

# The files under configs/ stay as compose ships them: each node's file is
# its bootstrap and pins, and everything else is in the settings store,
# imported from configs/settings/ once, at each node's first start
# (docs/CONFIGURATION_IN_DATABASE.md C5-C9). Edits below go where they
# stay true: a pin in a node's file (a value naming ${NAME}, resolved by
# the node at every start) or a seed (imported once; a later change is
# made at System > Configuration, not here).
#
# What phones and apps are told in REGISTER's 200 OK: the name the
# certificate is for. A pin through D8_DOMAIN, as compose's ${HOST_IP} is:
# a literal written here would be imported once and then be drift.
sed -i "s|^provisioning_url = .*|provisioning_url = \"https://\${D8_DOMAIN}:8444\"|" configs/fcp-call-manager.toml
# The admin's seed (C8b): the join page, what phones register to (the
# default tenant claims the name, below) and the one public URL. Taken at
# the admin's first start on the store only.
sed -i "s|^gateway_url = .*|gateway_url = \"https://$DOMAIN:8095\"|" configs/settings/fcp-admin.toml
sed -i "s|^sip_server = .*|sip_server = \"$DOMAIN\"|; s|^public_url = \"https://\${HOST_IP}:8444\"|public_url = \"https://$DOMAIN:8444\"|" configs/settings/fcp-admin.toml

# Push: the publisher's keys in /opt/d8/push (push.toml naming the files
# under /var/lib/fcp/push), added to the call manager's seed when present.
# The call manager moves the apps into push_apps (System > Push Apps),
# reading each key file then (C9e); a seed's apps that were never moved
# are moved at its next start, so adding push.toml later works too.
mkdir -p $D8/push && chmod 700 $D8/push
if [ -f $D8/push/push.toml ]; then
    printf '\n' >> configs/settings/fcp-call-manager.toml
    cat $D8/push/push.toml >> configs/settings/fcp-call-manager.toml
fi
cat > docker-compose.override.yml <<YML
services:
  fcp-call-manager:
    environment:
      D8_DOMAIN: $DOMAIN
    volumes:
      - $D8/push:/var/lib/fcp/push:ro
YML

# The certificate phones, apps and browsers trust.
if [ ! -d /etc/letsencrypt/live/$DOMAIN ]; then
    if [ -n "$EMAIL" ]; then contact=(-m "$EMAIL"); else contact=(--register-unsafely-without-email); fi
    # RSA: older phones (a Poly VVX) take an RSA chain to ISRG Root X1
    # more surely than an ECDSA one.
    certbot certonly --standalone -n --agree-tos --key-type rsa "${contact[@]}" -d "$DOMAIN"
fi
mkdir -p /etc/letsencrypt/renewal-hooks/deploy
ln -sf $D8/gcp-d8/install-certs.sh /etc/letsencrypt/renewal-hooks/deploy/fcp-d8.sh

# The images: public on ghcr.io/feryx-io, so no login.
docker compose pull -q

docker compose up -d certs
docker compose wait certs >/dev/null || true
RENEWED_LINEAGE=/etc/letsencrypt/live/$DOMAIN bash $D8/gcp-d8/install-certs.sh
docker compose up -d --no-build
# The files edited above are bind-mounted: `up` recreates a container for a
# new image, not for a changed file. The proxy, restarted for the
# certificate before `up` made the services again, still has their old
# addresses.
docker compose restart fcp-admin fcp-call-manager fcp-proxy
bash scripts/wait-healthy.sh || { docker compose ps; exit 1; }

# Phones register by the name: the default tenant claims it. The token as
# the `secrets` service read it (a reference's value, or .env's own).
token=$(docker compose exec -T secrets cat /run/fcp-scrape/admin)
curl -fsS -o /dev/null -X PUT -H "Authorization: Bearer $token" -H 'Content-Type: application/json' \
    "http://127.0.0.1:8080/api/v1/tenants/tenant-00000000-0000-0000-0000-000000000000" \
    -d "{\"sip_domains\":[\"$DOMAIN\"]}" || echo "the default tenant did not take $DOMAIN (an image before v0.25.415?)"
docker compose ps --format '{{.Name}} {{.Status}}'
