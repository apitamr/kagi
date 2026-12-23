#!/bin/sh
# Packs target/release/bundle/Kagi.app into kagi-<version>.dmg: the app
# and a link to /Applications to drag it onto. Signed like the app (see
# scripts/sign_app.sh); with $NOTARY_PROFILE and a Developer ID it is also
# notarized and stapled, so it opens on any Mac. Run `make bundle` first (and
# `make notarize` before, so the app inside carries its own ticket too).
set -eu

[ "$(uname)" = Darwin ] || { echo "dmg: macOS only" >&2; exit 1; }
root=$(cd "$(dirname "$0")/.." && pwd)
bundle="$root/target/release/bundle"
app="$bundle/Kagi.app"
[ -d "$app" ] || { echo "dmg: run 'make bundle' first" >&2; exit 1; }

version=$(defaults read "$app/Contents/Info" CFBundleShortVersionString)
dmg="$bundle/kagi-$version.dmg"
staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT

ditto "$app" "$staging/Kagi.app"
ln -s /Applications "$staging/Applications"
rm -f "$dmg"
hdiutil create -quiet -volname "Kagi $version" -srcfolder "$staging" \
	-fs HFS+ -format UDZO -ov "$dmg"

if [ -n "${SIGN_IDENTITY:-}" ]; then
	codesign --force --timestamp --sign "$SIGN_IDENTITY" "$dmg"
	if [ -n "${NOTARY_PROFILE:-}" ]; then
		xcrun notarytool submit "$dmg" --keychain-profile "$NOTARY_PROFILE" --wait
		xcrun stapler staple "$dmg"
	fi
fi
hdiutil verify -quiet "$dmg"
echo "built $dmg"
