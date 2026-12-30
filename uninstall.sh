#!/bin/bash
# Removes Pspsps and only its own hooks. Your other Claude Code settings stay as they are.
set -euo pipefail
if [ "$(uname)" != "Darwin" ]; then exec "$HOME/.local/bin/pspsps" uninstall; fi
app="$HOME/Applications/Pspsps.app"
"$app/Contents/MacOS/Pspsps" remove-hooks
pkill -x Pspsps 2>/dev/null || true
rm -rf "$app" "$HOME/Library/Application Support/Pspsps"
rm -f "$HOME/Library/LaunchAgents/local.pspsps.plist"
defaults delete local.pspsps >/dev/null 2>&1 || true
echo "Pspsps was removed."
