#!/bin/bash
# The D8 server checked from outside after an upgrade
# (docs/DEEP_TESTING_2.md D8a): crates/fcp-testkit/tests/d8.rs run from
# this machine against the server's public name. Run from anywhere in the
# checkout:
#
#   bash deploy/gcp-d8/smoke.sh <domain>      # e.g. d8.feryx.io
#
# The admin's static token is read from the VM over IAP SSH into this
# script's environment and handed to the test there; it is never printed
# or written to a file. Needs gcloud, cargo and outbound 5061/TCP, 8444/TCP
# and UDP for RTP.
set -euo pipefail

DOMAIN=${1:?usage: smoke.sh <domain>}
PROJECT=${PROJECT:-brayz-dev}
ZONE=${ZONE:-us-central1-b}
NAME=${NAME:-fcp-d8}
ROOT=$(cd "$(dirname "$0")/../.." && pwd)

FCP_D8_TOKEN=$(gcloud --project "$PROJECT" compute ssh "$NAME" --zone "$ZONE" \
    --tunnel-through-iap --command \
    'cd /opt/d8/docker-compose && sudo docker compose exec -T secrets cat /run/fcp-scrape/admin' \
    2>/dev/null)
[ "${#FCP_D8_TOKEN}" -ge 32 ] || { echo "smoke.sh: no admin token from $NAME" >&2; exit 1; }
export FCP_D8_TOKEN FCP_D8_DOMAIN=$DOMAIN FCP_D8_VM="$NAME:$ZONE"
export CLOUDSDK_CORE_PROJECT=$PROJECT

cd "$ROOT"
exec cargo test -p fcp-testkit --test d8 -- --nocapture
