#!/usr/bin/python3
"""A small window whose UI changes when it is clicked, for checking what `click` by element does to the UI tree.

usage: probe_ui.py LOGFILE SECONDS          environment: PROBE_UI_DELAY_MS (default 0), PROBE_UI_FULLSCREEN (set: full screen),
          PROBE_UI_MONITOR (a connector such as eDP-1: full screen on that monitor; without it the window goes where
          the window manager puts it, which is the monitor the pointer is on)

Shows "items: 0", a button "Add item" and, under it, the items added so far. Clicking "Add item" adds a button
"Item N" and updates the label, PROBE_UI_DELAY_MS milliseconds after the click (0: at once). Clicking an item
button is logged too. One JSON line per event is appended to LOGFILE: ready, add (a click on "Add item"),
added (the item now exists), item (a click on an item). It closes itself after SECONDS seconds.
"""
import json
import os
import sys
import time

import gi

gi.require_version("Gtk", "4.0")
from gi.repository import Gdk, Gio, GLib, Gtk  # noqa: E402

logfile, seconds = sys.argv[1], int(sys.argv[2])
delay = int(os.environ.get("PROBE_UI_DELAY_MS", "0"))
log = open(logfile, "a", buffering=1)


def emit(**event):
    event["t"] = round(time.monotonic(), 3)
    log.write(json.dumps(event) + "\n")


class Probe(Gtk.Application):
    def __init__(self):
        super().__init__(application_id="com.small_gear_lab.ProbeUi", flags=Gio.ApplicationFlags.NON_UNIQUE)
        self.count = 0

    def do_activate(self):
        window = Gtk.ApplicationWindow(application=self, title="ui probe")
        window.set_default_size(600, 400)
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        self.label = Gtk.Label(label="items: 0")
        add = Gtk.Button(label="Add item")
        add.connect("clicked", self.on_add)
        self.items = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        for widget in (self.label, add, self.items):
            box.append(widget)
        window.set_child(box)
        # what the window receives from the pointer, for finding out why a click did not arrive
        motion = Gtk.EventControllerMotion()
        motion.connect("enter", lambda c, x, y: emit(ev="enter", x=round(x, 1), y=round(y, 1)))
        motion.connect("motion", lambda c, x, y: emit(ev="motion", x=round(x, 1), y=round(y, 1)))
        motion.connect("leave", lambda c: emit(ev="leave"))
        box.add_controller(motion)
        press = Gtk.GestureClick()
        press.set_button(0)
        press.connect("pressed", lambda g, n, x, y: emit(ev="press", x=round(x, 1), y=round(y, 1)))
        press.connect("released", lambda g, n, x, y: emit(ev="release", x=round(x, 1), y=round(y, 1)))
        box.add_controller(press)
        wanted = os.environ.get("PROBE_UI_MONITOR")
        if wanted:
            monitors = Gdk.Display.get_default().get_monitors()
            found = [monitors.get_item(i) for i in range(monitors.get_n_items())]
            found = [m for m in found if m.get_connector() == wanted]
            if found:
                window.fullscreen_on_monitor(found[0])
            else:
                emit(ev="error", message=f"no monitor {wanted}")
        elif os.environ.get("PROBE_UI_FULLSCREEN"):
            window.fullscreen()
        window.present()
        GLib.timeout_add(500, lambda: emit(ev="ready") and False)
        GLib.timeout_add_seconds(seconds, lambda: self.quit() or False)

    def on_add(self, _button):
        emit(ev="add", n=self.count + 1)
        if delay > 0:
            GLib.timeout_add(delay, self.add_item)
        else:
            self.add_item()

    def add_item(self):
        self.count += 1
        n = self.count
        button = Gtk.Button(label=f"Item {n}")
        button.connect("clicked", lambda _b: emit(ev="item", n=n))
        self.items.append(button)
        self.label.set_text(f"items: {n}")
        emit(ev="added", n=n)
        return False


Probe().run([])
