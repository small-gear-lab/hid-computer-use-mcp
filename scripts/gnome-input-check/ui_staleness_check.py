#!/usr/bin/env python3
"""Checks, through the real MCP server and the real USB device, what a click by element does to the UI tree.

usage: ui_staleness_check.py SERVER CONFIG PROFILE LOGDIR

PROFILE has `hid_serial` input and `accessibility_command` (a11y-atspi). It REALLY CLICKS, through the device,
on the test window probe_ui.py (a window with an "Add item" button, which adds an item after a delay): keep your
hands off the mouse while it runs.

What it looks at (#39, "Staleness in practice"):
  1. An `element_index` from a snapshot that a later `ui_tree` replaced is refused, and the click goes nowhere.
  2. With `include_tree` on the click, the indices in the returned tree work at once.
  3. How long after the click the new item is in the tree: with the item added at once, after 300 ms and after
     1200 ms, and `settle_ms` 0, 300 and 1500: is the tree read before the UI changed?
  4. What `ui_tree` and a click with `include_tree` cost.
"""
import json
import os
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_client import Mcp  # noqa: E402

SERVER, CONFIG, PROFILE, LOGDIR = sys.argv[1:5]
PROBE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "probe_ui.py")
LOG = os.path.join(LOGDIR, "ui-staleness.log")
BACKENDS = [b for b in os.environ.get("UI_CHECK_BACKENDS", "wayland,x11").split(",") if b]


def say(msg=""):
    print(msg, flush=True)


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
        time.sleep(0.03)
    return None


def tree_of(texts):
    """The UI tree in the answer of a tool: the text part that is a JSON object with `nodes`."""
    for t in texts:
        try:
            d = json.loads(t)
        except ValueError:
            continue
        if isinstance(d, dict) and isinstance(d.get("ui_tree"), dict):
            d = d["ui_tree"]  # what an action's include_tree wraps it in
        if isinstance(d, dict) and "nodes" in d:
            return d
    return None


def find(tree, name):
    return next((n for n in tree["nodes"] if (n.get("name") or "") == name), None)


class Window:
    def __init__(self, backend, delay):
        if os.path.exists(LOG):
            os.remove(LOG)
        env = {**os.environ, "GDK_BACKEND": backend, "PROBE_UI_DELAY_MS": str(delay)}
        if backend == "wayland":
            # a window a script opens does not get the focus and may be put behind the focused one (the click
            # would then go to another window); a full-screen one is in front
            env["PROBE_UI_FULLSCREEN"] = "1"
        self.p = subprocess.Popen(["/usr/bin/python3", PROBE, LOG, "60"], env=env, stderr=subprocess.DEVNULL)
        if not wait_for(lambda e: e["ev"] == "ready", 12):
            raise SystemExit("the test window did not open")
        time.sleep(1.0)  # let AT-SPI see it

    def close(self):
        self.p.terminate()
        try:
            self.p.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.p.kill()


def read_tree(mcp):
    started = time.time()
    error, texts = mcp.call("ui_tree", app="ui probe", max_nodes=60)
    took = time.time() - started
    tree = None if error else tree_of(texts)
    if tree is None:
        raise SystemExit(f"ui_tree failed: {texts}")
    return tree, took


def in_front(tree):
    """Whether the window of the tree says it is active: only then is a click on it a click on it."""
    return "active" in (tree["nodes"][0].get("states") or [])


def case_staleness(mcp, backend):
    say(f"\n== {backend}: an index from a replaced snapshot")
    window = Window(backend, 0)
    try:
        s1, took = read_tree(mcp)
        say(f"   ui_tree took {took:.2f} s; snapshot {s1['snapshot_id']}")
        add = find(s1, "Add item")
        if add is None:
            return f"{backend} staleness: no 'Add item' in the tree"
        if not in_front(s1):
            return f"{backend} staleness: NOT TESTED: the test window is not the active one, so no click was sent"
        s2, _ = read_tree(mcp)  # replaces the snapshot of the first one
        say(f"   a second ui_tree: snapshot {s2['snapshot_id']}")
        mark = len(events())
        error, texts = mcp.call("click", element_index=add["index"], snapshot_id=s1["snapshot_id"])
        refused = error and not wait_for(lambda e: e["ev"] == "add", 1.0, since=mark)
        say(f"   click with the old snapshot_id: {'refused' if error else 'SENT'}: {texts[0][:160] if texts else ''}")
        if not refused:
            return f"{backend} staleness: WRONG: the old index was not refused"
        error, texts = mcp.call("click", element_index=find(s2, "Add item")["index"], snapshot_id=s2["snapshot_id"])
        sent = not error and wait_for(lambda e: e["ev"] == "add", 3.0, since=mark)
        say(f"   click with the new snapshot_id: {'sent, the window saw it' if sent else 'NOT SEEN'}")
        return f"{backend} staleness: " + ("OK (old refused, new works)" if sent else "WRONG: the new index did not work")
    finally:
        window.close()


def case_settle(mcp, backend, delay, settle):
    window = Window(backend, delay)
    try:
        s1, _ = read_tree(mcp)
        add = find(s1, "Add item")
        if add is None:
            return f"{backend} delay {delay} settle {settle}: no 'Add item' in the tree"
        if not in_front(s1):
            return f"{backend} delay {delay} settle {settle}: NOT TESTED: the test window is not the active one, so no click was sent"
        mark = len(events())
        started = time.time()
        error, texts = mcp.call("click", element_index=add["index"], snapshot_id=s1["snapshot_id"],
                                include_tree=True, settle_ms=settle, tree_max_nodes=60)
        took = time.time() - started
        tree = tree_of(texts)
        if error or tree is None:
            return f"{backend} delay {delay} settle {settle}: the click or its tree failed: {texts}"
        present = find(tree, "Item 1") is not None
        said = wait_for(lambda e: e["ev"] == "added", 3.0, since=mark) is not None
        say(f"   delay {delay:>4} ms, settle_ms {settle:>4}: click+tree took {took:.2f} s; the item {'IS' if present else 'is NOT'} in the returned tree (it was added: {said})")
        if not said and delay == 0:
            say(f"      what the window received since the click: {[(e['ev'], e.get('x'), e.get('y')) for e in events()[mark:]]}")
        result = f"{backend} delay {delay} settle {settle}: item in the tree = {present}"
        if present:
            # the indices of the returned tree work at once, without another ui_tree
            item = find(tree, "Item 1")
            mark2 = len(events())
            error, texts = mcp.call("click", element_index=item["index"], snapshot_id=tree["snapshot_id"])
            seen = not error and wait_for(lambda e: e["ev"] == "item", 3.0, since=mark2)
            say(f"      the new index from that tree: {'clicked, the window saw it' if seen else 'FAILED: ' + str(texts)[:160]}")
            result += f"; new index works = {bool(seen)}"
        return result
    finally:
        window.close()


def main():
    mcp = Mcp(SERVER, CONFIG, PROFILE)
    results = []
    for backend in BACKENDS:
        results.append(case_staleness(mcp, backend))
        say(f"\n== {backend}: is the UI changed yet when the tree is read after the click?")
        for delay, settle in ((0, 0), (0, 50), (0, 100), (0, 200), (0, 400), (300, 0), (300, 600), (1200, 0), (1200, 1500)):
            results.append(case_settle(mcp, backend, delay, settle))
    mcp.close()
    say("\n== summary")
    for r in results:
        say("   " + r)
    return 0 if all("WRONG" not in r and "failed" not in r and "NOT TESTED" not in r for r in results) else 1


if __name__ == "__main__":
    sys.exit(main())
