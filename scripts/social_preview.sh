#!/bin/sh
# Renders GitHub's social preview card for the repository (the image shown
# when its link is shared), 1280x640, from scripts/social/preview.html with
# headless Chrome: the icon among the engines, the name and the tagline.
# Upload it by hand in the repository's Settings › Social preview; GitHub has
# no API for it.
#
# The landing page's link preview is the same card under its own name (make www).
#
#   scripts/social_preview.sh [OUT] [NAME]
#   (defaults target/social-preview.png, Kagi)
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
out=${1:-$root/target/social-preview.png}
name=${2:-Kagi}
chrome="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
page=$(mktemp -d)/preview.html
trap 'rm -rf "$(dirname "$page")"' EXIT
# The address is SITE_URL in www/src/lib/site.ts.
sed -e "s#@FONTS@#file://$root/crates/kagi-ui/assets/fonts#g" \
    -e "s#@ORBIT@#file://$root/scripts/social/orbit.jpg#" \
    -e "s#@NAME@#$name#" \
    -e "s#@SITE@#kagidb.com#" \
    "$root/scripts/social/preview.html" > "$page"
mkdir -p "$(dirname "$out")"
"$chrome" --headless --disable-gpu --hide-scrollbars --force-device-scale-factor=1 \
    --window-size=1280,640 --allow-file-access-from-files \
    --screenshot="$out" "file://$page" 2>/dev/null
echo "wrote $out"
