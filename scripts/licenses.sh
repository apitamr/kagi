#!/bin/sh
# Writes packaging/LICENSE.txt, Kagi's own licences (LICENSE-MIT and
# LICENSE-APACHE) as one text, and packaging/THIRD-PARTY-LICENSES.txt, the notices and licences of what
# Kagi ships that others made: the Rust libraries it's built with (from
# cargo-about over every platform it ships for, about.toml), the JetBrains
# Mono font, the Lucide icons, the colour themes' credits, DuckDB's bundled
# code and the database logos (packaging/third-party/). Every
# package carries it beside LICENSE.txt, and Settings › General shows it.
# Run again when dependencies change (`cargo install cargo-about --features cli`).
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
parts=$root/packaging/third-party
out=$root/packaging/THIRD-PARTY-LICENSES.txt
{
    printf 'Kagi is licensed under either of the MIT licence or the Apache\nLicense, Version 2.0, at your option.\n\n'
    cat "$root/LICENSE-MIT"
    printf '\n\n'
    cat "$root/LICENSE-APACHE"
} > "$root/packaging/LICENSE.txt"

crates=$(mktemp)
trap 'rm -f "$crates"' EXIT
cargo about generate --config "$root/about.toml" -m "$root/crates/kagi/Cargo.toml" \
    "$parts/crates.hbs" -o "$crates"
{
    cat <<'HEAD'
Third-party software in Kagi
============================

Kagi itself is under the MIT or the Apache 2.0 licence, at your option
(LICENSE.txt). It includes the
software below, made by others, under these licences.

HEAD
    printf 'The JetBrains Mono font\n=======================\n\n'
    cat "$parts/JetBrainsMono-OFL.txt"
    printf '\n\n'
    printf 'The Lucide icons\n================\n\n'
    cat "$parts/Lucide-ISC.txt"
    printf '\n\n'
    cat "$parts/themes.txt"
    printf '\n\n'
    cat "$parts/other.txt"
    printf '\n\n'
    cat "$crates"
} > "$out"
echo "wrote $out ($(wc -c < "$out" | tr -d ' ') bytes)"
