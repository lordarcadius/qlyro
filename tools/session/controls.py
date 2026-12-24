"""Reads what a screen reader knows about the controls of the app's main window."""
from gi.repository import Gio, GLib

ACCESSIBLE = "org.a11y.atspi.Accessible"
ROOT = "/org/a11y/atspi/accessible/root"
WINDOW = "Qlyro"
STATES = {"checked": 4, "focused": 12, "pressed": 20}
# A control with more parts than this is the list of items, whose rows never have the focus.
MOST_PARTS = 25


def connect(address):
    kind = Gio.DBusConnectionFlags
    return Gio.DBusConnection.new_for_address_sync(
        address, kind.AUTHENTICATION_CLIENT | kind.MESSAGE_BUS_CONNECTION, None, None)


class Controls:
    def __init__(self, address):
        self.bus = connect(address)
        self.bus = connect(self._call("org.a11y.Bus", "/org/a11y/bus", "org.a11y.Bus", "GetAddress"))

    def _call(self, name, path, interface, method, *args):
        kinds = {str: "s", int: "i"}
        args = GLib.Variant(f"({''.join(kinds[type(arg)] for arg in args)})", args)
        return self.bus.call_sync(name, path, interface, method, args, None, 0, 5000, None).unpack()[0]

    def _app(self):
        """The bus name of the app, or None before it has a window."""
        for name, path in self._call("org.a11y.atspi.Registry", ROOT, ACCESSIBLE, "GetChildren"):
            try:
                if self._call(name, path, "org.freedesktop.DBus.Properties", "Get", ACCESSIBLE, "Name") == "qlyro":
                    return name
            except GLib.GError:
                pass  # It closed meanwhile.

    def _known(self, app):
        """The app lists the focused control with all around it, and what was asked for before."""
        items = self._call(app, "/org/a11y/atspi/cache", "org.a11y.atspi.Cache", "GetItems")
        return {item[0][1]: {"path": item[0][1], "name": item[6], "parent": item[2][1],
                             "states": [name for name, bit in STATES.items() if item[9][0] >> bit & 1]} for item in items}

    def focused(self):
        """The name of the focused control. The popup is another window, and has a focus of its own."""
        app = self._app()
        known = self._known(app) if app else {}
        for control in known.values():
            top = control
            while top["parent"] in known and top["parent"] != ROOT:
                top = known[top["parent"]]
            if "focused" in control["states"] and top["name"] == WINDOW:
                return control["name"]

    def all(self):
        """All controls from the top to the bottom of the window."""
        app = self._app()
        windows = [path for _, path in self._call(app, ROOT, ACCESSIBLE, "GetChildren")] if app else []
        name = lambda path: self._call(app, path, "org.freedesktop.DBus.Properties", "Get", ACCESSIBLE, "Name")
        order, left = [], [path for path in windows if name(path) == WINDOW]
        while left:
            path = left.pop()
            order.append(path)
            try:
                parts = self._call(app, path, ACCESSIBLE, "GetChildren")
            except GLib.GError:
                continue  # It went away meanwhile.
            if len(parts) <= MOST_PARTS:
                left += [part for _, part in reversed(parts)]
        known = self._known(app) if app else {}
        return [known[path] for path in order if path in known]

    def text(self, control):
        return self._call(self._app(), control["path"], "org.a11y.atspi.Text", "GetText", 0, -1)
