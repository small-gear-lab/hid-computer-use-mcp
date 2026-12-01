#!/usr/bin/env bash
# Runs a command inside a private session with a headless GNOME Shell that has the extension in
# gnome-shell-extension/ loaded, so that the extension can be tried without touching (or logging out of) the
# real session. Nothing of the real session is used: its own session bus, a throw-away data and config
# directory, and the in-memory settings backend (the real dconf is never written).
#
#   scripts/gnome-shell-extension/run-headless.sh COMMAND [ARGS...]
#
# The command runs with the private bus address, WAYLAND_DISPLAY set to the headless Shell, and
# HCU_TEST_DIR set to the throw-away directory (XDG_CONFIG_HOME is HCU_TEST_DIR/config).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
uuid="window-locator@small-gear-lab.com"

if [ -z "${HCU_HEADLESS_INNER:-}" ]; then
  export HCU_HEADLESS_INNER=1
  exec dbus-run-session -- "$0" "$@"
fi

test_dir="$(mktemp -d)"
export HCU_TEST_DIR="$test_dir"
export XDG_DATA_HOME="$test_dir/data"
export XDG_CONFIG_HOME="$test_dir/config"
export XDG_STATE_HOME="$test_dir/state"
export GSETTINGS_BACKEND=memory
mkdir -p "$XDG_DATA_HOME/gnome-shell/extensions" "$XDG_CONFIG_HOME" "$XDG_STATE_HOME"
cp -r "$repo/gnome-shell-extension/$uuid" "$XDG_DATA_HOME/gnome-shell/extensions/$uuid"

display="hcu-test-$$"
shell_log="$test_dir/gnome-shell.log"
gnome-shell --headless --wayland --no-x11 --wayland-display="$display" --virtual-monitor 1280x720 >"$shell_log" 2>&1 &
shell_pid=$!
cleanup() { kill "$shell_pid" 2>/dev/null || true; wait "$shell_pid" 2>/dev/null || true; if [ -z "${HCU_KEEP:-}" ]; then rm -rf "$test_dir"; else echo "kept: $test_dir" >&2; fi; }
trap cleanup EXIT

for _ in $(seq 1 100); do
  busctl --user list 2>/dev/null | grep -q 'org.gnome.Shell.Extensions' && break
  kill -0 "$shell_pid" 2>/dev/null || { echo "gnome-shell exited:" >&2; sed -n '1,30p' "$shell_log" >&2; exit 1; }
  sleep 0.3
done
gdbus call --session --dest org.gnome.Shell.Extensions --object-path /org/gnome/Shell/Extensions \
  --method org.gnome.Shell.Extensions.EnableExtension "$uuid" >/dev/null
for _ in $(seq 1 50); do
  busctl --user list 2>/dev/null | grep -q 'com.small_gear_lab.WindowLocator' && break
  sleep 0.2
done
export WAYLAND_DISPLAY="$display"
"$@"
