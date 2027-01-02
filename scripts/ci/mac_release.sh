#!/bin/sh
# For release.yml: signs target/release/bundle/Kagi.app with the Developer ID,
# has Apple notarize it, and packs it into a .dmg that is signed and notarized
# too. docs/releasing.md says where the secrets come from:
#   MAC_DEVELOPER_ID   the certificate's private key and the certificate, as PEM
#   NOTARY_KEY, NOTARY_KEY_ID, NOTARY_ISSUER_ID   an App Store Connect team key
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
dir=$(mktemp -d)
# A keychain of its own, gone afterwards, so what's in the others is untouched.
NOTARY_KEYCHAIN="$dir/release.keychain-db"
trap 'security delete-keychain "$NOTARY_KEYCHAIN" 2>/dev/null || true; rm -rf "$dir"' EXIT
pass=$(/usr/bin/openssl rand -hex 24)

printf '%s\n' "$MAC_DEVELOPER_ID" > "$dir/id.pem"
printf '%s\n' "$NOTARY_KEY" > "$dir/notary.p8"
/usr/bin/openssl pkcs12 -export -in "$dir/id.pem" -out "$dir/id.p12" -passout "pass:$pass"
# What signed the certificate, which not every Mac has.
curl -fsSL --retry 3 https://www.apple.com/certificateauthority/DeveloperIDG2CA.cer -o "$dir/ca.cer"

security create-keychain -p "$pass" "$NOTARY_KEYCHAIN"
# Without the default lock after five minutes: notarizing may take longer.
security set-keychain-settings "$NOTARY_KEYCHAIN"
security unlock-keychain -p "$pass" "$NOTARY_KEYCHAIN"
security import "$dir/id.p12" -k "$NOTARY_KEYCHAIN" -P "$pass" -T /usr/bin/codesign >/dev/null
security import "$dir/ca.cer" -k "$NOTARY_KEYCHAIN" >/dev/null
# Lets codesign use the key without a dialog.
security set-key-partition-list -S apple-tool:,apple: -s -k "$pass" "$NOTARY_KEYCHAIN" >/dev/null
# macOS 26's codesign finds the key only in a keychain on the search list.
# Deleting the keychain takes it off again.
security list-keychains -d user | xargs security list-keychains -d user -s "$NOTARY_KEYCHAIN"

NOTARY_PROFILE=kagi-release
xcrun notarytool store-credentials "$NOTARY_PROFILE" --keychain "$NOTARY_KEYCHAIN" \
	--key "$dir/notary.p8" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER_ID"
# By its hash: the same for any certificate, whatever its name.
SIGN_IDENTITY=$(/usr/bin/openssl x509 -in "$dir/id.pem" -noout -fingerprint -sha1 | sed 's/.*=//; s/://g')
export SIGN_IDENTITY NOTARY_PROFILE NOTARY_KEYCHAIN

# The .dmg is laid out by a package from PyPI, which needs none of these.
unset MAC_DEVELOPER_ID NOTARY_KEY
rm "$dir/id.pem" "$dir/id.p12" "$dir/notary.p8"

"$root/scripts/sign_app.sh" "$root/target/release/bundle/Kagi.app"
"$root/scripts/notarize.sh"
"$root/scripts/dmg.sh"
