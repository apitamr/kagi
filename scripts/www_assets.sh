#!/usr/bin/env bash
# Copies what the landing page shows into www/public/assets: its link
# preview card (social_preview.sh), the app icon and the logos of the engines
# Kagi connects to (the ones for a dark page, as it only has that).
set -euo pipefail
cd "$(dirname "$0")/.."

out=www/public/assets
mkdir -p "$out/engines"

scripts/social_preview.sh "$out/og.png" "Kagi DB"

for engine in postgres mysql mariadb sqlserver cockroachdb cratedb singlestore doris clickhouse duckdb sqlite turso mongo redis valkey elasticsearch opensearch trino presto s3 r2 minio kafka redpanda rabbitmq nats mqtt; do
  cp "brand/engines/$engine-dark.svg" "$out/engines/"
done

cp brand/icon/kagi.svg brand/icon/kagi-small.svg "$out/"
# From make icon's PNG: magick alone doesn't draw the SVG's gradients.
magick "brand/icon/out/kagi.iconset/icon_512x512@2x.png" -resize 180x180 "$out/apple-touch-icon.png"
# For what doesn't take the SVG: it looks for this name at the site's root.
magick "brand/icon/out/kagi.iconset/icon_16x16.png" "brand/icon/out/kagi.iconset/icon_32x32.png" \
    \( "brand/icon/out/kagi.iconset/icon_32x32@2x.png" -resize 48x48 \) www/public/favicon.ico

