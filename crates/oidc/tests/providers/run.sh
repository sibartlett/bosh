#!/usr/bin/env bash
# Signs in through real OpenID Connect providers: starts Authelia and
# Authentik in Docker (compose.yml), waits for them, runs the oidc crate's
# provider tests (tests/it/providers.rs) against them, and stops them.
# CI's single sign-on job runs it; locally it needs Docker:
#
#   crates/oidc/tests/providers/run.sh
#
# Keep the providers running after with BOSH_OIDC_KEEP=1.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../../../.." && pwd)"
work="$(mktemp -d)"
export BOSH_OIDC_WORK="$work"
compose=(docker compose -f "$here/compose.yml")

stop() {
  if [ "${BOSH_OIDC_KEEP:-}" != 1 ]; then
    "${compose[@]}" down --volumes --remove-orphans >/dev/null 2>&1 || true
  fi
}
trap stop EXIT

# A certificate authority of the run's own, and Authelia's certificate.
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=Bosh test CA" \
  -keyout "$work/ca.key" -out "$work/ca.pem" \
  -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" 2>/dev/null
mkdir -p "$work/authelia"
openssl req -newkey rsa:2048 -nodes -subj "/CN=auth.bosh.test" \
  -keyout "$work/authelia/tls.key" -out "$work/tls.csr" 2>/dev/null
printf 'subjectAltName=DNS:auth.bosh.test\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n' >"$work/tls.ext"
openssl x509 -req -in "$work/tls.csr" -CA "$work/ca.pem" -CAkey "$work/ca.key" -CAcreateserial -days 2 \
  -extfile "$work/tls.ext" -out "$work/authelia/tls.pem" 2>/dev/null
# Authelia's ID token key, and its one user.
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out "$work/authelia/oidc.key" 2>/dev/null
cp "$here/authelia/configuration.yml" "$work/authelia/"
image="$(sed -n 's/^ *image: \(.*authelia.*\)$/\1/p' "$here/compose.yml")"
digest="$(docker run --rm "$image" authelia crypto hash generate argon2 --password bosh-test-password |
  sed -n 's/^Digest: //p')"
cat >"$work/authelia/users.yml" <<USERS
users:
  ada:
    displayname: 'Ada'
    password: '$digest'
    email: 'ada@example.com'
    groups: ['bosh-admins', 'family']
USERS
chmod -R a+rwX "$work/authelia"

"${compose[@]}" up -d --quiet-pull

# Waits for `url` to answer, until the script has run for `$2` seconds,
# running `$3` each time it doesn't yet.
wait_for() {
  local url="$1" deadline="$2" meanwhile="${3:-true}"
  until curl -fsS --max-time 30 -o /dev/null --cacert "$work/ca.pem" --resolve auth.bosh.test:9091:127.0.0.1 "$url"; do
    if ((SECONDS > deadline)); then
      echo "$url still didn't answer $SECONDS seconds after the script started" >&2
      "${compose[@]}" logs --tail 400 >&2
      return 1
    fi
    $meanwhile
    sleep 5
  done
}

# Authentik applies blueprints in its worker as it starts; one that ran
# before the default flows existed is applied again.
apply_blueprint() {
  local token=bosh-test-bootstrap-token api=http://127.0.0.1:9000/api/v3/managed/blueprints
  local id
  id="$(curl -fsS --max-time 30 -H "Authorization: Bearer $token" "$api/?name=Bosh%27s%20provider%20tests" 2>/dev/null |
    sed -n 's/.*"pk":"\([^"]*\)".*/\1/p' | head -n 1)" || true
  if [ -n "$id" ]; then
    curl -fsS --max-time 30 -o /dev/null -X POST -H "Authorization: Bearer $token" "$api/$id/apply/" 2>/dev/null || true
  fi
}

wait_for https://auth.bosh.test:9091/.well-known/openid-configuration $((SECONDS + 120))
# The provider's configuration answers once the tests' blueprint is applied.
# The first sign-in also needs Authentik's default sign-in flow, another
# blueprint's, which can come later. Both waits share one limit.
deadline=$((SECONDS + 600))
wait_for http://127.0.0.1:9000/application/o/bosh/.well-known/openid-configuration "$deadline" apply_blueprint
wait_for http://127.0.0.1:9000/flows/-/default/authentication/ "$deadline"

export BOSH_OIDC_AUTHELIA_ISSUER=https://auth.bosh.test:9091
export BOSH_OIDC_AUTHELIA_PIN=127.0.0.1:9091
export BOSH_OIDC_AUTHENTIK_ISSUER=http://127.0.0.1:9000/application/o/bosh/
export BOSH_OIDC_CA="$work/ca.pem"
cd "$root"
status=0
"${BOSH_TEST_CARGO:-cargo}" nextest run -p oidc --locked ${NEXTEST_PROFILE:+--profile "$NEXTEST_PROFILE"} providers || status=$?
if [ "$status" != 0 ]; then
  "${compose[@]}" logs --tail 400 authelia authentik-server authentik-worker >&2 || true
fi
exit "$status"
