#!/bin/sh
# Wraps a development build in a minimal Kagi.app next to it and prints the
# executable to run, so macOS names the app (its menu bar, the Dock) from
# the bundle's Info.plist, "Kagi", not after the binary, "kagi". The binary
# is hard-linked, not copied, and the bundle signed like the binary would be
# (scripts/dev_sign.sh, same identifier, so the keychain still knows it).
# Off macOS it prints the binary itself.
set -eu

binary=$1
if [ "$(uname)" != Darwin ]; then
	echo "$binary"
	exit 0
fi
root=$(cd "$(dirname "$0")/.." && pwd)
app="$(dirname "$binary")/Kagi.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
ln -f "$binary" "$app/Contents/MacOS/kagi"
# The icon, once `make icon` has rendered it.
icon="$root/brand/icon/out/kagi.icns"
[ -f "$icon" ] && cp "$icon" "$app/Contents/Resources/AppIcon.icns"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDisplayName</key><string>Kagi</string>
	<key>CFBundleExecutable</key><string>kagi</string>
	<key>CFBundleIconFile</key><string>AppIcon</string>
	<key>CFBundleIdentifier</key><string>dev.kagi</string>
	<key>CFBundleName</key><string>Kagi</string>
	<key>CFBundlePackageType</key><string>APPL</string>
	<key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
# An interrupted codesign leaves its temporary file here, which the next one
# takes for a broken part of the bundle and refuses to sign.
rm -f "$app/Contents/MacOS/kagi.cstemp"
# Ad hoc first, so the bundle is whole even without the dev certificate,
# which then signs over it.
codesign --force --sign - --identifier dev.kagi "$app" >&2
"$root/scripts/dev_sign.sh" "$app" >&2
echo "$app/Contents/MacOS/kagi"
