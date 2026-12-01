#!/bin/sh
# The `ime_command` of a Linux profile whose input method is fcitx5 with Mozc: prints what is KNOWN about the
# IME of the focused window as the JSON `ime_state` reads, and `null` (unknown) for what is not.
#
#   fcitx5-remote says 1 (inactive): {"open":false}. The IME is certainly off: keys type what they are.
#   fcitx5-remote says 2 (active):   fcitx5 does not show Mozc's own mode (the Eisu key made Mozc type Latin letters
#                                    while fcitx5-remote still said 2: measured), so with an unpatched Mozc this is
#                                    `null`. With the patch in this directory (mozc-publish-composition-mode.patch)
#                                    Mozc writes its mode to $XDG_RUNTIME_DIR/fcitx5-mozc-mode and this script reads it:
#                                    Hiragana and the Katakana modes are on ({"open":true}), Direct and the two ASCII
#                                    modes type letters as they are ({"open":false}), anything else is `null`.
#   fcitx5 not running, or 0:        null.
#
# With `null` the tool tells the model to type a letter and look at the result (a Japanese IME turns ka into か).
if ! command -v fcitx5-remote >/dev/null 2>&1 || ! fcitx5-remote --check >/dev/null 2>&1; then
    echo null
    exit 0
fi
case "$(fcitx5-remote 2>/dev/null)" in
    1) echo '{"open":false}' ;;
    2)
        mode="$(cat "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/fcitx5-mozc-mode" 2>/dev/null)"
        case "$mode" in
            mozc-mode-hiragana | mozc-mode-katakana_full | mozc-mode-katakana_half) echo '{"open":true}' ;;
            mozc-mode-direct | mozc-mode-alpha_half | mozc-mode-alpha_full) echo '{"open":false}' ;;
            *) echo null ;;
        esac
        ;;
    *) echo null ;;
esac
