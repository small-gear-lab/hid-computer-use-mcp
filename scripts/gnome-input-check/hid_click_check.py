#!/usr/bin/env python3
"""Checks the whole chain on a GNOME desktop: ui_tree -> click by element_index -> desktop pixels -> the USB HID
device -> the click that the test window receives (the Linux counterpart of #39).

usage: hid_click_check.py SERVER CONFIG PROFILE LOGDIR [STOP_FILE]

SERVER   the hid-computer-use-mcp binary
CONFIG   a config file whose PROFILE has input backend `hid_serial`, a capture that can list the monitors, and
         `accessibility_command` naming a11y-atspi (allowed to ask the Shell extension: see docs/setup.md)
LOGDIR   where the test window writes its log
STOP_FILE  the `stop_file` of the profile: when given, one more case creates it before the click and the click must
         be refused, with nothing arriving at the test window (removed again afterwards)

For each kind of window (X11 through XWayland or Wayland; full screen or an ordinary window) it opens the test
window (probe_window.py) on the primary monitor (or the one named in HID_CHECK_MONITOR, e.g. `eDP-1`; a monitor the
profile's `hid_space` cannot reach must be refused, which this reports as a problem; HID_CHECK_ONLY=wayland or x11
runs only those cases), reads the UI tree
through the server's `ui_tree`, clicks the label by `element_index` + `snapshot_id`, and compares where the
window itself says the click arrived with the middle of the window. A window the helper cannot place must make
`click` refuse, not click somewhere else.

IT REALLY CLICKS, through the device, on the desktop you are looking at: only the test window is under the
pointer (it covers the primary monitor, or is an 800x500 window the label of which is clicked), and the stop file
of the profile stops it. Do not touch the mouse while it runs.
"""
import json
import os
import subprocess
import sys
import time

SERVER, CONFIG, PROFILE, LOGDIR = sys.argv[1:5]
STOP_FILE = sys.argv[5] if len(sys.argv) > 5 else None
PROBE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "probe_window.py")
LOG = os.path.join(LOGDIR, "hid-click-check.log")


def say(msg=""):
    print(msg, flush=True)


