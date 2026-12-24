"""Copies what it reads from its input, one JSON object of format names and base64 data on each line.

It is an X11 app without a window, so it needs no focus, also on Wayland."""
import base64
import json
import sys

import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
from gi.repository import Gdk, GLib, Gtk

owners = []


def copy(formats):
    owner = Gtk.Invisible()
    names = list(formats)
    owner.connect("selection-get", lambda _, data, place, _time: data.set(
        data.get_target(), 8, base64.b64decode(formats[names[place]])))
    Gtk.selection_owner_set(owner, Gdk.SELECTION_CLIPBOARD, Gtk.get_current_event_time())
    for place, name in enumerate(names):
        Gtk.selection_add_target(owner, Gdk.SELECTION_CLIPBOARD, Gdk.atom_intern(name, False), place)
    owners[:] = owners[-1:] + [owner]


def read(source, _condition):
    line = source.readline()
    if line:
        copy(json.loads(line))
        print("copied", flush=True)
    return bool(line)


GLib.io_add_watch(sys.stdin, GLib.IO_IN, read)
Gtk.main()
