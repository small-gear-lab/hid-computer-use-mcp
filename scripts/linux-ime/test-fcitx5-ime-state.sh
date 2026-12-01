#!/bin/sh
# Checks scripts/linux-ime/fcitx5-ime-state.sh against a stand-in `fcitx5-remote` and a stand-in mode file (no fcitx5 needed).
here="$(cd "$(dirname "$0")" && pwd)"
dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT
mkdir "$dir/run"
failures=0
check() { # name, state-the-stub-prints ("down" = fcitx5 not running), expected, mode-file-content (optional; none = no file)
    {
        echo '#!/bin/sh'
        echo 'if [ "$1" = "--check" ]; then exit '"$([ "$2" = "down" ] && echo 1 || echo 0)"'; fi'
        echo 'echo '"$2"
    } > "$dir/fcitx5-remote"
    chmod +x "$dir/fcitx5-remote"
    rm -f "$dir/run/fcitx5-mozc-mode"
    [ -n "$4" ] && echo "$4" > "$dir/run/fcitx5-mozc-mode"
    got="$(XDG_RUNTIME_DIR="$dir/run" PATH="$dir:$PATH" "$here/fcitx5-ime-state.sh")"
    if [ "$got" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: got $got, wanted $3"; failures=$((failures + 1)); fi
}
check "inactive is off"                              1    '{"open":false}'
check "inactive is off whatever the mode file says"  1    '{"open":false}' mozc-mode-hiragana
check "active without a mode file is unknown"        2    'null'
check "active in Hiragana is on"                     2    '{"open":true}'  mozc-mode-hiragana
check "active in full Katakana is on"                2    '{"open":true}'  mozc-mode-katakana_full
check "active in half Katakana is on"                2    '{"open":true}'  mozc-mode-katakana_half
check "active in Direct is off"                      2    '{"open":false}' mozc-mode-direct
check "active in half ASCII (Eisu) is off"           2    '{"open":false}' mozc-mode-alpha_half
check "active in full ASCII is off"                  2    '{"open":false}' mozc-mode-alpha_full
check "active with a mode it does not know is unknown" 2  'null'           mozc-mode-something-new
check "closed is unknown"                            0    'null'
check "fcitx5 not running is unknown"                down 'null'           mozc-mode-hiragana
# no fcitx5-remote at all
got="$(PATH="/nonexistent" /bin/sh "$here/fcitx5-ime-state.sh")"
if [ "$got" = "null" ]; then echo "ok   no fcitx5-remote is unknown"; else echo "FAIL no fcitx5-remote: got $got"; failures=$((failures + 1)); fi
[ "$failures" -eq 0 ] && echo "all passed" || { echo "$failures failed"; exit 1; }
