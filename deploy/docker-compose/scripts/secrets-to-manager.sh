#!/bin/bash
# The stack's startup secrets into a secret manager (docs/KEY_MANAGEMENT.md
# §3.4, docs/KEY_MANAGEMENT_GUIDE.md): each secret in .env — Postgres's
# password and every *_TOKEN, *_TOKENS and *_SECRET — made in Google Secret
# Manager or AWS Secrets Manager, its reader granted exactly those, and the
# lines naming them by reference written for .env.
#
#   secrets-to-manager.sh gcp --project <project> --grant <service account email>
#       [--prefix fcp-] [--env .env] [--values <file>] [--out <file>]
#   secrets-to-manager.sh aws --role <IAM role name> [--region <region>]
#       [--prefix fcp/] [--env .env] [--values <file>] [--out <file>]
#
# Run where the manager's command line (gcloud, aws) may create secrets and
# grant them: the operator's machine, not the host the stack runs on, which
# only reads. A value is:
#   - from --values (KEY=value lines, as an old secrets.env) when it names
#     the key: moving a running stack's secrets keeps them;
#   - else .env's own, unless it says change-me: then a new random one.
# A secret the manager already has is kept, never given a new version: run
# it again and nothing changes. Values pass through pipes only; none is put
# in a file, an argument or the output, which holds references alone:
#   POSTGRES_PASSWORD=gcp-sm://projects/<project>/secrets/fcp-postgres-password
# Apply them to the stack's .env (D8's setup.sh --secrets does), and the
# stack reads each at startup with the host's own account.
set -euo pipefail

usage() { sed -n '2,24p' "$0" >&2; exit 2; }
PROVIDER=${1:-}; shift || true
case "$PROVIDER" in gcp|aws) ;; *) usage ;; esac
PROJECT= GRANT= ROLE= REGION= PREFIX= ENV_FILE=.env VALUES= OUT=/dev/stdout
while [ $# -gt 0 ]; do
    case "$1" in
        --project) PROJECT=$2; shift 2 ;;
        --grant) GRANT=$2; shift 2 ;;
        --role) ROLE=$2; shift 2 ;;
        --region) REGION=$2; shift 2 ;;
        --prefix) PREFIX=$2; shift 2 ;;
        --env) ENV_FILE=$2; shift 2 ;;
        --values) VALUES=$2; shift 2 ;;
        --out) OUT=$2; shift 2 ;;
        *) usage ;;
    esac
done
fail() { echo "secrets-to-manager: $*" >&2; exit 1; }
[ -f "$ENV_FILE" ] || fail "no $ENV_FILE"
if [ "$PROVIDER" = gcp ]; then
    [ -n "$PROJECT" ] && [ -n "$GRANT" ] || fail "gcp needs --project and --grant"
    PREFIX=${PREFIX:-fcp-}
else
    [ -n "$ROLE" ] || fail "aws needs --role"
    PREFIX=${PREFIX:-fcp/}
    REGION=${REGION:-${AWS_REGION:-}}
    [ -n "$REGION" ] || fail "aws needs --region or AWS_REGION"
fi

# The keys: Postgres's password and every token and secret, as .env lists
# them, skipping any already a reference.
keys=$(grep -E '^(POSTGRES_PASSWORD|[A-Z0-9_]+_(TOKEN|TOKENS|SECRET))=' "$ENV_FILE" \
    | grep -vE '=(gcp-sm|aws-sm)://' | cut -d= -f1)
[ -n "$keys" ] || fail "$ENV_FILE has no secret that is not already a reference"

# A key's value, on stdout: --values, else .env's, else a new random one.
value_of() {
    local key=$1 v
    if [ -n "$VALUES" ] && v=$(grep -m1 "^$key=" "$VALUES"); then
        printf '%s' "${v#*=}"; return
    fi
    v=$(grep -m1 "^$key=" "$ENV_FILE"); v=${v#*=}
    case "$v" in
        ''|*change-me*) openssl rand -hex 24 | tr -d '\n' ;;
        *) printf '%s' "$v" ;;
    esac
}
# A key's secret name: FCP_EVENTS_AUTH_TOKEN → fcp-fcp-events-auth-token
# would repeat the prefix, so the key's own FCP_ is dropped first.
name_of() {
    local k=${1#FCP_}
    k=$(printf '%s' "$k" | tr 'A-Z_' 'a-z-')
    printf "%s%s" "$PREFIX" "$k"
}

refs=()
arns=()
for key in $keys; do
    name=$(name_of "$key")
    if [ "$PROVIDER" = gcp ]; then
        g() { gcloud --project "$PROJECT" --quiet "$@"; }
        if g secrets describe "$name" >/dev/null 2>&1; then
            echo "kept $name" >&2
        else
            value_of "$key" | g secrets create "$name" --replication-policy=automatic --data-file=- >/dev/null
            echo "made $name" >&2
        fi
        g secrets add-iam-policy-binding "$name" --member "serviceAccount:$GRANT" \
            --role roles/secretmanager.secretAccessor >/dev/null
        refs+=("$key=gcp-sm://projects/$PROJECT/secrets/$name")
    else
        a() { aws --region "$REGION" "$@"; }
        if arn=$(a secretsmanager describe-secret --secret-id "$name" --query ARN --output text 2>/dev/null); then
            echo "kept $name" >&2
        else
            arn=$(value_of "$key" | a secretsmanager create-secret --name "$name" \
                --secret-string file:///dev/stdin --query ARN --output text)
            echo "made $name" >&2
        fi
        arns+=("$arn")
        refs+=("$key=aws-sm://$name")
    fi
done

if [ "$PROVIDER" = aws ]; then
    # One inline policy on the role, naming exactly these secrets.
    resources=$(printf '"%s",' "${arns[@]}"); resources="[${resources%,}]"
    aws iam put-role-policy --role-name "$ROLE" --policy-name fcp-startup-secrets \
        --policy-document "{\"Version\":\"2012-10-17\",\"Statement\":[{\"Effect\":\"Allow\",\"Action\":\"secretsmanager:GetSecretValue\",\"Resource\":$resources}]}"
    echo "granted $ROLE ${#arns[@]} secrets" >&2
    refs+=("AWS_REGION=$REGION")
else
    echo "granted $GRANT ${#refs[@]} secrets" >&2
fi
printf '%s\n' "${refs[@]}" > "$OUT"
