#!/bin/sh
# The `ime_command` of a Linux profile whose input method is fcitx5 (with Mozc): prints what is KNOWN about the
# IME of the focused window as the JSON `ime_state` reads, and `null` (unknown) for what is not.
#
#   fcitx5-remote says 1 (inactive): {"open":false}. The IME is certainly off: keys type what they are.
#   fcitx5-remote says 2 (active):   null. Mozc has modes of its own that fcitx5 does not show (the Eisu key made
#                                    Mozc type Latin letters while fcitx5-remote still said 2: measured), so
#                                    "active" can be hiragana or direct input, and "on" would be wrong too often.
#   fcitx5 not running, or 0:        null.
#
# With `null` the tool tells the model to type a letter and look at the result (a Japanese IME turns ka into か).
if ! command -v fcitx5-remote >/dev/null 2>&1 || ! fcitx5-remote --check >/dev/null 2>&1; then
    echo null
    exit 0
fi
case "$(fcitx5-remote 2>/dev/null)" in
    1) echo '{"open":false}' ;;
    *) echo null ;;
esac
