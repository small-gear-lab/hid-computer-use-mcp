#!/usr/bin/python3
"""A window with one text field, for seeing what the input method does with the keys sent to it.

usage: probe_ime.py LOGFILE SECONDS          environment: PROBE_UI_MONITOR (a connector: full screen on that monitor)

Appends one JSON line per change of the field's text ({"ev": "text", "text": ...}) and one when Return is
pressed in it ({"ev": "activate"}). The field takes the focus when it is clicked. It closes itself after SECONDS.
"""
import json
import os
import sys
import time

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
from gi.repository import Gdk, Gio, GLib, Gtk  # noqa: E402

logfile, seconds = sys.argv[1], int(sys.argv[2])
log = open(logfile, "a", buffering=1)


def emit(**event):
    event["t"] = round(time.monotonic(), 3)
    log.write(json.dumps(event, ensure_ascii=False) + "\n")


class Probe(Gtk.Application):
    def __init__(self):
        super().__init__(application_id="com.small_gear_lab.ProbeIme", flags=Gio.ApplicationFlags.NON_UNIQUE)

    def do_activate(self):
        window = Gtk.ApplicationWindow(application=self, title="ime probe")
        window.set_default_size(700, 200)
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        box.append(Gtk.Label(label="IME PROBE: click the field, then type"))
        entry = Gtk.Entry()
        entry.connect("changed", lambda e: emit(ev="text", text=e.get_text()))
        entry.connect("activate", lambda e: emit(ev="activate"))
        box.append(entry)
        window.set_child(box)
        wanted = os.environ.get("PROBE_UI_MONITOR")
        if wanted:
            monitors = Gdk.Display.get_default().get_monitors()
            found = [monitors.get_item(i) for i in range(monitors.get_n_items())]
            found = [m for m in found if m.get_connector() == wanted]
            if found:
                window.fullscreen_on_monitor(found[0])
        window.present()
        GLib.timeout_add(500, lambda: emit(ev="ready") and False)
        GLib.timeout_add_seconds(seconds, lambda: self.quit() or False)


Probe().run([])
