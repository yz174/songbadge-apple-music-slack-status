#!/bin/bash
# Packs the app that bundle.sh built.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT

codesign --verify --strict "$here/SongBadge.app"
cp -R "$here/SongBadge.app" "$stage/SongBadge.app"
cp -R "$here/emoji" "$stage/Slack emoji"
ln -s /Applications "$stage/Applications"
hdiutil create -volname SongBadge -srcfolder "$stage" -format UDZO -ov "$here/SongBadge.dmg"
