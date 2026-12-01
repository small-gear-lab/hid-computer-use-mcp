#!/usr/bin/env bash
# Checks, inside the headless Shell of run-headless.sh, what the extension does for a program that is NOT allowed
# (nobody is allowed here: nothing is written to the configuration):
#
#   scripts/gnome-shell-extension/run-headless.sh scripts/gnome-shell-extension/check-consent.sh
#
# It takes about 70 seconds: the dialog is left unanswered until it times out (a minute), which is a deny.
set -uo pipefail
D=com.small_gear_lab.WindowLocator
P=/com/small_gear_lab/WindowLocator
I=com.small_gear_lab.WindowLocator1
call() { gdbus call --session --dest "$D" --object-path "$P" --method "$I.$1" "${@:2}" 2>&1; }
config="$XDG_CONFIG_HOME/hid-computer-use-mcp"

echo "--- extension state"
gdbus call --session --dest org.gnome.Shell.Extensions --object-path /org/gnome/Shell/Extensions \
  --method org.gnome.Shell.Extensions.ListExtensions | grep -o "window-locator@small-gear-lab.com.\{0,160\}"
echo "--- Ping (anyone may)"; call Ping
echo "--- Locate by a program that is not allowed: the dialog opens, the answer is ConsentPending"; call Locate 1 "x"
echo "--- again: still pending, no second dialog"; call Locate 1 "x"
echo "--- nobody was allowed: no configuration file"; ls "$config" 2>&1
echo "--- JS errors in the Shell log so far"; grep -ci "JS ERROR\|window-locator.*failed" "$HCU_TEST_DIR/gnome-shell.log" || true
echo "--- waiting for the dialog to time out (60 s) ..."; sleep 63
echo "--- after the timeout the answer is NotAllowed, and the error names the caller"; call Locate 1 "x"
echo "--- RequestAccess now says denied at once"; call RequestAccess
echo "--- still no configuration file"; ls "$config" 2>&1
echo "--- JS errors at the end"; grep -ci "JS ERROR\|window-locator.*failed" "$HCU_TEST_DIR/gnome-shell.log" || true
echo "--- END"
