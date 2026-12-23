#!/bin/sh
# Creates the self-signed "Kagi dev" code-signing certificate in the login
# keychain, once per machine. `make dev` and `make up` sign every build with
# it (scripts/dev_sign.sh), so the keychain sees each rebuild as the same app
# and "Always Allow" on a saved password sticks. Local development only:
# releases need an Apple Developer ID certificate.
set -eu

NAME="Kagi dev"
KEYCHAIN="$HOME/Library/Keychains/login.keychain-db"
# macOS's LibreSSL writes a PKCS#12 file `security import` reads; a Homebrew
# OpenSSL 3 earlier in PATH would need -legacy for that.
OPENSSL=/usr/bin/openssl

if [ "$(uname)" != Darwin ]; then
	echo "Only needed on macOS." >&2
	exit 0
fi
if security find-identity -p codesigning "$KEYCHAIN" | grep -q "\"$NAME\""; then
	echo "The \"$NAME\" certificate is already in the login keychain."
	exit 0
fi

dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
# A random throwaway password: the file only carries the key into the keychain.
pass=$(LC_ALL=C tr -dc 'A-Za-z0-9' </dev/urandom | head -c 24)

cat >"$dir/cert.cnf" <<EOF
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = $NAME
[ext]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
EOF

"$OPENSSL" req -x509 -newkey rsa:2048 -nodes -days 3650 \
	-config "$dir/cert.cnf" -keyout "$dir/key.pem" -out "$dir/cert.pem" 2>/dev/null
"$OPENSSL" pkcs12 -export -name "$NAME" -inkey "$dir/key.pem" -in "$dir/cert.pem" \
	-out "$dir/cert.p12" -passout "pass:$pass"

# -T lets codesign use the key without asking each time.
security import "$dir/cert.p12" -k "$KEYCHAIN" -P "$pass" -T /usr/bin/codesign
echo "Trusting it for code signing; macOS asks for your password."
security add-trusted-cert -p codeSign -k "$KEYCHAIN" "$dir/cert.pem"

echo "Done. The next 'make dev' or 'make up' is signed; click \"Always Allow\" once more."
