#!/bin/bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
id="app.songbadge"
app="$here/SongBadge.app"

# Without this the app holds the path of your home folder.
export RUSTFLAGS="--remap-path-prefix=$HOME=/home"
cargo build --release --manifest-path "$here/Cargo.toml"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$here/target/release/songbadge" "$app/Contents/MacOS/songbadge"
cp "$here/app/Info.plist" "$app/Contents/Info.plist"
cp "$here/app/assets/AppIcon.icns" "$app/Contents/Resources/AppIcon.icns"
cp -R "$here/app/welcome" "$app/Contents/Resources/welcome"
mkdir "$app/Contents/Resources/assets"
cp "$here/app/assets/applemusic.png" "$here/app/assets/spotify.png" "$app/Contents/Resources/assets/"
cp "$here/dmg/window.tiff" "$app/Contents/Resources/window.tiff"

# macOS ties the permissions to the certificate. Without one, every build has to be allowed again.
identity="$(security find-identity -p codesigning | awk '/"SongBadge"/ { id = $2 } END { print id }')"
codesign --force --sign "${identity:--}" --options runtime --entitlements "$here/app/entitlements.plist" --identifier "$id" "$app"

echo "$app"
