#!/bin/sh
# Writes the sandbox's file databases, the sample shop in each, to
# target/sandbox, and the connections to import, target/sandbox/connections.toml
# (scripts/sandbox/connections.toml with their paths filled in).
set -e
here=$(cd "$(dirname "$0")" && pwd)
out="$here/../../target/sandbox"
mkdir -p "$out"
out=$(cd "$out" && pwd)

rm -f "$out/shop.sqlite"
sqlite3 "$out/shop.sqlite" < "$here/seed/shop.sql"

# DuckDB's Python package through uv (nothing installed), the version the
# app bundles (libduckdb-sys 1.10506 is 1.5.6) so the app reads the file;
# else DuckDB's CLI.
rm -f "$out/shop.duckdb"
if command -v uv >/dev/null; then
    uv run --quiet --no-project --with duckdb==1.5.6 python -I -c \
        'import duckdb, sys; duckdb.connect(sys.argv[1]).execute(open(sys.argv[2]).read())' \
        "$out/shop.duckdb" "$here/seed/shop.sql"
elif command -v duckdb >/dev/null; then
    duckdb "$out/shop.duckdb" < "$here/seed/shop.sql"
else
    echo "shop.duckdb stays empty: needs uv or duckdb on PATH (brew install duckdb)" >&2
fi

rm -f "$out/connections.txt"
sed "s|@SANDBOX@|$out|g" "$here/connections.toml" > "$out/connections.toml"
# No file, no connection: the blocks are apart by blank lines.
if [ ! -f "$out/shop.duckdb" ]; then
    awk 'BEGIN { RS = ""; ORS = "\n\n" } !/id = "sandbox-duckdb"/' \
        "$out/connections.toml" > "$out/connections.toml.new"
    mv "$out/connections.toml.new" "$out/connections.toml"
fi
echo "Import $out/connections.toml from the sidebar's +."
