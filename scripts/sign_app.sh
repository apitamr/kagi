#!/bin/sh
# Signs an app bundle: with $SIGN_IDENTITY (a "Developer ID Application"
# certificate, with the hardened runtime and a timestamp, as notarizing
# needs), else the "Kagi dev" certificate (scripts/dev_cert.sh), else
# ad hoc, which runs on this Mac only.
set -eu

app=$1
dev="Kagi dev"

if [ -n "${SIGN_IDENTITY:-}" ]; then
	codesign --force --deep --options runtime --timestamp --sign "$SIGN_IDENTITY" "$app"
	echo "signed with $SIGN_IDENTITY"
elif security find-identity -p codesigning | grep -q "\"$dev\""; then
	codesign --force --deep --sign "$dev" "$app"
	echo "signed with the dev certificate (this Mac only; set SIGN_IDENTITY to ship)"
else
	codesign --force --deep --sign - "$app"
	echo "signed ad hoc (this Mac only; set SIGN_IDENTITY to ship)"
fi
codesign --verify --strict "$app"
