#!/usr/bin/env bash
# Checks, inside the headless Shell of run-headless.sh, the permission to list the windows, which is a
# permission of each allowed program and not a switch of everyone:
#
#   scripts/gnome-shell-extension/run-headless.sh scripts/gnome-shell-extension/check-list.sh
#
# The entries are written into the throw-away configuration of that private session (the real ~/.config is not
# touched): fixtures standing in for the person's answers in the dialogs. Answering the dialogs themselves
# (the box, the buttons) needs a person at a real session. It takes about 70 seconds: one dialog is left
# unanswered until it times out (a minute), which is a deny.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
bin="${A11Y_ATSPI:-$repo/target/debug/a11y-atspi}"
probe="$repo/scripts/gnome-input-check/probe_window.py"
log="$HCU_TEST_DIR/probe.log"
config="$XDG_CONFIG_HOME/hid-computer-use-mcp/window-locator.json"

write_config() {  # $1 = JSON for the entry's extra fields, "" for none; $2 = text of the top-level extras
  python3 -u - "$bin" "$config" "$1" "$2" <<'PY'
import hashlib, json, os, sys
exe = os.path.realpath(sys.argv[1])
sha = hashlib.sha256(open(exe, "rb").read()).hexdigest()
entry = {"exe": exe, "sha256": sha}
if sys.argv[3]:
    entry.update(json.loads(sys.argv[3]))
doc = {"version": 1, "allow": [entry]}
if sys.argv[4]:
    doc.update(json.loads(sys.argv[4]))
os.makedirs(os.path.dirname(sys.argv[2]), mode=0o700, exist_ok=True)
with open(sys.argv[2], "w") as f:
    json.dump(doc, f)
os.chmod(sys.argv[2], 0o600)
print("   config:", json.dumps({k: v for k, v in doc.items() if k != "allow"}), "entry:", {k: (v[:8] if k == "sha256" else v) for k, v in entry.items()})
PY
}

show() {
  python3 -u -c '
import json, sys
for w in json.load(sys.stdin):
    print("   ", w["id"], "pid", w["pid"], repr(w["title"]), "class", w["class"], "path", w["path"], "bounds", w["bounds"], "focused", w["focused"])
'
}

echo "--- accessibility on in this private session"
busctl --user set-property org.a11y.Bus /org/a11y/bus org.a11y.Status IsEnabled b true

echo "--- the test window: a GTK 4 Wayland client, an ordinary 800x500 window titled by the probe"
PROBE_WINDOWED=800x500 GDK_BACKEND=wayland /usr/bin/python3 -u "$probe" "@0,0" "$log" 150 &
window=$!
trap 'kill "$window" 2>/dev/null || true' EXIT
for _ in $(seq 1 60); do grep -q '"ready"' "$log" 2>/dev/null && break; sleep 0.5; done
cat "$log"; sleep 1

echo "--- allowed for positions only (no list), and an old file's global list_enabled: true next to it"
write_config "" '{"list_enabled": true}'
echo "--- windows: the global switch of old files must not grant the listing; the question about the listing opens"
"$bin" windows; echo "   exit code $?"
echo "--- again: the same dialog, no second one"
"$bin" windows; echo "   exit code $?"
echo "--- positions still work for it (Locate is a different permission)"
"$bin" --app python3 --max-nodes 20 | python3 -c 'import json,sys; r=json.load(sys.stdin)["nodes"][0]; print("   root note:", (r["description"] or "(none)")[:120])'
echo "--- JS errors in the Shell log so far"; grep -i "JS ERROR\|window-locator.*failed" "$HCU_TEST_DIR/gnome-shell.log" || echo "   (none)"
if [ -z "${HCU_SKIP_WAIT:-}" ]; then echo "--- waiting for the dialog to time out (60 s) ..."; sleep 63; fi
echo "--- after the timeout: not allowed to list"
"$bin" windows; echo "   exit code $?"
echo "--- the configuration was not widened by any of that"
cat "$config"; echo

echo "--- allowed with the list: windows prints them (the person's tick, written as a fixture)"
write_config '{"list": true}' ""
"$bin" windows | tee "$HCU_TEST_DIR/windows.json" | show
echo "--- the raw JSON the server would read"; cat "$HCU_TEST_DIR/windows.json"
echo "--- the same, but a hash that does not match is not allowed (the file under test is not the one allowed)"
python3 -u - "$config" <<'PY'
import json, sys
c = json.load(open(sys.argv[1])); c["allow"][0]["sha256"] = "0" * 64; json.dump(c, open(sys.argv[1], "w"))
PY
"$bin" windows; echo "   exit code $?"
echo "--- JS errors at the end"; grep -i "JS ERROR\|window-locator.*failed" "$HCU_TEST_DIR/gnome-shell.log" || echo "   (none)"
echo "--- END"
