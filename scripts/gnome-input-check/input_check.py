#!/usr/bin/env python3
"""Checks input-portal on a real GNOME session with a test window on each monitor.

usage: input_check.py INPUT_PORTAL CAPTURE_PORTAL LOGDIR [CONNECTOR ...]

    INPUT_PORTAL / CAPTURE_PORTAL  the built helpers (target/release/input-portal, capture-portal)
    LOGDIR                         a writable directory for the test window's event log
    CONNECTOR ...                  only these monitors (as named by `gdctl show`); default: all

Run it from a graphical session you are sitting at: it shows a full-screen test window on each monitor in
turn (Esc closes it; it also closes itself after 45 s) and moves the pointer. The first run shows the
RemoteDesktop permission dialog: turn remote control ON and share ALL monitors. Needs the system Python
with GTK 4 (`/usr/bin/python3`, python3-gi, gir1.2-gtk-4.0).

For each monitor it opens a full-screen test window (probe_window.py), moves the pointer to three points,
clicks, double-clicks, scrolls and types, and compares what the window received with what was aimed at.

Safety rules, because the helper types and clicks for real:
 - A click is sent only after a pointer move was seen by the test window of that monitor.
 - Keys are sent only while the test window reports that it is the active (focused) window.
 - When the evidence is missing the step is skipped and said so; nothing is sent "blind".
"""
import json
import os
import select
import subprocess
import sys
import time

INPUT, CAPTURE, SP = sys.argv[1:4]
ONLY = set(sys.argv[4:])
PROBE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "probe_window.py")
LOG = os.path.join(SP, "probe.log")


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
        line = self.proc.stdout.readline()
        if not line:
            raise RuntimeError(f"{op}: the helper closed its output")
        return json.loads(line)

    def close(self):
        try:
            self.proc.stdin.close()
            self.proc.wait(timeout=5)
        except Exception:
            self.proc.kill()


class Log:
    def __init__(self, path):
        self.path = path
        open(path, "w").close()
        self.pos = 0
        self.events = []

    def poll(self):
        with open(self.path) as f:
            f.seek(self.pos)
            for line in f:
                if line.endswith("\n"):
                    self.events.append(json.loads(line))
                    self.pos += len(line)
        return self.events

    def wait(self, pred, timeout, since=0):
        end = time.time() + timeout
        while time.time() < end:
            for e in self.poll()[since:]:
                if pred(e):
                    return e
            time.sleep(0.05)
        return None

    def mark(self):
        return len(self.poll())


def main():
    say("== monitors (capture-portal, no dialog)")
    cap = Helper(CAPTURE)
    cap.req("hello", protocol=1)
    monitors = cap.req("monitors")["monitors"]
    cap.close()
    for m in monitors:
        say(f"   {m['index']} {m['name']:8} {m['rect']} scale {m['scale_factor']}")

    say("\n== starting input-portal: a RemoteDesktop permission dialog may appear now; approve it and share ALL monitors")
    helper = Helper(INPUT)
    hello = helper.req("hello", timeout=170, protocol=1)
    say(f"   hello: {json.dumps(hello)}")
    if not hello.get("ok"):
        helper.close()
        return 1

    results = []
    for m in monitors:
        if ONLY and m["name"] not in ONLY:
            continue
        results.append(check_monitor(helper, m))
    helper.close()

    say("\n== summary")
    for r in results:
        say("   " + r)
    return 0


