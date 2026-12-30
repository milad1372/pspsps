#!/bin/bash
# Checks that Pspsps works: shows each colour, then writes a report to check.log.
# It changes nothing: the pretend session it creates is removed at the end.
cd "$(dirname "$0")" || exit 1
if [ "$(uname)" = "Darwin" ]; then
    binary="$HOME/Applications/Pspsps.app/Contents/MacOS/Pspsps"
    data="$HOME/Library/Application Support/Pspsps"
    login="$HOME/Library/LaunchAgents/local.pspsps.plist"
    system="macOS $(sw_vers -productVersion)"
    running() { pgrep -x Pspsps >/dev/null; }
else
    binary="$HOME/.local/bin/pspsps"
    data="${XDG_DATA_HOME:-$HOME/.local/share}/pspsps"
    login="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/pspsps.desktop"
    system="$(uname -sr)"
    running() { pgrep -x pspsps >/dev/null; }
fi
# The cat stays quiet about a session whose window is in front, so the pretend one must not belong to this terminal.
apart() {
    if [ "$(uname)" = "Darwin" ]; then env -u __CFBundleIdentifier -u TERM_PROGRAM "$@"; else setsid -f "$@"; fi
}
python="$(command -v python3)"
log="check.log"
send() {
    printf '{"session_id":"pspsps-check","cwd":"/tmp/Pspsps test","hook_event_name":"%s","permission_mode":"default","tool_name":"%s","reason":"%s"}' "$1" "$2" "$3" \
        | apart "$binary" pspsps-hook
}
status() {
    "$python" - "$data/sessions" <<'PY'
import glob, json, sys, time
rows = []
for path in glob.glob(sys.argv[1] + "/*.json"):
    s = json.load(open(path))
    if not s["ended"]:
        state = "needs you" if s["needs"] else s["base"]
        rows.append(f'  {s["machine"] or "here"} | {s["project"]} | {state} | {s["app"] or "app unknown"} | {int(time.time() - s["updated"])}s ago')
print("\n".join(sorted(rows)) or "  none")
PY
}
{
    echo "Pspsps check, $(date)"
    echo "$system, Claude Code $(claude --version 2>/dev/null || echo 'not found in Terminal')"
    if [ -x "$binary" ]; then echo "Installed: yes"; else echo "Installed: NO"; fi
    if running; then echo "Running: yes"; else echo "Running: NO"; fi
    if [ -f "$login" ]; then echo "Starts at login: yes"; else echo "Starts at login: no"; fi
    echo "Crash reports: $(ls "$HOME/Library/Logs/DiagnosticReports" 2>/dev/null | grep -ci '^pspsps')"
    "$python" - <<'PY'
import json, os
path = os.path.join(os.environ.get("CLAUDE_CONFIG_DIR") or os.path.expanduser("~/.claude"), "settings.json")
settings = json.load(open(path))
events = [e for e, groups in settings.get("hooks", {}).items() if "pspsps-hook" in json.dumps(groups)]
print(f"Hooks: {len(events)} of 15")
print("All hooks disabled:", "YES" if settings.get("disableAllHooks") else "no")
PY
    echo "Real sessions seen so far:"
    status
} > "$log" 2>&1

echo "Watch the cat in the menu bar or taskbar."
echo "1. Orange, pulsing";       send UserPromptSubmit;       { echo "Test working:"; status; } >> "$log" 2>&1; sleep 5
echo "2. Red, with a pspsps";     send PermissionRequest Bash; { echo "Test needs you:"; status; } >> "$log" 2>&1; sleep 5
echo "3. Green, with a purr";                 send Stop;                   { echo "Test done:"; status; } >> "$log" 2>&1; sleep 5
send SessionEnd "" prompt_input_exit
echo "4. Back to how it was"
echo
read -r -p "Did you see all the colours? Type y or n, or say what was wrong: " answer
read -r -p "Did you hear both sounds? Type y or n: " heard
{ echo "Place in the menu bar: $(cat "$data/place.txt" 2>/dev/null || echo unknown)"; echo "Saw the colours: $answer"; echo "Heard the sounds: $heard"; running && echo "Still running: yes" || echo "Still running: NO"; } >> "$log"
echo "Thanks. The report is in $PWD/$log"
