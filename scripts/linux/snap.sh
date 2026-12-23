#!/bin/sh
# Packs the tarball scripts/linux/package.sh made as a snap,
# target/linux-<arch>/kagi_<version>_<amd64|arm64>.snap, from
# packaging/snap/snapcraft.yaml. Needs snapcraft; builds on the host
# (--destructive-mode), which must be Ubuntu 24.04 as the snap's base is
# (the release's build is), and as root, as it installs the build snaps
# (the GNOME SDK, Mesa) there: run it with sudo.
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$root/Cargo.toml")
arch=$(uname -m)
snap_arch=$(dpkg --print-architecture)
out="$root/target/linux-$arch"
tarball="$out/kagi-$version-$arch.tar.gz"
[ -f "$tarball" ] || { echo "snap: run scripts/linux/package.sh first" >&2; exit 1; }

work="$out/snap"
rm -rf "$work" && mkdir -p "$work/snap/gui" "$work/app"
sed "s/@VERSION@/$version/" "$root/packaging/snap/snapcraft.yaml" > "$work/snap/snapcraft.yaml"
tar -xzf "$tarball" -C "$work/app"
# The entry's icon as the snap ships it, so the host's launcher finds it.
sed -i 's|^Icon=.*|Icon=${SNAP}/meta/gui/kagi.png|' "$work/app/usr/share/applications/dev.kagi.desktop"
cp "$work/app/usr/share/icons/hicolor/256x256/apps/dev.kagi.png" "$work/snap/gui/kagi.png"
# Packed in its project folder, as snapcraft writes nowhere else, then
# moved out next to the other packages.
(cd "$work" && snapcraft pack --destructive-mode --output "kagi_${version}_$snap_arch.snap")
mv "$work/kagi_${version}_$snap_arch.snap" "$out/"
echo "wrote $out/kagi_${version}_$snap_arch.snap"
