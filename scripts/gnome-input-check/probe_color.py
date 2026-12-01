#!/usr/bin/python3
"""A full-screen window of one solid colour on one monitor, for checking that a capture shows the monitor it was asked for.

usage: probe_color.py CONNECTOR RRGGBB SECONDS

CONNECTOR is a connector name as `gdctl show` says (`eDP-1`). The window covers that monitor and nothing on it is of
another colour but the pointer; it closes itself after SECONDS seconds (and on Escape).
"""
import sys

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
from gi.repository import Gdk, Gio, GLib, Gtk  # noqa: E402

connector, color, seconds = sys.argv[1], sys.argv[2], int(sys.argv[3])


class Probe(Gtk.Application):
    def __init__(self):
        super().__init__(application_id="com.small_gear_lab.ProbeColor", flags=Gio.ApplicationFlags.NON_UNIQUE)

    def do_activate(self):
        display = Gdk.Display.get_default()
        monitors = display.get_monitors()
        found = [monitors.get_item(i) for i in range(monitors.get_n_items())]
        found = [m for m in found if m.get_connector() == connector]
        if not found:
            print(f"no monitor {connector}", file=sys.stderr)
            self.quit()
            return
        window = Gtk.ApplicationWindow(application=self, title=f"colour probe {connector}")
        css = Gtk.CssProvider()
        css.load_from_string(f"window {{ background: #{color}; }}")
        Gtk.StyleContext.add_provider_for_display(display, css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        keys = Gtk.EventControllerKey()
        keys.connect("key-pressed", lambda c, keyval, code, state: self.quit() or True if keyval == Gdk.KEY_Escape else False)
        window.add_controller(keys)
        window.fullscreen_on_monitor(found[0])
        window.present()
        GLib.timeout_add_seconds(seconds, lambda: self.quit() or False)


Probe().run([])
