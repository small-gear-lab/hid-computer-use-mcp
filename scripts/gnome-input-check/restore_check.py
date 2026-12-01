#!/usr/bin/env python3
"""After a reboot or a re-login: do the portal helpers start without their permission dialogs?

usage: restore_check.py INPUT_PORTAL CAPTURE_PORTAL

Run it right after logging in, before anything else has started `input-portal` (the restore token is used once and
replaced, so a start before this would use it up and look like a pass or a fail by itself).

It prints when the machine booted and when the session started, when the restore token file of `input-portal` was last
written (a token older than the boot was made before it: it is the one being tried), and then:

1. starts `input-portal` and times `hello`: a few seconds means the session was restored from the token with no dialog;
   a longer wait means a RemoteDesktop permission dialog was waiting for a person (approve it: the script goes on and
   says how long it took);
2. captures one monitor through `capture-portal` and times it: about a second means the Screenshot permission (kept in
   the portal's permission store) was still there; a dialog would show as a long first capture.

Nothing is typed or clicked. It leaves the permissions as it found them (an approved dialog is kept by the portal as usual).
"""
import json
import os
import select
import subprocess
import sys
import time

INPUT, CAPTURE = sys.argv[1:3]
QUICK = 6.0  # seconds: a start with no dialog takes a second or two (measured 0.0 s for the token, 1 s for a capture)


class Helper:
    def __init__(self, path):
        self.proc = subprocess.Popen([path], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.n = 0

    def req(self, op, timeout=170, **kw):
        self.n += 1
        kw.update(op=op, id=self.n)
        self.proc.stdin.write((json.dumps(kw) + "\n").encode())
        self.proc.stdin.flush()
        ready, _, _ = select.select([self.proc.stdout], [], [], timeout)
        if not ready:
            return {"ok": False, "error": {"message": f"no answer in {timeout} s"}}
        return json.loads(self.proc.stdout.readline())

    def close(self):
        try:
            self.proc.stdin.close()
            self.proc.wait(timeout=5)
        except Exception:
            self.proc.kill()


def say(msg=""):
    print(msg, flush=True)


def main():
    state = os.environ.get("XDG_STATE_HOME") or os.path.expanduser("~/.local/state")
    token = os.path.join(state, "hid-computer-use-mcp", "portal-restore-token")
    booted = subprocess.run(["uptime", "-s"], capture_output=True, text=True).stdout.strip()
    say(f"machine booted : {booted}")
    session = subprocess.run("loginctl show-session $(loginctl list-sessions --no-legend | awk '$3==\"'$USER'\"{print $1; exit}') -p Timestamp --value",
                             shell=True, capture_output=True, text=True).stdout.strip()
    say(f"session started: {session}")
    if os.path.exists(token):
        written = time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(os.path.getmtime(token)))
        say(f"restore token  : {token} (written {written})")
    else:
        say("restore token  : none (the first start has to ask)")
    say()

    say("1. input-portal: starting the session (a permission dialog may appear: approve it)")
    h = Helper(INPUT)
    started = time.time()
    hello = h.req("hello", protocol=1)
    took_input = time.time() - started
    say(f"   hello answered after {took_input:.1f} s: {'ok' if hello.get('ok') else hello.get('error')}")
    h.close()
    if os.path.exists(token):
        say(f"   the token file is now written {time.strftime('%Y-%m-%d %H:%M:%S', time.localtime(os.path.getmtime(token)))}")

    say()
    say("2. capture-portal: one capture")
    c = Helper(CAPTURE)
    c.req("hello", protocol=1)
    monitors = c.req("monitors").get("monitors", [])
    smallest = min(monitors, key=lambda m: m["rect"]["width"] * m["rect"]["height"])["index"] if monitors else 0
    started = time.time()
    shot = c.req("capture", monitor=smallest)
    took_capture = time.time() - started
    say(f"   capture of monitor {smallest} answered after {took_capture:.1f} s: {'ok' if shot.get('ok') else shot.get('error')}")
    c.close()

    say()
    if not shot.get("ok"):
        verdict_capture = "the capture FAILED"
    elif took_capture < QUICK:
        verdict_capture = "the Screenshot permission was still there (no dialog)"
    else:
        verdict_capture = "the capture took long: a dialog was probably answered"
    if not hello.get("ok"):
        verdict_input = "the start FAILED"
    elif took_input < QUICK:
        verdict_input = "the session was RESTORED from the token with no dialog"
    else:
        verdict_input = "a permission dialog had to be answered (the token was not enough)"
    say(f"verdict: input-portal: {verdict_input}; capture-portal: {verdict_capture}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
