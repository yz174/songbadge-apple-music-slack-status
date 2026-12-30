#!/bin/bash
# Packs the app that bundle.sh built.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT

codesign --verify --strict "$here/SongBadge.app"
cp -R "$here/SongBadge.app" "$stage/SongBadge.app"
ln -s /Applications "$stage/Applications"
# The window's picture is inside the app, because a folder for it would show up on Macs that show hidden files.
# dmg/DS_Store finds the app, Applications, the picture and the volume by name.
cp "$here/dmg/DS_Store" "$stage/.DS_Store"
hdiutil create -volname SongBadge -srcfolder "$stage" -format UDZO -ov "$here/SongBadge.dmg"

rm -f "$here/Slack-emoji.zip"
cp -R "$here/emoji" "$stage/Slack emoji"
(cd "$stage" && zip -qrX "$here/Slack-emoji.zip" "Slack emoji" -x '*/.*')