class Mcp:
    def __init__(self):
        self.p = subprocess.Popen([SERVER, "--config", CONFIG, "--profile", PROFILE], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=sys.stderr, text=True)
        self.n = 0
        self.send({"jsonrpc": "2.0", "id": self.next(), "method": "initialize", "params": {
            "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "hid-click-check", "version": "0"}}})
        self.recv(self.n)
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def next(self):
        self.n += 1
        return self.n

    def send(self, m):
        self.p.stdin.write(json.dumps(m) + "\n")
        self.p.stdin.flush()

    def recv(self, i):
        while True:
            line = self.p.stdout.readline()
            if not line:
                raise SystemExit("the server closed")
            m = json.loads(line)
            if m.get("id") == i:
                return m

    def call(self, name, **args):
        i = self.next()
        self.send({"jsonrpc": "2.0", "id": i, "method": "tools/call", "params": {"name": name, "arguments": args}})
        r = self.recv(i)["result"]
        texts = [c["text"] for c in r.get("content", []) if c.get("type") == "text"]
        return bool(r.get("isError")), "\n".join(texts)

    def close(self):
        try:
            self.p.stdin.close()
            self.p.wait(timeout=5)
        except Exception:
            self.p.kill()


def events():
    out = []
    if os.path.exists(LOG):
        for line in open(LOG):
            if line.endswith("\n"):
                out.append(json.loads(line))
    return out


def wait_for(pred, timeout, since=0):
    end = time.time() + timeout
    while time.time() < end:
        for e in events()[since:]:
            if pred(e):
                return e
        time.sleep(0.05)
    return None


def x11_geometry():
    """What the X server says about the test window (X11 cases only), for finding out why a position is off."""
    try:
        tree = subprocess.run(["xwininfo", "-root", "-tree"], capture_output=True, text=True, timeout=5).stdout
    except Exception:
        return
    for line in tree.splitlines():
        if "probe window" in line:
            say("   x11: " + " ".join(line.split()))
            win = line.split()[0]
            props = subprocess.run(["xprop", "-id", win, "_GTK_FRAME_EXTENTS", "_NET_FRAME_EXTENTS"],
                                   capture_output=True, text=True, timeout=5).stdout
            say("        " + props.strip().replace("\n", "; "))


def run_case(name, env, monitor, mcp, expect_click, stop=False):
    say(f"\n== {name}")
    if os.path.exists(LOG):
        os.remove(LOG)
    window = subprocess.Popen(["/usr/bin/python3", PROBE, monitor, LOG, "60"], env={**os.environ, **env})
    try:
        ready = wait_for(lambda e: e["ev"] == "ready", 12)
        if not ready:
            return f"{name}: the test window did not open"
        ww, wh = ready["w"], ready["h"]
        time.sleep(1.0)  # let AT-SPI see the window
        started = time.time()
        error, text = mcp.call("ui_tree", app="python3", role="label", max_nodes=20)
        say(f"   ui_tree took {time.time() - started:.2f} s")
        if error:
            return f"{name}: ui_tree failed: {text}"
        tree = json.loads(text)
        label = next((n for n in tree["nodes"] if n["role"] == "label"), None)
        if label is None:
            return f"{name}: no label in the tree: {text[:200]}"
        say(f"   window content {ww}x{wh}; label {label['index']} bounds {label.get('bounds')}")
        if env.get("GDK_BACKEND") == "x11":
            x11_geometry()
        mark = len(events())
        if stop:
            open(STOP_FILE, "w").close()
        started = time.time()
        error, answer = mcp.call("click", element_index=label["index"], snapshot_id=tree["snapshot_id"])
        say(f"   click took {time.time() - started:.2f} s; {'refused' if error else 'sent'}: {answer[:200]}")
        if not expect_click:
            clicked = wait_for(lambda e: e["ev"] == "press", 2, since=mark)
            if error and not clicked:
                return f"{name}: OK (refused, nothing clicked)"
            return f"{name}: WRONG: a window nothing could place was {'clicked' if clicked else 'not refused'}"
        if error:
            return f"{name}: PROBLEM: the click was refused: {answer[:200]}"
        press = wait_for(lambda e: e["ev"] == "press", 3, since=mark)
        if not press:
            return f"{name}: WRONG: the click never reached the test window"
        dx, dy = press["x"] - ww / 2, press["y"] - wh / 2
        say(f"   the window saw the press at ({press['x']}, {press['y']}); the middle of its content is ({ww/2}, {wh/2}); off by ({dx:+.1f}, {dy:+.1f})")
        return f"{name}: " + ("OK" if max(abs(dx), abs(dy)) <= 3 else f"WRONG by ({dx:+.1f}, {dy:+.1f}) px")
    finally:
        if stop and os.path.exists(STOP_FILE):
            os.remove(STOP_FILE)
        window.terminate()
        try:
            window.wait(timeout=5)
        except subprocess.TimeoutExpired:
            window.kill()


def main():
    mcp = Mcp()
    error, text = mcp.call("list_monitors")
    if error:
        raise SystemExit(f"list_monitors: {text}")
    monitors = json.loads(text)
    wanted = os.environ.get("HID_CHECK_MONITOR")
    primary = next(m for m in monitors if (m["name"] == wanted if wanted else m.get("primary")))
    rect = primary["rect"]
    say(f"test windows on the {'monitor' if wanted else 'primary monitor'} {primary.get('name')} ({rect}, scale {primary.get('scale_factor')})")
    # the test window picks its monitor by the monitor's logical position (what GDK reports on X11 and on
    # Wayland); desktop pixels are the logical layout times the largest scale, so divide it out again
    largest = max(m.get("scale_factor") or 1.0 for m in monitors)
    at = f"@{round(rect['x'] / largest)},{round(rect['y'] / largest)}"
    name = primary.get("name")
    only = os.environ.get("HID_CHECK_ONLY")
    results = []
    for case, env, monitor, expect in (
        ("x11 full screen", {"GDK_BACKEND": "x11"}, at, True),
        ("x11 ordinary window", {"GDK_BACKEND": "x11", "PROBE_WINDOWED": "800x500"}, at, True),
        ("wayland full screen", {"GDK_BACKEND": "wayland"}, name, True),
        ("wayland ordinary window", {"GDK_BACKEND": "wayland", "PROBE_WINDOWED": "800x500"}, name, True),
    ):
        if only and not case.startswith(only):
            continue
        results.append(run_case(case, env, monitor, mcp, expect))
        if ": OK" not in results[-1]:
            # a click that went somewhere else would go to somewhere else again: stop before the next one
            say("\nstopping at the first case that is not OK, so that no more clicks are sent")
            break
        time.sleep(1.0)
    if STOP_FILE and all(": OK" in r for r in results):
        results.append(run_case("x11 ordinary window, stop file present", {"GDK_BACKEND": "x11", "PROBE_WINDOWED": "800x500"},
                                at, mcp, False, stop=True))
    mcp.close()
    say("\n== summary")
    for r in results:
        say("   " + r)
    return 0 if all(": OK" in r for r in results) else 1


if __name__ == "__main__":
    sys.exit(main())
