#!/bin/sh
# Builds the release app and packs it as target/windows/kagi-<version>-x64.msi
# with WiX 5 (`dotnet tool install --global wix --version 5.0.2`), from
# packaging/windows/kagi.wxs. Unsigned until there is an Authenticode
# certificate. Runs in Git Bash, as `make msi`.
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$root/Cargo.toml")
out="$root/target/windows"

# wix.exe takes Windows paths, not Git Bash's /c/... ones.
win() { cygpath -w "$1"; }

cargo build --release -p kagi --manifest-path "$root/Cargo.toml"
mkdir -p "$out"
wix build -arch x64 \
    -d Version="$version" \
    -d Binary="$(win "$root/target/release/kagi.exe")" \
    -d Icon="$(win "$root/brand/icon/kagi.ico")" \
    -d Licenses="$(win "$root/packaging")" \
    -o "$(win "$out/kagi-$version-x64.msi")" \
    "$(win "$root/packaging/windows/kagi.wxs")"
echo "wrote $out/kagi-$version-x64.msi"
