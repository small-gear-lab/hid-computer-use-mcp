#!/usr/bin/env bash
# Checks, inside the headless Shell of run-headless.sh, that a11y-atspi gets a position for a Wayland window
# from the extension, once it is allowed (and a reason, not a guess, before):
#
#   scripts/gnome-shell-extension/run-headless.sh scripts/gnome-shell-extension/check-locate.sh
#
# The "allowed" entry is written into the throw-away configuration of that private session (the real
# ~/.config is not touched): it is a test fixture standing in for the person's click on the Shell's dialog.
# What it cannot show is that the position is *right* (that is the pointer check in a real session,
# scripts/gnome-input-check/a11y_check.py); it shows that the pieces are joined.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
bin="${A11Y_ATSPI:-$repo/target/debug/a11y-atspi}"
probe="$repo/scripts/gnome-input-check/probe_window.py"
log="$HCU_TEST_DIR/probe.log"

show() {
  python3 -u -c '
import json, sys
t = json.load(sys.stdin)
root = t["nodes"][0]
print("   root:", root["role"], repr(root["name"]))
print("   note:", (root["description"] or "(none)")[:200])
for n in t["nodes"]:
    if n["role"] in ("label", "window"):
        print("   ", n["index"], n["role"], "bounds =", n["bounds"])
'
}

echo "--- accessibility on in this private session (the settings here live in memory only)"
busctl --user set-property org.a11y.Bus /org/a11y/bus org.a11y.Status IsEnabled b true

echo "--- the test window: a GTK 4 Wayland client of the headless Shell, an ordinary 800x500 window"
PROBE_WINDOWED=800x500 GDK_BACKEND=wayland /usr/bin/python3 -u "$probe" "@0,0" "$log" 60 &
window=$!
trap 'kill "$window" 2>/dev/null || true' EXIT
for _ in $(seq 1 60); do
  grep -q '"ready"' "$log" 2>/dev/null && break
  sleep 0.5
done
cat "$log"
sleep 1

echo "--- before it is allowed: no positions, and the reason is the extension's (the dialog is open)"
"$bin" --app python3 --max-nodes 20 | show

echo "--- the allowed entry: the helper under test, by its path and the hash of the file"
python3 -u - "$bin" "$XDG_CONFIG_HOME" <<'EOF'
import hashlib, json, os, sys
exe = os.path.realpath(sys.argv[1])
sha = hashlib.sha256(open(exe, "rb").read()).hexdigest()
d = os.path.join(sys.argv[2], "hid-computer-use-mcp")
os.makedirs(d, mode=0o700, exist_ok=True)
p = os.path.join(d, "window-locator.json")
with open(p, "w") as f:
    json.dump({"version": 1, "allow": [{"exe": exe, "sha256": sha}], "list_enabled": False}, f)
os.chmod(p, 0o600)
print("   allowed", exe, sha[:16] + "...")
EOF

echo "--- a11y-atspi allow (it is allowed now, so the answer is immediate)"
"$bin" allow

echo "--- after it is allowed: the extension places the window"
"$bin" --app python3 --max-nodes 20 | show

echo "--- a hash that does not match is not allowed (the file under test is not the one allowed)"
python3 -u - "$XDG_CONFIG_HOME" <<'EOF'
import json, os, sys
p = os.path.join(sys.argv[1], "hid-computer-use-mcp", "window-locator.json")
c = json.load(open(p))
c["allow"][0]["sha256"] = "0" * 64
json.dump(c, open(p, "w"))
print("   the allowed hash is now all zeros")
EOF
"$bin" --app python3 --max-nodes 20 | show
echo "--- END"
