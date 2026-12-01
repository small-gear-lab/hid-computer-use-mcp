#!/usr/bin/env bash
# Installs the Window Locator extension for the current user and says what is left to do. It does not turn the
# extension on: that is a separate, deliberate step (it lets the programs you allow ask where windows are).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
uuid="window-locator@small-gear-lab.com"
target="${XDG_DATA_HOME:-$HOME/.local/share}/gnome-shell/extensions/$uuid"

mkdir -p "$target"
cp "$repo/gnome-shell-extension/$uuid/metadata.json" "$repo/gnome-shell-extension/$uuid/extension.js" \
   "$repo/gnome-shell-extension/$uuid/policy.js" "$target/"
echo "installed: $target"
cat <<MSG

Left to do:
  1. On Wayland, GNOME Shell reads a new extension only when it starts: log out and back in once. (After that,
     a changed extension.js is read again only after another log-out: the Shell keeps the old module.)
  2. gnome-extensions enable $uuid
  3. a11y-atspi allow        (a dialog appears in the Shell: it names the program and the hash of the file;
                              Allow build, Allow path, or Deny; tick the box there if the program should also
                              list all windows, which "a11y-atspi windows" needs; "a11y-atspi allow --list"
                              ticks it beforehand)

Off again: gnome-extensions disable $uuid   (the allowed programs stay in
~/.config/hid-computer-use-mcp/window-locator.json until you remove them).
MSG
