"""A minimal MCP client over stdio for the check scripts: start the server, call tools, read the answers."""
import json
import subprocess
import sys


class Mcp:
    def __init__(self, server, config, profile):
        self.p = subprocess.Popen([server, "--config", config, "--profile", profile], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=sys.stderr, text=True)
        self.n = 0
        self.send({"jsonrpc": "2.0", "id": self.next(), "method": "initialize", "params": {
            "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "check-script", "version": "0"}}})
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
        """(is_error, [text, ...]): every text part of the answer, in order."""
        i = self.next()
        self.send({"jsonrpc": "2.0", "id": i, "method": "tools/call", "params": {"name": name, "arguments": args}})
        r = self.recv(i)["result"]
        return bool(r.get("isError")), [c["text"] for c in r.get("content", []) if c.get("type") == "text"]

    def close(self):
        try:
            self.p.stdin.close()
            self.p.wait(timeout=5)
        except Exception:
            self.p.kill()
