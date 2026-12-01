#!/usr/bin/env python3
"""Checks that a capture shows the monitor it was asked for, without looking at anything of the person's desktop.

usage: capture_colors.py SERVER CONFIG PROFILE

PROFILE is a profile of the server whose capture is the one to check (`capture-portal`). A full-screen window of one
solid colour is opened on every monitor (probe_color.py: red, green, blue, yellow, ...), each monitor is captured through the
server's `screenshot`, and the dominant colour and the shape (wide or tall) of every picture are compared with what
that monitor was given. The pictures are only counted and then deleted: nobody has to look at them, which matters
because a picture of a real desktop holds the person's work. Rotated monitors must come back tall.

The windows cover every monitor for a few seconds; it sends no input.
"""
import base64
import json
import os
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_client import Mcp  # noqa: E402

SERVER, CONFIG, PROFILE = sys.argv[1:4]
PROBE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "probe_color.py")
COLORS = [("FF0000", "red"), ("00FF00", "green"), ("0000FF", "blue"), ("FFFF00", "yellow"),
          ("FF00FF", "magenta"), ("00FFFF", "cyan")]
COUNT = """
import sys, json
from PIL import Image
im = Image.open(sys.argv[1]).convert('RGB'); w, h = im.size
counts = {}
for px in im.resize((64, 64)).getdata():
    key = tuple(v // 64 for v in px)
    counts[key] = counts.get(key, 0) + 1
top = max(counts, key=counts.get)
print(json.dumps({'size': [w, h], 'share': round(counts[top] / (64 * 64), 3), 'bucket': list(top)}))
"""


def main():
    mcp = Mcp(SERVER, CONFIG, PROFILE)
    err, texts = mcp.call("list_monitors")
    monitors = json.loads(texts[0])
    if len(monitors) > len(COLORS):
        raise SystemExit(f"only {len(COLORS)} colours: {len(monitors)} monitors")
    wins, results = [], []
    try:
        for m in monitors:
            hexc, name = COLORS[m["index"]]
            wins.append(subprocess.Popen(["/usr/bin/python3", PROBE, m["name"], hexc, "40"],
                                         env={**os.environ, "GDK_BACKEND": "wayland"}, stderr=subprocess.DEVNULL))
            print(f"window on {m['name']} (index {m['index']}, {m['rect']['width']}x{m['rect']['height']}): {name} #{hexc}", flush=True)
        time.sleep(4.0)
        for m in monitors:
            i = mcp.next()
            mcp.send({"jsonrpc": "2.0", "id": i, "method": "tools/call",
                      "params": {"name": "screenshot", "arguments": {"monitor": m["index"]}}})
            r = mcp.recv(i)["result"]
            image = next(c for c in r["content"] if c.get("type") == "image")
            meta = json.loads(next(c["text"] for c in r["content"] if c.get("type") == "text"))
            with tempfile.TemporaryDirectory() as d:
                path = os.path.join(d, "shot.png")
                with open(path, "wb") as f:
                    f.write(base64.b64decode(image["data"]))
                counted = json.loads(subprocess.run(["/usr/bin/python3", "-c", COUNT, path], capture_output=True, text=True).stdout)
            hexc, name = COLORS[m["index"]]
            want = [int(hexc[k:k + 2], 16) // 64 for k in (0, 2, 4)]
            colour_ok = counted["bucket"] == want and counted["share"] > 0.8
            src = meta["source"]
            shape_ok = (counted["size"][0] > counted["size"][1]) == (src["width"] > src["height"])
            results.append(colour_ok and shape_ok)
            print(f"monitor {m['index']} {m['name']:8} asked for {name:8}: picture {counted['size'][0]}x{counted['size'][1]} of source "
                  f"{src['width']}x{src['height']}, dominant colour covers {counted['share'] * 100:.0f}% -> "
                  f"{'OK' if colour_ok else 'WRONG COLOUR'}, shape {'OK' if shape_ok else 'WRONG'}", flush=True)
    finally:
        for w in wins:
            w.terminate()
        for w in wins:
            try:
                w.wait(timeout=5)
            except subprocess.TimeoutExpired:
                w.kill()
        mcp.close()
    print("every capture shows the monitor it was asked for:", all(results) and bool(results), flush=True)
    return 0 if results and all(results) else 1


if __name__ == "__main__":
    sys.exit(main())
