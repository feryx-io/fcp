#!/usr/bin/env bash
# Every configuration file the compose file writes into a container (its
# top-level `configs:` with `content:`) is the one the running container
# has. Compose does not recreate a container when only a config's content
# changes; the `io.feryx.fcp.config` label makes it, and this checks that
# it did (an upgrade that left a stale file would fail here).
#
#   scripts/check-configs.sh            # in the compose project
#   COMPOSE_DIR=/path scripts/check-configs.sh
set -euo pipefail
cd "${COMPOSE_DIR:-$(dirname "$0")/..}"

docker compose config --format json | python3 -I -c '
import json, sys
d = json.load(sys.stdin)
contents = {k: v.get("content") for k, v in (d.get("configs") or {}).items()}
for name, svc in (d.get("services") or {}).items():
    for c in svc.get("configs") or []:
        if contents.get(c["source"]) is not None:
            print(name, c["source"], c["target"])
' | {
  bad=0
  while read -r service source target; do
    if [ -z "$(docker compose ps -q "$service" 2>/dev/null)" ]; then
      echo "$service: not running, $target not checked"
      continue
    fi
    # `docker compose config` writes a literal `$` as `$$`, as in the
    # compose file; the container's file has the `$`.
    want=$(docker compose config --format json | python3 -I -c '
import json, sys
content = json.load(sys.stdin)["configs"][sys.argv[1]]["content"]
sys.stdout.write(content.replace("$$", "$"))' "$source" | sha256sum)
    have=$(docker compose exec -T "$service" cat "$target" | sha256sum)
    if [ "$want" = "$have" ]; then
      echo "$service: $target is current"
    else
      echo "$service: $target is not the compose file's $source (recreate it: docker compose up -d --force-recreate $service)"
      bad=1
    fi
  done
  exit $bad
}
