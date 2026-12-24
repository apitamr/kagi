#!/bin/sh
# Signs an app bundle: with $SIGN_IDENTITY (a "Developer ID Application"
# certificate, with the hardened runtime and a timestamp, as notarizing
# needs), else the releases' self-signed certificate, whose key and certificate
# $MAC_SIGNING_KEY holds as PEM (scripts/release_cert.sh), else the "Kagi dev"
# one (scripts/dev_cert.sh), else ad hoc.
set -eu

app=$1
dev="Kagi dev"

# In a keychain of its own, gone afterwards, so what's in the others is untouched.
sign_with_release_cert() {
	dir=$(mktemp -d)
	keychain="$dir/release.keychain-db"
	trap 'security delete-keychain "$keychain" 2>/dev/null || true; rm -rf "$dir"' EXIT
	pass=$(/usr/bin/openssl rand -hex 24)
	(umask 077 && printf '%s\n' "$MAC_SIGNING_KEY" > "$dir/key.pem")
	/usr/bin/openssl pkcs12 -export -in "$dir/key.pem" -out "$dir/cert.p12" -passout "pass:$pass"
	security create-keychain -p "$pass" "$keychain"
	security unlock-keychain -p "$pass" "$keychain"
	security import "$dir/cert.p12" -k "$keychain" -P "$pass" -T /usr/bin/codesign >/dev/null
	# Lets codesign use the key without a dialog.
	security set-key-partition-list -S apple-tool:,apple: -s -k "$pass" "$keychain" >/dev/null
	# macOS 26's codesign finds the key only in a keychain on the search list.
	# Deleting the keychain takes it off again.
	security list-keychains -d user | xargs security list-keychains -d user -s "$keychain"
	# By its hash: a name finds only certificates this Mac trusts.
	leaf=$(/usr/bin/openssl x509 -in "$dir/key.pem" -noout -fingerprint -sha1 | sed 's/.*=//; s/://g')
	codesign --force --deep --keychain "$keychain" --sign "$leaf" "$app"
}

if [ -n "${SIGN_IDENTITY:-}" ]; then
	codesign --force --deep --options runtime --timestamp --sign "$SIGN_IDENTITY" "$app"
	echo "signed with $SIGN_IDENTITY"
elif [ -n "${MAC_SIGNING_KEY:-}" ]; then
	sign_with_release_cert
	echo "signed with the releases' self-signed certificate"
elif security find-identity -p codesigning | grep -q "\"$dev\""; then
	codesign --force --deep --sign "$dev" "$app"
	echo "signed with the dev certificate (this Mac only; set SIGN_IDENTITY to ship)"
else
	codesign --force --deep --sign - "$app"
	echo "signed ad hoc (this Mac only; set SIGN_IDENTITY to ship)"
fi
codesign --verify --strict "$app"
