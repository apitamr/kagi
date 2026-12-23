#!/bin/sh
# Builds Kagi's package repositories from release files, for
# GitHub Pages (https://apitamr.github.io/kagi): APT for the .deb,
# pacman for the Arch package and Flatpak for the bundle, each signed with
# the repositories' key, and the files that set a system up to use them.
# The site is made again from the releases each time, nothing kept between.
#
#   scripts/linux/repos.sh FILES SITE
#
# FILES holds the last releases' kagi_<ver>_<amd64|arm64>.deb,
# kagi-bin-<ver>-1-x86_64.pkg.tar.zst and kagi-<ver>-<x86_64|aarch64>.flatpak
# (the newest of each processor's is the Flatpak repository's);
# SITE is written (emptied first). REPO_GPG_KEY_ID is the fingerprint of
# the private key in gpg's keyring. Needs gpg, apt-ftparchive (apt-utils)
# and flatpak; repo-add (pacman) or else docker, which runs it in Arch's
# image.
set -eu

[ $# = 2 ] || { echo "usage: repos.sh FILES SITE" >&2; exit 2; }
root=$(cd "$(dirname "$0")/../.." && pwd)
files=$(cd "$1" && pwd)
site=$2
key=${REPO_GPG_KEY_ID:?the fingerprint of the signing key}
url=https://apitamr.github.io/kagi
id=io.github.apitamr.kagi_releases.Kagi
rm -rf "$site" && mkdir -p "$site"
site=$(cd "$site" && pwd)
gpg --armor --export "$key" > "$site/kagi.asc"

# APT: one suite, stable, of every .deb given, an index per processor.
apt_repo() {
    pool="$site/apt/pool/main"
    dists="$site/apt/dists/stable"
    mkdir -p "$pool"
    cp "$files"/kagi_*_*.deb "$pool/"
    arches=""
    for arch in amd64 arm64; do
        ls "$pool"/kagi_*_"$arch".deb >/dev/null 2>&1 || continue
        mkdir -p "$dists/main/binary-$arch"
        (cd "$site/apt" && apt-ftparchive --arch "$arch" packages pool > "dists/stable/main/binary-$arch/Packages")
        gzip -9kn "$dists/main/binary-$arch/Packages"
        arches="$arches $arch"
    done
    apt-ftparchive \
        -o APT::FTPArchive::Release::Origin=Kagi \
        -o APT::FTPArchive::Release::Label=Kagi \
        -o APT::FTPArchive::Release::Suite=stable \
        -o APT::FTPArchive::Release::Codename=stable \
        -o "APT::FTPArchive::Release::Architectures=${arches# }" \
        -o APT::FTPArchive::Release::Components=main \
        release "$dists" > "$dists/Release.tmp"
    mv "$dists/Release.tmp" "$dists/Release"
    gpg --batch --yes --local-user "$key" --clearsign -o "$dists/InRelease" "$dists/Release"
    gpg --batch --yes --local-user "$key" --armor --detach-sign -o "$dists/Release.gpg" "$dists/Release"
}

# pacman: the repository [kagi], each package signed (its database isn't:
# pacman checks the packages, the setup says so).
pacman_repo() {
    arch="$site/arch/x86_64"
    mkdir -p "$arch"
    cp "$files"/kagi-bin-*-x86_64.pkg.tar.zst "$arch/"
    for package in "$arch"/*.pkg.tar.zst; do
        gpg --batch --yes --local-user "$key" --detach-sign -o "$package.sig" "$package"
    done
    if command -v repo-add >/dev/null; then
        (cd "$arch" && repo-add -q kagi.db.tar.gz ./*.pkg.tar.zst)
    else
        docker run --rm -v "$arch:/repo" -w /repo archlinux:latest \
            sh -c 'repo-add -q kagi.db.tar.gz ./*.pkg.tar.zst && chown -R '"$(id -u):$(id -g)"' /repo'
    fi
    # Pages serves no links: the names pacman asks for as files.
    for name in kagi.db kagi.files; do
        rm -f "$arch/$name" && cp "$arch/$name.tar.gz" "$arch/$name"
    done
    fingerprint=$(gpg --with-colons --fingerprint "$key" | awk -F: '/^fpr/ {print $10; exit}')
    sed -e "s#@SITE@#$url#g" -e "s#@FINGERPRINT@#$fingerprint#g" \
        "$root/packaging/repo/arch-setup.sh" > "$site/arch/setup.sh"
}

# Flatpak: each processor's newest bundle as the app's commit for it, the
# summary signed for `flatpak update` and the portal Kagi updates itself
# through.
flatpak_repo() {
    repo="$site/flatpak"
    ostree init --mode=archive-z2 --repo="$repo"
    for arch in x86_64 aarch64; do
        bundle=$(ls "$files"/kagi-*-"$arch".flatpak 2>/dev/null | sort -V | tail -n 1)
        [ -n "$bundle" ] && flatpak build-import-bundle --gpg-sign="$key" "$repo" "$bundle"
    done
    # Run in kagi-releases, where Kagi was published before: its repository
    # sends the copies installed from it here (docs/releasing.md).
    moved=""
    [ "${GITHUB_REPOSITORY:-}" = apitamr/kagi-releases ] && moved="--redirect-url=$url/flatpak/"
    # shellcheck disable=SC2086 # One option or none.
    flatpak build-update-repo --gpg-sign="$key" --generate-static-deltas $moved \
        --title=Kagi --default-branch=master "$repo"
    gpgkey=$(gpg --export "$key" | base64 | tr -d '\n')
    cat > "$site/kagi.flatpakref" <<REF
[Flatpak Ref]
Name=$id
Branch=master
Title=Kagi
Url=$url/flatpak/
GPGKey=$gpgkey
RuntimeRepo=https://dl.flathub.org/repo/flathub.flatpakrepo
IsRuntime=false
REF
    cat > "$site/kagi.flatpakrepo" <<REPO
[Flatpak Repo]
Title=Kagi
Url=$url/flatpak/
GPGKey=$gpgkey
REPO
}

# Each from its files, when they were given.
some() { ls "$files"/$1 >/dev/null 2>&1; }
if some 'kagi_*_*.deb'; then apt_repo; else echo "repos: no .deb, no APT repository" >&2; fi
if some 'kagi-bin-*.pkg.tar.zst'; then pacman_repo; else echo "repos: no Arch package, no pacman repository" >&2; fi
if some 'kagi-*.flatpak'; then flatpak_repo; else echo "repos: no Flatpak bundle, no Flatpak repository" >&2; fi
cp "$root/packaging/repo/index.html" "$site/index.html"
echo "wrote $site"
