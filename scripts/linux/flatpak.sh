#!/bin/sh
# Packs the tarball scripts/linux/package.sh made as a Flatpak bundle,
# target/linux-<arch>/kagi-<version>-<arch>.flatpak, and writes what Flathub
# builds to target/linux-<arch>/flathub/: the manifest (its tarball's URL in
# this version's release and checksum filled in), the metainfo and
# flathub.json. Needs flatpak and flatpak-builder; the runtime comes from
# Flathub, and the bundle names Flathub so installing it fetches the runtime
# too.
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$root/Cargo.toml")
arch=$(uname -m)
out="$root/target/linux-$arch"
tarball="$out/kagi-$version-$arch.tar.gz"
id=io.github.apitamr.kagi_releases.Kagi
remote=https://dl.flathub.org/repo/flathub.flatpakrepo

[ -f "$tarball" ] || { echo "flatpak: run scripts/linux/package.sh first" >&2; exit 1; }
sum=$(sha256sum "$tarball" | cut -d' ' -f1)

rm -rf "$out/flathub" && mkdir -p "$out/flathub"
sed -e "s/@VERSION@/$version/g" -e "s/@SHA256@/$sum/" \
    "$root/packaging/flatpak/$id.yml" > "$out/flathub/$id.yml"
sed -e "s/@VERSION@/$version/" -e "s/@DATE@/$(date -u +%Y-%m-%d)/" \
    "$root/packaging/flatpak/$id.metainfo.xml" > "$out/flathub/$id.metainfo.xml"
cp "$root/packaging/flatpak/flathub.json" "$out/flathub/"

# Built here from the tarball above, as the release isn't published yet:
# the same manifest, the URL swapped for the file.
here="$out/flatpak-local"
rm -rf "$here" && mkdir -p "$here"
cp "$out/flathub/$id.metainfo.xml" "$here/"
sed "s|^\( *\)url: https://github.com/apitamr/kagi/.*|\1path: $tarball|" \
    "$out/flathub/$id.yml" > "$here/$id.yml"

flatpak remote-add --user --if-not-exists flathub "$remote"
# Screenshots mirrored as Flathub's own build does, so the repo lints the same.
flatpak-builder --user --install-deps-from=flathub --force-clean --disable-rofiles-fuse \
    --mirror-screenshots-url=https://dl.flathub.org/media/ \
    --state-dir="$out/flatpak-state" --repo="$out/flatpak-repo" \
    "$out/flatpak-build" "$here/$id.yml"
# Signed with the repositories' key (REPO_GPG_KEY_ID, its private half in
# gpg's keyring, as the release's build has it), the bundle names Kagi's
# Flatpak repository as where its updates come from (scripts/linux/repos.sh)
# and trusts its key; Flatpak then wants the bundle signed by it too.
# Without it, a plain bundle, as a local build makes.
key="$root/packaging/repo/kagi.asc"
origin=""
if [ -f "$key" ] && [ -n "${REPO_GPG_KEY_ID:-}" ]; then
    flatpak build-sign --gpg-sign="$REPO_GPG_KEY_ID" "$out/flatpak-repo" "$id"
    origin="--repo-url=https://apitamr.github.io/kagi/flatpak/ --gpg-keys=$key --gpg-sign=$REPO_GPG_KEY_ID"
fi
# shellcheck disable=SC2086 # Three options or none.
flatpak build-bundle --runtime-repo="$remote" $origin \
    "$out/flatpak-repo" "$out/kagi-$version-$arch.flatpak" "$id"
echo "wrote $out/kagi-$version-$arch.flatpak and $out/flathub/"
