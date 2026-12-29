"""Answers Qlyro like PackageKit, so that a check can show each state and never reaches the real one of this PC."""
from gi.repository import Gio, GLib

NAME, PATH = "org.freedesktop.PackageKit", "/org/freedesktop/PackageKit"
ADDRESS = "https://example.org/qlyro"
INTERFACES = """<node>
<interface name="org.freedesktop.PackageKit"><method name="CreateTransaction"><arg type="o" direction="out"/></method></interface>
<interface name="org.freedesktop.PackageKit.Transaction">
<method name="SetHints"><arg type="as" direction="in"/></method>
<method name="GetRepoList"><arg type="t" direction="in"/></method>
<method name="GetUpdates"><arg type="t" direction="in"/></method>
<method name="GetUpdateDetail"><arg type="as" direction="in"/></method>
<method name="RefreshCache"><arg type="b" direction="in"/></method>
<method name="UpdatePackages"><arg type="t" direction="in"/><arg type="as" direction="in"/></method>
</interface></node>"""


class PackageKit:
    def __init__(self, bus):
        self.bus, self.count = bus, 0
        self.source_is_on = True
        # The version that the system knows, and the one that a refresh finds.
        self.known = self.published = None
        self.problems = {}
        self.updated = []
        # The transactions of this method wait until `go_on`.
        self.holds, self.waiting = None, []
        self.main, self.transaction = Gio.DBusNodeInfo.new_for_xml(INTERFACES).interfaces
        bus.register_object(PATH, self.main, self._answer, None, None)
        Gio.bus_own_name_on_connection(bus, NAME, 0, None, None)

    def _answer(self, _bus, _sender, path, _interface, method, args, call):
        if method == "CreateTransaction":
            if method in self.problems:
                return call.return_dbus_error("org.freedesktop.DBus.Error.ServiceUnknown", "it is not there")
            self.count += 1
            path = f"/{self.count}_check"
            self.bus.register_object(path, self.transaction, self._answer, None, None)
            return call.return_value(GLib.Variant("(o)", (path,)))
        call.return_value(None)
        if method != "SetHints":
            finish = lambda: self._finish(path, method, args.unpack())
            self.waiting.append(finish) if method == self.holds else finish()

    def _send(self, path, name, kinds, *values):
        self.bus.emit_signal(None, path, NAME + ".Transaction", name, GLib.Variant(kinds, values))

    def _finish(self, path, method, values):
        package = f"qlyro;{self.known}-1;amd64;stable"
        if method in self.problems:
            self._send(path, "ErrorCode", "(us)", *self.problems[method])
        elif method == "RefreshCache":
            self.known = self.published
        elif method == "UpdatePackages":
            self.updated.append(values)
        elif method == "GetRepoList":
            line = f"/etc/apt/sources.list.d/qlyro.list:debsigned-by=/usr/share/keyrings/qlyro.gpg {ADDRESS}/ stable main"
            self._send(path, "RepoDetail", "(ssb)", "main.list:deb http://example.org/ubuntu jammy main", "Ubuntu", True)
            self._send(path, "RepoDetail", "(ssb)", line, "Stable (main)", self.source_is_on)
        elif method == "GetUpdates":
            self._send(path, "Package", "(uss)", 5, "curl;8.0-1;amd64;ubuntu", "Another package")
            if self.known:
                self._send(path, "Package", "(uss)", 5, package, "Qlyro")
        elif method == "GetUpdateDetail":
            text = f" == {self.known}-1 ==\n * The first news of {self.known}.\n * The second news.\n -- Qlyro <qlyro@localhost>  "
            self._send(path, "UpdateDetail", "(sasasasasasussuss)", package, [], [], [], [], [], 1, text, text, 1, "", "")
        self._send(path, "Finished", "(uu)", 2 if method in self.problems else 1, 0)

    def go_on(self):
        self.holds, waiting = None, self.waiting
        self.waiting = []
        for finish in waiting:
            finish()

    def changed(self):
        """What the real one says after Ubuntu's daily look at all sources."""
        self.bus.emit_signal(None, PATH, NAME, "UpdatesChanged", None)
