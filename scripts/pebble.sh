#!/usr/bin/env bash
# Runs the test of wstack-https against Pebble, the small authority of Let's Encrypt for tests.
set -euo pipefail
cd "$(dirname "$0")/.."

version=v2.10.3
from=https://github.com/letsencrypt/pebble/releases/download/$version
folder=$(mktemp -d)
trap 'kill $(jobs -p) 2>/dev/null || true; rm -rf "$folder"' EXIT # airuleset:script-ok they may be gone already

for program in pebble pebble-challtestsrv; do
  curl -fsSL "$from/$program-linux-amd64.tar.gz" -o "$folder/$program.tar.gz"
done
(cd "$folder" && sha256sum -c) <<'SUMS'
7e33cf3e426b67e9e647c44e8cc91683caa8ab331f7a99e5e27fcee291c4c7e2  pebble.tar.gz
00b2c5ef525cd8ad56cda898a7cac6169a10b0fd3f2a7456fe0cec92e7b36cb6  pebble-challtestsrv.tar.gz
SUMS
for program in pebble pebble-challtestsrv; do
  tar -xzf "$folder/$program.tar.gz" -C "$folder"
  find "$folder" -type f -name "$program" -exec install -m 755 {} "$folder/$program.run" \;
done

# Pebble's own HTTPS, with a certificate for this one run.
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj /CN=localhost \
  -addext subjectAltName=DNS:localhost -addext basicConstraints=critical,CA:FALSE \
  -keyout "$folder/own.key" -out "$folder/own.crt" 2>/dev/null
cat >"$folder/config.json" <<JSON
{"pebble": {"listenAddress": "127.0.0.1:14000", "managementListenAddress": "127.0.0.1:15000",
  "certificate": "$folder/own.crt", "privateKey": "$folder/own.key",
  "httpPort": 5002, "tlsPort": 5001, "ocspResponderURL": "", "externalAccountBindingRequired": false}}
JSON

"$folder/pebble-challtestsrv.run" -dnsserver 127.0.0.1:8053 -doh "" -http01 "" -https01 "" \
  -tlsalpn01 "" -management 127.0.0.1:8055 >"$folder/dns.log" 2>&1 &
PEBBLE_VA_NOSLEEP=1 "$folder/pebble.run" -config "$folder/config.json" \
  -dnsserver 127.0.0.1:8053 >"$folder/pebble.log" 2>&1 &
for _ in $(seq 50); do
  if curl -fs --cacert "$folder/own.crt" https://localhost:14000/dir >/dev/null; then break; fi
  sleep 0.2
done

if ! SSL_CERT_FILE="$folder/own.crt" RUSTFLAGS="--cfg pebble" \
  cargo test --locked -p wstack-https --features serve --lib -- a_real_authority --nocapture; then
  tail -40 "$folder/pebble.log" "$folder/dns.log"
  exit 1
fi
grep -c "issued certificate\|Issued certificate" "$folder/pebble.log"
