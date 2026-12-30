#!/bin/bash
# Draws window.tiff from window.html. Needs Chrome, or CHROME=<another Chromium>. Run it after a change to window.html.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
chrome="${CHROME:-/Applications/Google Chrome.app/Contents/MacOS/Google Chrome}"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT

for scale in 1 2; do
  "$chrome" --headless --user-data-dir="$stage/profile" --use-angle=metal --enable-gpu --hide-scrollbars --window-size=760,540 \
    --force-device-scale-factor=$scale --virtual-time-budget=2000 --screenshot="$stage/$scale.png" "file://$here/window.html"
  sips -s format tiff -s formatOptions lzw -s dpiWidth $((72 * scale)) -s dpiHeight $((72 * scale)) "$stage/$scale.png" --out "$stage/$scale.tiff" >/dev/null
done
tiffutil -cat "$stage/1.tiff" "$stage/2.tiff" -out "$here/window.tiff"
