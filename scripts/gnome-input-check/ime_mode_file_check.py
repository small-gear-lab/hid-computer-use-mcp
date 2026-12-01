#!/usr/bin/env python3
"""Does a patched fcitx5-mozc write its composition mode, key by key? (scripts/linux-ime/mozc-publish-composition-mode.patch)

usage: ime_mode_file_check.py SERVER CONFIG PROFILE

PROFILE is a profile of the server whose input goes through `input-portal` (not the USB device, which only one program
can open at a time) and whose capture works. A full-screen test window with one text field (probe_ime.py) is put on
HDMI-1 (change MONITOR below for another machine), its field is clicked, and the IME keys are pressed in turn: after
each one the script prints what `fcitx5-remote` says and what is in $XDG_RUNTIME_DIR/fcitx5-mozc-mode. Typing `ka` in
Hiragana must give か. It touches nothing of the desktop but that window; it closes itself after 90 seconds.
"""
import os
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_client import Mcp  # noqa: E402

SERVER, CONFIG, PROFILE = sys.argv[1:4]
MONITOR = "HDMI-1"      # the connector the test window goes to
FIELD = (784, 38)       # where its text field is in a screenshot of that monitor (1568 px wide)
FILE = os.environ["XDG_RUNTIME_DIR"] + "/fcitx5-mozc-mode"
PROBE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "probe_ime.py")
LOG = tempfile.mktemp(prefix="ime-mode-check-", suffix=".log")


def mode():
    try:
        return open(FILE).read().strip()
    except OSError:
        return "(no file)"


def remote():
    return subprocess.run(["fcitx5-remote"], capture_output=True, text=True).stdout.strip()


def last_text():
    try:
        lines = [line for line in open(LOG).read().splitlines() if '"text"' in line]
        return lines[-1].split('"text": ')[1].split(', "t"')[0] if lines else "(nothing typed)"
    except OSError:
        return "(no log)"


def show(label):
    print(f"{label:34} fcitx5-remote={remote()}  mode file={mode()}", flush=True)


def main():
    monitors = {"HDMI-1": 1}.get(MONITOR, 0)
    probe = subprocess.Popen(["/usr/bin/python3", PROBE, LOG, "90"],
                             env={**os.environ, "PROBE_UI_MONITOR": MONITOR, "GDK_BACKEND": "wayland"},
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    mcp = None
    try:
        time.sleep(3)
        mcp = Mcp(SERVER, CONFIG, PROFILE)
        mcp.call("screenshot", monitor=monitors)
        show("before the click")
        mcp.call("click", x=FIELD[0], y=FIELD[1])
        time.sleep(0.8)
        show("after clicking the field")
        for key in ["zenkakuhankaku", "eisu", "katakanahiragana", "zenkakuhankaku"]:
            err, _ = mcp.call("key", combo=key)
            time.sleep(0.8)
            show(f"{key} (error={err})")
            if key == "katakanahiragana":
                mcp.call("type_text", text="ka")
                time.sleep(0.8)
                print(f"{'  typing ka, the field holds':34} {last_text()}", flush=True)
    finally:
        if mcp:
            mcp.p.terminate()
        probe.terminate()
        try:
            os.remove(LOG)
        except OSError:
            pass


main()
