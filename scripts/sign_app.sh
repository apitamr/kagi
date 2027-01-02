#!/bin/sh
# Signs an app bundle: with $SIGN_IDENTITY (a "Developer ID Application"
# certificate, with the hardened runtime and a timestamp, as notarizing
# needs), else the "Kagi dev" one (scripts/dev_cert.sh), else ad hoc.
set -eu

app=$1
dev="Kagi dev"
root=$(cd "$(dirname "$0")/.." && pwd)

if [ -n "${SIGN_IDENTITY:-}" ]; then
	codesign --force --deep --options runtime --timestamp \
		--entitlements "$root/packaging/macos/entitlements.plist" --sign "$SIGN_IDENTITY" "$app"
	echo "signed with $SIGN_IDENTITY"
elif security find-identity -p codesigning | grep -q "\"$dev\""; then
	codesign --force --deep --sign "$dev" "$app"
	echo "signed with the dev certificate (this Mac only; set SIGN_IDENTITY to ship)"
else
	codesign --force --deep --sign - "$app"
	echo "signed ad hoc (this Mac only; set SIGN_IDENTITY to ship)"
fi
codesign --verify --strict "$app"