def check_monitor(helper, m):
    name, rect = m["name"], m["rect"]
    say(f"\n== {name}: rect {rect}")
    log = Log(LOG)
    win = subprocess.Popen(["/usr/bin/python3", PROBE, name, LOG, "45"])
    problems = []
    try:
        ready = log.wait(lambda e: e["ev"] == "ready", 12)
        if not ready:
            return f"{name}: the test window did not open"
        ww, wh = ready["w"], ready["h"]
        sx, sy = rect["width"] / ww, rect["height"] / wh
        say(f"   window {ww}x{wh} logical; physical/logical = {sx:.4f} x {sy:.4f}")
        if abs(sx - sy) > 0.01:
            problems.append(f"axes scale differently ({sx:.3f} vs {sy:.3f})")

        # --- pointer: three points; the window must see each where it was aimed
        worst = 0.0
        seen_any = False
        for fx, fy in ((0.5, 0.5), (0.125, 0.125), (0.875, 0.875), (0.5, 0.5)):
            px = rect["x"] + int(rect["width"] * fx)
            py = rect["y"] + int(rect["height"] * fy)
            mark = log.mark()
            answer = helper.req("move", x=px, y=py)
            if not answer.get("ok"):
                problems.append(f"move refused: {answer}")
                continue
            e = log.wait(lambda e: e["ev"] == "motion", 3, since=mark)
            if not e:
                problems.append(f"no motion seen for ({px}, {py})")
                continue
            seen_any = True
            ex, ey = (px - rect["x"] + 0.5) / sx, (py - rect["y"] + 0.5) / sy
            dev = max(abs(e["x"] - ex), abs(e["y"] - ey))
            worst = max(worst, dev)
            say(f"   move ({px}, {py}) -> window ({e['x']}, {e['y']}); expected ({ex:.1f}, {ey:.1f}); off by {dev:.2f}")
        if worst > 2.0:
            problems.append(f"pointer lands up to {worst:.1f} logical px away from the aim")
        if not seen_any:
            return f"{name}: the pointer never reached the test window (click, scroll and keys not sent)"

        # --- click: the pointer is at the centre of the window now. A quiet second before each group, so
        # that GTK does not count it together with the one before (n_press keeps counting inside the
        # double-click time).
        for label, count, button, number in (("left", 1, "left", 1), ("double", 2, "left", 1),
                                             ("triple", 3, "left", 1), ("right", 1, "right", 3)):
            time.sleep(1.2)
            mark = log.mark()
            answer = helper.req("click", button=button, count=count)
            if not answer.get("ok"):
                problems.append(f"{label} click refused: {answer}")
                continue
            time.sleep(0.8)
            presses = [p for p in log.poll()[mark:] if p["ev"] == "press"]
            counts = [p["n"] for p in presses]
            say(f"   {label} click: the window counted presses {counts} (button {presses[0]['button'] if presses else '-'})")
            if counts != list(range(1, count + 1)) or any(p["button"] != number for p in presses):
                problems.append(f"{label} click seen as {counts}, button {[p['button'] for p in presses]}")

        # --- scroll: GTK reports positive dy for scrolling down, positive dx for right
        for label, kw, axis, sign in (("down 2", {"dy": 2}, "dy", 1), ("up 2", {"dy": -2}, "dy", -1),
                                      ("right 2", {"dx": 2}, "dx", 1), ("left 2", {"dx": -2}, "dx", -1)):
            mark = log.mark()
            # the request needs both fields; a missing one is refused, so ask for what the helper answered
            answer = helper.req("scroll", dx=kw.get("dx", 0), dy=kw.get("dy", 0))
            if not answer.get("ok"):
                problems.append(f"scroll {label} refused: {answer}")
                continue
            time.sleep(0.6)
            total = sum(e[axis] for e in log.poll()[mark:] if e["ev"] == "scroll")
            say(f"   scroll {label}: the window received {axis} total {total}")
            if total * sign <= 0:
                problems.append(f"scroll {label} came as {axis} {total}")

        # --- keys: only while the test window is the active window
        active = [e for e in log.poll() if e["ev"] == "active"]
        if not (active and active[-1]["value"]):
            problems.append("keys skipped: the test window is not the active window (nothing typed)")
        else:
            mark = log.mark()
            for op, kw in (("type", {"text": "ab"}), ("key", {"combo": "enter"}), ("key", {"combo": "ctrl+a"})):
                answer = helper.req(op, **kw)
                if not answer.get("ok"):
                    problems.append(f"{op} {kw} refused: {answer}")
            time.sleep(0.8)
            keys = [e["name"] for e in log.poll()[mark:] if e["ev"] == "key"]
            say(f"   typed 'ab', enter, ctrl+a: the window saw {keys}")
            for want in ("a", "b", "Return", "Control_L"):
                if want not in keys:
                    problems.append(f"key {want} not seen")
    finally:
        win.terminate()
        try:
            win.wait(timeout=5)
        except subprocess.TimeoutExpired:
            win.kill()
    return f"{name}: " + ("OK" if not problems else "PROBLEMS: " + "; ".join(problems))


if __name__ == "__main__":
    sys.exit(main())
