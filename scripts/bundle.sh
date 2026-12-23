#!/bin/sh
# Builds the release app and packs it as target/release/bundle/Kagi.app:
# the binary, Info.plist, and the icon compiled from brand/icon/out/
# AppIcon.icon (light, dark and tinted on macOS 26, an .icns before), then
# signs it (scripts/sign_app.sh). Run `make icon` first.
set -eu

[ "$(uname)" = Darwin ] || { echo "bundle: macOS only" >&2; exit 1; }
root=$(cd "$(dirname "$0")/.." && pwd)
icon="$root/brand/icon/out/AppIcon.icon"
[ -d "$icon" ] || { echo "bundle: $icon is missing; run 'make icon' first" >&2; exit 1; }

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$root/Cargo.toml")
app="$root/target/release/bundle/Kagi.app"

cargo build --release -p kagi --manifest-path "$root/Cargo.toml"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$root/target/release/kagi" "$app/Contents/MacOS/kagi"
# Shipped without local symbols: 15 MB smaller (`make up` keeps them).
strip -x "$app/Contents/MacOS/kagi"
# The licenses: Kagi's, and the third-party software's it includes.
cp "$root/packaging/LICENSE.txt" "$root/packaging/THIRD-PARTY-LICENSES.txt" "$app/Contents/Resources/"

# The icon: Assets.car for macOS 26 (appearances), AppIcon.icns before.
xcrun actool --compile "$app/Contents/Resources" --platform macosx \
	--minimum-deployment-target 13.0 --app-icon AppIcon \
	--output-partial-info-plist "$root/target/release/bundle/icon.plist" \
	"$icon" >/dev/null

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key><string>en</string>
	<key>CFBundleDisplayName</key><string>Kagi</string>
	<key>CFBundleExecutable</key><string>kagi</string>
	<key>CFBundleIconFile</key><string>AppIcon</string>
	<key>CFBundleIconName</key><string>AppIcon</string>
	<key>CFBundleIdentifier</key><string>dev.kagi</string>
	<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
	<key>CFBundleName</key><string>Kagi</string>
	<key>CFBundlePackageType</key><string>APPL</string>
	<key>CFBundleShortVersionString</key><string>$version</string>
	<key>CFBundleVersion</key><string>$version</string>
	<key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
	<key>LSMinimumSystemVersion</key><string>13.0</string>
	<key>NSHighResolutionCapable</key><true/>
	<key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict>
</plist>
PLIST

"$root/scripts/sign_app.sh" "$app"
echo "built $app ($version)"
