#!/bin/sh
# Checks scripts/linux-ime/fcitx5-ime-state.sh against a stand-in `fcitx5-remote` (no fcitx5 needed).
here="$(cd "$(dirname "$0")" && pwd)"
dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT
failures=0
check() { # name, state-the-stub-prints ("" = fcitx5 not running), expected
    {
        echo '#!/bin/sh'
        echo 'if [ "$1" = "--check" ]; then exit '"$([ "$2" = "down" ] && echo 1 || echo 0)"'; fi'
        echo 'echo '"$2"
    } > "$dir/fcitx5-remote"
    chmod +x "$dir/fcitx5-remote"
    got="$(PATH="$dir:$PATH" "$here/fcitx5-ime-state.sh")"
    if [ "$got" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: got $got, wanted $3"; failures=$((failures + 1)); fi
}
check "inactive is off"                              1    '{"open":false}'
check "active is unknown, not on"                    2    'null'
check "closed is unknown"                            0    'null'
check "fcitx5 not running is unknown"                down 'null'
# no fcitx5-remote at all
got="$(PATH="/nonexistent" /bin/sh "$here/fcitx5-ime-state.sh")"
if [ "$got" = "null" ]; then echo "ok   no fcitx5-remote is unknown"; else echo "FAIL no fcitx5-remote: got $got"; failures=$((failures + 1)); fi
[ "$failures" -eq 0 ] && echo "all passed" || { echo "$failures failed"; exit 1; }
