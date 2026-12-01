#!/usr/bin/env python3
"""Times `screenshot` of every monitor, a few rounds, and checks each picture's size against the monitor's.

usage: capture_timing.py SERVER CONFIG PROFILE [ROUNDS]

Each line is printed as soon as it is measured. The pictures are only measured (PNG header) and not kept, so nobody
has to look at them. With `capture-portal --screencast` the first round of a monitor whose picture does not change is
the Screenshot portal's time (no frame has come yet) and later rounds are the resident frame's.
"""
import base64
import json
import os
import struct
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_client import Mcp  # noqa: E402

SERVER, CONFIG, PROFILE = sys.argv[1:4]
ROUNDS = int(sys.argv[4]) if len(sys.argv) > 4 else 3


def main():
    mcp = Mcp(SERVER, CONFIG, PROFILE)
    err, texts = mcp.call("list_monitors")
    monitors = json.loads(texts[0])
    for rnd in range(1, ROUNDS + 1):
        for m in monitors:
            i = mcp.next()
            started = time.monotonic()
            mcp.send({"jsonrpc": "2.0", "id": i, "method": "tools/call",
                      "params": {"name": "screenshot", "arguments": {"monitor": m["index"]}}})
            r = mcp.recv(i)["result"]
            took = time.monotonic() - started
            size = None
            for c in r.get("content", []):
                if c.get("type") == "image":
                    data = base64.b64decode(c["data"])
                    size = struct.unpack(">II", data[16:24]) if data[1:4] == b"PNG" else None
            print(f"round {rnd} {m['name']:9} {took:6.2f} s  picture {size}  monitor {m['rect']['width']}x{m['rect']['height']}"
                  f"{'  ERROR' if r.get('isError') else ''}", flush=True)


main()
