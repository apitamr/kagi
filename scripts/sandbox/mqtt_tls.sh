#!/bin/sh
# A CA and a certificate for the sandbox broker's TLS listener, for
# localhost and 127.0.0.1, written once to target/sandbox/mqtt-tls.
set -e
dir=target/sandbox/mqtt-tls
[ -f "$dir/server.crt" ] && exit 0
mkdir -p "$dir"
cd "$dir"
openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj "/CN=Kagi sandbox CA" \
  -keyout ca.key -out ca.crt 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj "/CN=localhost" \
  -keyout server.key -out server.csr 2>/dev/null
printf 'subjectAltName=DNS:localhost,IP:127.0.0.1\n' > san.ext
openssl x509 -req -in server.csr -CA ca.crt -CAkey ca.key -CAcreateserial -days 3650 \
  -extfile san.ext -out server.crt 2>/dev/null
# Mosquitto runs as its own user in the container.
chmod 644 server.key
