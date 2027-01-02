#!/bin/sh
# Notarizes and staples the bundle, so Gatekeeper opens it on any Mac. It must
# be signed with a Developer ID (SIGN_IDENTITY when bundling). $NOTARY_PROFILE
# names credentials saved once with
#   xcrun notarytool store-credentials <profile> --apple-id … --team-id …
# in the login keychain, or in the one at $NOTARY_KEYCHAIN.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
app="$root/target/release/bundle/Kagi.app"
zip="$root/target/release/bundle/kagi.zip"

[ -n "${NOTARY_PROFILE:-}" ] || { echo "notarize: set NOTARY_PROFILE (see this script)" >&2; exit 1; }
[ -d "$app" ] || { echo "notarize: run 'make bundle' first" >&2; exit 1; }
codesign -dvv "$app" 2>&1 | grep -q "Authority=Developer ID Application" ||
	{ echo "notarize: the app is not signed with a Developer ID (set SIGN_IDENTITY and run 'make bundle')" >&2; exit 1; }

ditto -c -k --keepParent "$app" "$zip"
xcrun notarytool submit "$zip" --keychain-profile "$NOTARY_PROFILE" ${NOTARY_KEYCHAIN:+--keychain "$NOTARY_KEYCHAIN"} --wait
xcrun stapler staple "$app"
# The zip people download holds the stapled app.
rm "$zip" && ditto -c -k --keepParent "$app" "$zip"
echo "notarized $zip"
