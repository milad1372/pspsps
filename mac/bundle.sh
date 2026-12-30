#!/bin/bash
# Puts a finished program into Pspsps.app. Usage: bash mac/bundle.sh PROGRAM FOLDER
# SIGN_ID is a "Developer ID Application" identity from Apple. Without it, the app is signed for this Mac only.
set -euo pipefail
program="$1"
app="$2/Pspsps.app"
here="$(cd "$(dirname "$0")" && pwd)"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/../Cargo.toml" | head -1)"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$program" "$app/Contents/MacOS/Pspsps"
sed "s/VERSION/$version/g" "$here/Info.plist" > "$app/Contents/Info.plist"
cp "$here/Pspsps.icns" "$app/Contents/Resources/"
if [ -n "${SIGN_ID:-}" ]; then
    codesign --force --timestamp --options runtime --entitlements "$here/entitlements.plist" --sign "$SIGN_ID" "$app"
else
    codesign --force --sign - "$app"
fi
