#!/bin/bash
# Builds Pspsps on this Mac or Linux computer, adds its status hooks to Claude Code, and starts it.
# On Windows, open Pspsps.exe instead.
set -euo pipefail
cd "$(dirname "$0")"

export PATH="$PATH:$HOME/.cargo/bin"
if ! command -v cargo >/dev/null 2>&1; then
    echo "Rust is needed to build the app. Install it from https://rustup.rs, then run this again."
    exit 1
fi
rust="$(rustc --version | grep -oE '[0-9]+\.[0-9]+' | head -1)"
if [ "$(printf '%s\n1.92\n' "$rust" | sort -V | head -1)" != "1.92" ]; then
    echo "This needs Rust 1.92 or later, and this computer has $rust. Run this, then try again:"
    echo "    rustup update stable"
    exit 1
fi
if [ "$(uname)" = "Darwin" ] && ! xcode-select -p >/dev/null 2>&1; then
    echo "Apple's free command line tools are needed to build the app."
    echo "Follow the window that opens now, then run this again."
    xcode-select --install || true
    exit 1
fi

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
old="$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$HOME/Applications/Pspsps.app/Contents/Info.plist" 2>/dev/null || true)"
echo "Building Pspsps $version${old:+ (this computer has $old)}. The first time, this takes a few minutes..."
cargo build --release --locked

if [ "$(uname)" != "Darwin" ]; then
    exec target/release/pspsps install
fi

app="$HOME/Applications/Pspsps.app"
data="$HOME/Library/Application Support/Pspsps"
new="$(mktemp -d)"
trap 'rm -rf "$new"' EXIT
mkdir -p "$HOME/Applications" "$data/sounds"
bash mac/bundle.sh target/release/pspsps "$new"

# Version 2 kept your own recordings inside the app.
for sound in "$app/Contents/Resources/My "*.wav; do
    if [ -f "$sound" ] && [ ! -e "$data/sounds/$(basename "$sound")" ]; then cp "$sound" "$data/sounds/"; fi
done

pkill -x Pspsps 2>/dev/null && sleep 1 || true
rm -rf "$app"
cp -R "$new/Pspsps.app" "$app"
"$app/Contents/MacOS/Pspsps" add-hooks
open "$app"
echo
echo "Pspsps $version is running. Look for the cat in your menu bar."
echo "Restart any Claude Code sessions that are already open, so they start reporting."
