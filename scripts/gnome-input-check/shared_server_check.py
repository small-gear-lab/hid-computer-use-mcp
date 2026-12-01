#!/usr/bin/env python3
"""Several clients on one resident server (issue #80): two `--connect` relays talk to a server started with `--serve`.

usage: shared_server_check.py SERVER ENDPOINT

Start the server first: `hid-computer-use-mcp --serve --endpoint ENDPOINT --config CONFIG --profile PROFILE`. Two relays
are started at the same time, each is initialised like a client would, and each lists the monitors and takes a
screenshot of every monitor (only the size of the picture is looked at). Then the first relay is closed and the second
must keep working. Each line is printed when it is known.
"""
import base64
import json
import struct
import subprocess
import sys
import time

SERVER, ENDPOINT = sys.argv[1:3]


class Client:
    def __init__(self, name):
        self.name = name
        self.p = subprocess.Popen([SERVER, "--connect", "--endpoint", ENDPOINT], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=sys.stderr, text=True)
        self.n = 0
        self.request("initialize", {"protocolVersion": "2025-03-26", "capabilities": {},
                                    "clientInfo": {"name": name, "version": "0"}})
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def send(self, message):
        self.p.stdin.write(json.dumps(message) + "\n")
        self.p.stdin.flush()

    def request(self, method, params):
        self.n += 1
        self.send({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params})
        while True:
            line = self.p.stdout.readline()
            if not line:
                raise SystemExit(f"{self.name}: the relay closed")
            message = json.loads(line)
            if message.get("id") == self.n:
                return message

    def call(self, tool, **arguments):
        return self.request("tools/call", {"name": tool, "arguments": arguments})["result"]

    def close(self):
        self.p.stdin.close()
        self.p.wait(timeout=10)


def png_size(result):
    for part in result.get("content", []):
        if part.get("type") == "image":
            data = base64.b64decode(part["data"])
            return struct.unpack(">II", data[16:24])
    return None


def main():
    a, b = Client("client A"), Client("client B")
    print("both relays are initialised", flush=True)
    monitors = json.loads(a.call("list_monitors")["content"][0]["text"])
    for m in monitors:
        for c in (a, b):
            started = time.monotonic()
            result = c.call("screenshot", monitor=m["index"])
            print(f"{c.name} monitor {m['index']} {m['name']:9} {time.monotonic() - started:5.2f} s picture {png_size(result)}"
                  f"{'  ERROR' if result.get('isError') else ''}", flush=True)
    # a client that has taken no screenshot cannot click by coordinates, whatever the other one has done
    fresh = Client("client C")
    refused = fresh.call("click", x=10, y=10)
    print("client C clicks without a screenshot:", refused["content"][0]["text"], flush=True)
    fresh.close()
    a.close()
    print("client A is gone", flush=True)
    result = b.call("screenshot", monitor=monitors[0]["index"])
    print(f"client B still works: picture {png_size(result)}", flush=True)
    b.close()


main()
