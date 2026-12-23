#!/bin/sh
# Packs the release app for Linux, in the container `make linux-package`
# runs (scripts/linux.sh): the binary, its .desktop entry and the corgi's
# icons as a /usr tree, then as a tarball with the PKGBUILD that installs
# it, a .deb and an AppImage, all in target/linux-<arch>/.
# scripts/linux/flatpak.sh then packs the same tree as a Flatpak.
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$root/Cargo.toml")
arch=$(uname -m)
deb_arch=$(dpkg --print-architecture)
out="$root/target/linux-$arch"
name="kagi-$version-$arch"
stage="$out/$name"
# Kagi's package repositories (scripts/linux/repos.sh builds them).
repo_site=https://apitamr.github.io/kagi
# appimagetool's own AppImage, pinned; run extracted, as containers have no FUSE.
appimagetool_url="https://github.com/AppImage/appimagetool/releases/download/1.9.0/appimagetool-$arch.AppImage"

cargo build --release -p kagi --manifest-path "$root/Cargo.toml"
# Release, as the build above: the example links every dependency.
cargo run -q --release -p kagi --example render_icon --manifest-path "$root/Cargo.toml" >/dev/null

rm -rf "$stage" && mkdir -p "$stage/usr/bin" "$stage/usr/share/applications"
install -m 755 -s "${CARGO_TARGET_DIR:-$root/target}/release/kagi" "$stage/usr/bin/kagi"
install -m 644 "$root/packaging/linux/dev.kagi.desktop" "$stage/usr/share/applications/"
mkdir -p "$stage/usr/share/icons"
cp -R "$root/brand/icon/out/hicolor" "$stage/usr/share/icons/"
# The licenses, where Linux keeps them: Kagi's, and the third-party
# software's it includes; the .deb's also as Debian's copyright.
install -D -m 644 "$root/packaging/LICENSE.txt" "$stage/usr/share/licenses/kagi/LICENSE"
install -D -m 644 "$root/packaging/THIRD-PARTY-LICENSES.txt" "$stage/usr/share/licenses/kagi/THIRD-PARTY-LICENSES"

tar -C "$stage" -czf "$out/$name.tar.gz" usr
sum=$(sha256sum "$out/$name.tar.gz" | cut -d' ' -f1)
sed -e "s/^pkgver=.*/pkgver=$version/" -e "s/^sha256sums=.*/sha256sums=('$sum')/" \
    "$root/packaging/arch/PKGBUILD" > "$out/PKGBUILD"
echo "wrote $out/$name.tar.gz and its PKGBUILD"

# .deb: the same tree, with the libraries GPUI and OpenSSL load.
deb="$out/deb"
rm -rf "$deb" && cp -R "$stage" "$deb" && mkdir -p "$deb/DEBIAN"
cat > "$deb/DEBIAN/control" <<CONTROL
Package: kagi
Version: $version
Architecture: $deb_arch
Maintainer: apitamr <apitamr@users.noreply.github.com>
Installed-Size: $(du -sk "$stage/usr" | cut -f1)
Depends: libc6, libgcc-s1, libssl3, libzstd1, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libxcb1, libfontconfig1, libfreetype6, libvulkan1
Recommends: openssh-client
Suggests: postgresql-client, default-mysql-client
Section: database
Priority: optional
Homepage: https://github.com/apitamr/kagi
Description: A fast, lightweight database client for SQL, NoSQL and object storage
 PostgreSQL, MySQL and MariaDB, SQLite, DuckDB, SQL Server, ClickHouse,
 CockroachDB, MongoDB, Redis and S3-compatible storage (Amazon S3,
 Cloudflare R2, MinIO) in one native window: browse and edit tables, run
 queries, draw the schema, compare schemas, dump and restore, through SSH
 tunnels and TLS, with passwords kept in the system's keyring.
CONTROL
install -D -m 644 "$root/packaging/LICENSE.txt" "$deb/usr/share/doc/kagi/copyright"
install -D -m 644 "$root/packaging/THIRD-PARTY-LICENSES.txt" "$deb/usr/share/doc/kagi/THIRD-PARTY-LICENSES"
# Its listing, as the Flatpak's under the .deb's own id, so software
# centres (Ubuntu's App Center) show its icon, name, licence and description.
mkdir -p "$deb/usr/share/metainfo"
sed -e "s/io\.github\.apitamr\.kagi_releases\.Kagi/dev.kagi/g" \
    -e "s/@VERSION@/$version/" -e "s/@DATE@/$(date -u +%Y-%m-%d)/" \
    "$root/packaging/flatpak/io.github.apitamr.kagi_releases.Kagi.metainfo.xml" \
    > "$deb/usr/share/metainfo/dev.kagi.metainfo.xml"
# With the repositories' key: the package adds Kagi's APT repository, so
# the system's updates bring the next version (as Chrome's and VS Code's
# packages do). Files of its own, so removing the package removes them.
key="$root/packaging/repo/kagi.asc"
if [ -f "$key" ]; then
    mkdir -p "$deb/usr/share/keyrings" "$deb/etc/apt/sources.list.d"
    cp "$key" "$deb/usr/share/keyrings/kagi-archive-keyring.asc"
    cat > "$deb/etc/apt/sources.list.d/kagi.sources" <<SOURCES
Types: deb
URIs: $repo_site/apt
Suites: stable
Components: main
Architectures: $deb_arch
Signed-By: /usr/share/keyrings/kagi-archive-keyring.asc
SOURCES
    echo /etc/apt/sources.list.d/kagi.sources > "$deb/DEBIAN/conffiles"
fi
dpkg-deb --root-owner-group --build "$deb" "$out/kagi_${version}_$deb_arch.deb" >/dev/null
rm -rf "$deb"
echo "wrote $out/kagi_${version}_$deb_arch.deb"

# AppImage: the tree as an AppDir, its entry and icon at the top.
appdir="$out/AppDir"
rm -rf "$appdir" && cp -R "$stage" "$appdir"
cp "$root/packaging/linux/dev.kagi.desktop" "$appdir/"
cp "$root/brand/icon/out/hicolor/256x256/apps/dev.kagi.png" "$appdir/"
ln -s dev.kagi.png "$appdir/.DirIcon"
ln -s usr/bin/kagi "$appdir/AppRun"
tool="$out/appimagetool"
[ -x "$tool" ] || { curl -fsSL -o "$tool" "$appimagetool_url" && chmod +x "$tool"; }
APPIMAGE_EXTRACT_AND_RUN=1 ARCH=$arch "$tool" --no-appstream "$appdir" "$out/$name.AppImage" >"$out/appimagetool.log" 2>&1 ||
    { cat "$out/appimagetool.log" >&2; echo "package: appimagetool failed" >&2; exit 1; }
rm -rf "$appdir"
echo "wrote $out/$name.AppImage"
