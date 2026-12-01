#!/usr/bin/python3
"""A full-screen test window on one monitor that logs what it receives, for checking input injection.

usage: probe_window.py MONITOR LOGFILE SECONDS

MONITOR is a connector name (`eDP-1`, as `gdctl show` says), or `@X,Y` for the monitor whose top-left corner is
at that position (needed on the X11 backend, `GDK_BACKEND=x11`, where the connectors have other names).

Shows a solid window ("Esc closes it") on that monitor, full screen, or as an ordinary window of the size in
the environment variable PROBE_WINDOWED (`800x500`; where it goes is up to the window manager) and appends one JSON
line per event to LOGFILE: ready (the window's size in logical pixels), active, motion, press, scroll,
key. It closes itself after SECONDS seconds, and on Escape, so it can never keep a monitor.
"""
import json
import os
import sys
import time

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
from gi.repository import Gdk, Gio, GLib, Gtk  # noqa: E402

connector, logfile, seconds = sys.argv[1], sys.argv[2], int(sys.argv[3])
log = open(logfile, "a", buffering=1)


def emit(**event):
    event["t"] = round(time.monotonic(), 3)
    log.write(json.dumps(event) + "\n")


class Probe(Gtk.Application):
    def __init__(self):
        # NON_UNIQUE: two test windows can be open at once (a Wayland one and an X11 one)
        super().__init__(application_id="com.small_gear_lab.Probe", flags=Gio.ApplicationFlags.NON_UNIQUE)

    def do_activate(self):
        display = Gdk.Display.get_default()
        monitor = None
        monitors = display.get_monitors()
        for i in range(monitors.get_n_items()):
            m = monitors.get_item(i)
            g = m.get_geometry()
            if connector.startswith("@"):
                x, y = (int(v) for v in connector[1:].split(","))
                if (g.x, g.y) == (x, y):
                    monitor = m
            elif m.get_connector() == connector:
                monitor = m
        if monitor is None:
            emit(ev="error", message=f"no monitor {connector}")
            self.quit()
            return
        geometry = monitor.get_geometry()
        emit(ev="monitor", connector=connector, x=geometry.x, y=geometry.y, w=geometry.width,
             h=geometry.height, scale=monitor.get_scale())

        window = Gtk.ApplicationWindow(application=self, title="probe window (Esc closes it)")
        box = Gtk.Box()
        box.set_hexpand(True)
        box.set_vexpand(True)
        label = Gtk.Label(label=f"TEST WINDOW on {connector}\nEsc closes it; it closes itself in {seconds} s")
        label.set_hexpand(True)
        label.set_vexpand(True)
        box.append(label)
        window.set_child(box)

        css = Gtk.CssProvider()
        css.load_from_string("window { background: #202a44; } label { color: white; font-size: 28px; }")
        Gtk.StyleContext.add_provider_for_display(display, css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)

        motion = Gtk.EventControllerMotion()
        motion.connect("motion", lambda c, x, y: emit(ev="motion", x=round(x, 2), y=round(y, 2)))
        box.add_controller(motion)

        click = Gtk.GestureClick()
        click.set_button(0)
        click.connect("pressed", lambda g, n, x, y: emit(ev="press", button=g.get_current_button(),
                                                         n=n, x=round(x, 2), y=round(y, 2)))
        box.add_controller(click)

        scroll = Gtk.EventControllerScroll(flags=Gtk.EventControllerScrollFlags.BOTH_AXES)
        scroll.connect("scroll", lambda c, dx, dy: emit(ev="scroll", dx=dx, dy=dy) or False)
        box.add_controller(scroll)

        keys = Gtk.EventControllerKey()

        def on_key(c, keyval, keycode, state):
            emit(ev="key", name=Gdk.keyval_name(keyval), code=keycode)
            if keyval == Gdk.KEY_Escape:
                self.quit()
            return True

        keys.connect("key-pressed", on_key)
        window.add_controller(keys)

        window.connect("notify::is-active", lambda w, p: emit(ev="active", value=w.is_active()))
        windowed = os.environ.get("PROBE_WINDOWED")
        if windowed:
            width, height = (int(v) for v in windowed.lower().split("x"))
            window.set_default_size(width, height)
        else:
            window.fullscreen_on_monitor(monitor)
        window.present()
        GLib.timeout_add(500, lambda: emit(ev="ready", w=box.get_width(), h=box.get_height()) and False)
        GLib.timeout_add_seconds(seconds, lambda: self.quit() or False)


Probe().run([])
emit(ev="closed")
