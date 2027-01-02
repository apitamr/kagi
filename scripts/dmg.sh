#!/bin/sh
# Packs target/release/bundle/Kagi.app into kagi-<version>.dmg: the app
# and a link to /Applications to drag it onto, in the window that
# packaging/macos lays out with dmgbuild. Signed like the app (see
# scripts/sign_app.sh); with $NOTARY_PROFILE and a Developer ID it is also
# notarized and stapled, so it opens on any Mac. Run `make bundle` first (and
# `make notarize` before, so the app inside carries its own ticket too).
set -eu

[ "$(uname)" = Darwin ] || { echo "dmg: macOS only" >&2; exit 1; }
root=$(cd "$(dirname "$0")/.." && pwd)
bundle="$root/target/release/bundle"
app="$bundle/Kagi.app"
command -v uvx >/dev/null || { echo "dmg: uv is not installed: brew install uv" >&2; exit 1; }
[ -d "$app" ] || { echo "dmg: run 'make bundle' first" >&2; exit 1; }

version=$(defaults read "$app/Contents/Info" CFBundleShortVersionString)
dmg="$bundle/kagi-$version.dmg"
look="$root/packaging/macos"
rm -f "$dmg"
uvx dmgbuild@1.6.7 -s "$look/dmg_settings.py" -D app="$app" -D here="$look" \
	"Kagi $version" "$dmg"

if [ -n "${SIGN_IDENTITY:-}" ]; then
	codesign --force --timestamp --sign "$SIGN_IDENTITY" "$dmg"
	if [ -n "${NOTARY_PROFILE:-}" ]; then
		xcrun notarytool submit "$dmg" --keychain-profile "$NOTARY_PROFILE" ${NOTARY_KEYCHAIN:+--keychain "$NOTARY_KEYCHAIN"} --wait
		xcrun stapler staple "$dmg"
	fi
fi
hdiutil verify -quiet "$dmg"
echo "built $dmg"
