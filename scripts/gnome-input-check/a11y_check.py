#!/usr/bin/env python3
"""Checks that a11y-atspi puts an element where it really is on the desktop (GNOME, with the test window).

usage: a11y_check.py A11Y_ATSPI INPUT_PORTAL CAPTURE_PORTAL LOGDIR [--shell]

--shell  the GNOME Shell extension window-locator is running and allows A11Y_ATSPI (see
         scripts/gnome-shell-extension/install.sh): a Wayland window is then expected to come back WITH a
         position, which is checked with the pointer like an X11 one. Without it, a Wayland window must come
         back with no position.

For each kind of window (Wayland or X11 through XWayland; full screen or an ordinary window) it opens the test
window (probe_window.py), reads its tree with a11y-atspi, and, when the label has a position, moves the pointer to
the middle of the label through input-portal and compares where the *window itself* says the pointer arrived
with the middle of the window. A position that is wrong shows up as a distance. A Wayland window must come back
with no position at all (nothing tells where it is), which is the safe answer, and nothing is moved for it
(unless --shell: then it is checked like the X11 ones).

It only moves the pointer: no click, no key. The first run of input-portal may show the RemoteDesktop dialog.
"""
import json
import os
import select
import subprocess
import sys
import time

A11Y, INPUT, CAPTURE, LOGDIR = sys.argv[1:5]
SHELL = "--shell" in sys.argv[5:]
PROBE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "probe_window.py")
LOG = os.path.join(LOGDIR, "a11y-check.log")


def say(msg=""):
    print(msg, flush=True)


class Helper:
    def __init__(self, path):
        self.proc = subprocess.Popen([path], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.n = 0

    def req(self, op, timeout=15, **kw):
        self.n += 1
        kw.update(op=op, id=self.n)
        self.proc.stdin.write((json.dumps(kw) + "\n").encode())
        self.proc.stdin.flush()
        ready, _, _ = select.select([self.proc.stdout], [], [], timeout)
        if not ready:
            raise TimeoutError(f"{op}: no answer in {timeout}s")
        return json.loads(self.proc.stdout.readline())

    def close(self):
        try:
            self.proc.stdin.close()
            self.proc.wait(timeout=5)
        except Exception:
            self.proc.kill()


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


def run_case(name, env, monitor, expect_position, helper):
    say(f"\n== {name}")
    if os.path.exists(LOG):
        os.remove(LOG)
    window = subprocess.Popen(["/usr/bin/python3", PROBE, monitor, LOG, "40"], env={**os.environ, **env})
    try:
        ready = wait_for(lambda e: e["ev"] == "ready", 12)
        if not ready:
            return f"{name}: the test window did not open"
        ww, wh = ready["w"], ready["h"]
        time.sleep(0.7)  # let AT-SPI see the window
        done = subprocess.run([A11Y, "--app", "python3", "--max-nodes", "20"], capture_output=True, text=True)
        if done.returncode != 0:
            return f"{name}: a11y-atspi failed: {done.stderr.strip()}"
        tree = json.loads(done.stdout)
        label = next((n for n in tree["nodes"] if n["role"] == "label"), None)
        root = tree["nodes"][0]
        say(f"   window content {ww}x{wh}; the root says: {(root['description'] or '(no note)')[:90]}")
        if not label:
            return f"{name}: no label in the tree"
        bounds = label["bounds"]
        say(f"   label bounds: {bounds}")
        if not expect_position:
            return f"{name}: " + ("OK (no position, as it must be)" if bounds is None else f"WRONG: a position was given for a window nothing can place: {bounds}")
        if bounds is None:
            return f"{name}: PROBLEM: no position for a window that should have one"
        cx, cy = bounds["x"] + bounds["width"] // 2, bounds["y"] + bounds["height"] // 2
        mark = len(events())
        answer = helper.req("move", x=cx, y=cy)
        if not answer.get("ok"):
            return f"{name}: move refused: {answer}"
        motion = wait_for(lambda e: e["ev"] == "motion", 3, since=mark)
        if not motion:
            return f"{name}: WRONG: the pointer sent to ({cx}, {cy}) never reached the test window"
        dx, dy = motion["x"] - ww / 2, motion["y"] - wh / 2
        say(f"   pointer sent to desktop ({cx}, {cy}); the window saw ({motion['x']}, {motion['y']}); the middle of its content is ({ww/2}, {wh/2}); off by ({dx:+.1f}, {dy:+.1f})")
        return f"{name}: " + ("OK" if max(abs(dx), abs(dy)) <= 3 else f"WRONG by ({dx:+.1f}, {dy:+.1f}) px")
    finally:
        window.terminate()
        try:
            window.wait(timeout=5)
        except subprocess.TimeoutExpired:
            window.kill()


def main():
    cap = Helper(CAPTURE)
    cap.req("hello", protocol=1)
    monitors = cap.req("monitors")["monitors"]
    cap.close()
    # the window goes on the monitor with the largest area that is not rotated: any will do
    target = next(m for m in monitors if m["rect"]["width"] > m["rect"]["height"])
    at = f"@{target['rect']['x']},{target['rect']['y']}"
    say(f"test windows on {target['name']} (desktop {target['rect']})")

    helper = Helper(INPUT)
    hello = helper.req("hello", timeout=170, protocol=1)
    say(f"input-portal: ok={hello.get('ok')}")

    results = []
    for name, env, monitor, expect in (
        ("x11 full screen", {"GDK_BACKEND": "x11"}, at, True),
        ("x11 ordinary window", {"GDK_BACKEND": "x11", "PROBE_WINDOWED": "800x500"}, at, True),
        ("wayland full screen", {"GDK_BACKEND": "wayland"}, target["name"], SHELL),
        ("wayland ordinary window", {"GDK_BACKEND": "wayland", "PROBE_WINDOWED": "800x500"}, target["name"], SHELL),
    ):
        results.append(run_case(name, env, monitor, expect, helper))
        time.sleep(1.0)
    helper.close()
    say("\n== summary")
    for r in results:
        say("   " + r)
    return 0 if all(": OK" in r for r in results) else 1


if __name__ == "__main__":
    sys.exit(main())
