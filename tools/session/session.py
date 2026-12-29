"""A hidden GNOME session for tests, on X11 or Wayland.

It has its own display, message bus, home folder and settings, so it cannot reach the real desktop
or its clipboard. Closing it stops every program that was started in it.
"""
import ctypes
import os
import re
import secrets
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time

from gi.repository import Gio, GLib

from packagekit import PackageKit

SYSTEMD = """<node><interface name="org.freedesktop.systemd1.Manager">
<method name="StartUnit"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="o" direction="out"/></method>
<method name="StopUnit"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="o" direction="out"/></method>
<method name="Subscribe"/>
<method name="Reload"/>
<method name="EnableUnitFiles"><arg type="as" direction="in"/><arg type="b" direction="in"/><arg type="b" direction="in"/><arg type="b" direction="out"/><arg type="a(sss)" direction="out"/></method>
<method name="DisableUnitFiles"><arg type="as" direction="in"/><arg type="b" direction="in"/><arg type="a(sss)" direction="out"/></method>
<method name="GetUnitFileState"><arg type="s" direction="in"/><arg type="s" direction="out"/></method>
<signal name="JobRemoved"><arg type="u"/><arg type="o"/><arg type="s"/><arg type="s"/></signal>
</interface></node>"""
SETTINGS = [
    ("org.gnome.shell", "welcome-dialog-last-shown-version", "'99'"),
    ("org.gnome.desktop.interface", "enable-animations", "false"),
    ("org.gnome.desktop.screensaver", "lock-enabled", "false"),
    ("org.gnome.desktop.session", "idle-delay", "0"),
    ("org.gnome.shell", "disable-user-extensions", "false"),
    ("org.gnome.shell", "enabled-extensions", "['ubuntu-appindicators@ubuntu.com']"),
]
KEYS = dict(zip("1234567890", range(2, 12))) | dict(zip("qwertyuiop", range(16, 26)))
KEYS |= dict(zip("asdfghjkl", range(30, 39))) | dict(zip("zxcvbnm", range(44, 51)))
KEYS |= {"-": 12, "/": 53, ".": 52, "alt": 56, "esc": 1, "tab": 15, "enter": 28, "ctrl": 29, "altgr": 100, "shift": 42, "space": 57, "f4": 62, "f8": 66, "f9": 67, "f10": 68,
         "f11": 87, "f12": 88, "up": 103, "right": 106, "down": 108, "pagedown": 109, "home": 102, "left": 105, "end": 107, "delete": 111, "super": 125}
LEFT, RIGHT = 272, 273
REMOTE = "org.gnome.Mutter.RemoteDesktop"
MEDIA_KEYS = "org.gnome.settings-daemon.plugins.media-keys"


def wait_for(what, check, seconds=20):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        result = check()
        if result:
            return result
        time.sleep(0.05)
    raise TimeoutError(f"waited too long for {what}")


class Session:
    def __init__(self, kind, window=False):
        """With `window`, a person sees and uses an X11 session in a window on their own desktop."""
        assert kind == "x11" or (kind == "wayland" and not window)
        self.kind = kind
        self.window = window
        self.folder = tempfile.mkdtemp(prefix="qlyro-session-")
        self.programs = []
        self.env = {k: v for k, v in os.environ.items() if k in ("PATH", "LANG", "USER", "LOGNAME", "SHELL")}
        self.env |= {name: self.path(name.lower()) for name in (
            "HOME", "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME")}
        for name in ("HOME", "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"):
            os.mkdir(self.env[name], 0o700)
        share = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../crates/qlyro/data/share")
        self.env["XDG_DATA_DIRS"] = f"{share}:/usr/share/ubuntu:/usr/local/share:/usr/share"
        self.env |= {"XDG_SESSION_TYPE": kind, "XDG_CURRENT_DESKTOP": "ubuntu:GNOME",
                     "GDK_BACKEND": kind, "GSK_RENDERER": "cairo", "GVFS_DISABLE_FUSE": "1"}
        signal.signal(signal.SIGTERM, lambda *_: sys.exit("stopped"))
        try:
            self._start_bus()
            self._start_x11() if kind == "x11" else self._start_wayland()
        except BaseException:
            self.close()
            raise

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()

    def path(self, name):
        return os.path.join(self.folder, name)

    def run(self, *command, **options):
        """Starts a program inside the session."""
        log = open(self.path(os.path.basename(command[0]) + ".log"), "ab")
        options = {"env": self.env, "stdin": subprocess.DEVNULL, "stdout": log, "stderr": log} | options
        if any(word.endswith("/qlyro") for word in command):
            # It must not reach the real PackageKit, which could update the installed Qlyro.
            options["env"] = options["env"] | {"DBUS_SYSTEM_BUS_ADDRESS": self.env["DBUS_SESSION_BUS_ADDRESS"]}
        program = subprocess.Popen(command, cwd=self.folder, start_new_session=True, **options)
        self.programs.append(program)
        return program

    def stop(self, program):
        """Closes a program at once, with everything it started."""
        try:
            os.killpg(program.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        program.wait()

    def close(self):
        for program in reversed(self.programs):
            self.stop(program)
        self.kill()
        for mount in self._mounts():
            subprocess.run(["fusermount", "-u", "-z", mount], check=False)
        if self._mounts():
            sys.exit(f"something is still mounted in {self.folder}, so it was not deleted")
        shutil.rmtree(self.folder, ignore_errors=True)

    def kill(self, name=None):
        """Ends what still runs in this session, or only the programs with this name."""
        # GNOME starts some programs with only a few of the variables. HOME is among them.
        mark = f"HOME={self.env['HOME']}".encode()
        for pid in filter(str.isdigit, os.listdir("/proc")):
            try:
                with open(f"/proc/{pid}/environ", "rb") as file, open(f"/proc/{pid}/comm") as comm:
                    if mark in file.read().split(b"\0") and name in (None, comm.read().strip()):
                        os.kill(int(pid), signal.SIGKILL)
            except (PermissionError, FileNotFoundError, ProcessLookupError):
                pass

    def _mounts(self):
        with open("/proc/self/mountinfo") as file:
            points = [line.split()[4] for line in file]
        return [point for point in points if point.startswith(self.folder + "/")]

    def keys(self, *names):
        """Presses the keys together, like a shortcut."""
        codes = [KEYS[name] for name in names]
        for code, down in [(c, True) for c in codes] + [(c, False) for c in reversed(codes)]:
            self._key(code, down)
            time.sleep(0.008)

    def hold(self, name):
        self._key(KEYS[name], True)
        time.sleep(0.008)

    def release(self, name):
        self._key(KEYS[name], False)

    def move(self, x, y):
        """Moves the mouse like a hand does, in steps from the top left corner."""
        self._mouse(-5000, -5000)
        for _ in range(8):
            time.sleep(0.008)
            self._mouse(x / 8, y / 8)

    def click(self, x, y, button=LEFT):
        self.move(x, y)
        time.sleep(0.05)
        self._button(button, True)
        time.sleep(0.03)
        self._button(button, False)

    def drag(self, start, end):
        self.move(*start)
        self._button(LEFT, True)
        for _ in range(8):
            time.sleep(0.02)
            self._mouse((end[0] - start[0]) / 8, (end[1] - start[1]) / 8)
        self._button(LEFT, False)

    def screenshot(self, path):
        """GNOME lets only its own screenshot app take pictures, so this takes that app's name."""
        name = GLib.Variant("(su)", ("org.gnome.Screenshot", 0))
        self._call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "RequestName", name)
        shell = "org.gnome.Shell.Screenshot"
        self._call(shell, "/org/gnome/Shell/Screenshot", shell, "Screenshot", GLib.Variant("(bbs)", (False, False, path)))

    def set(self, schema, key, value):
        subprocess.run(["gsettings", "set", schema, key, value], env=self.env, check=True)

    def start_shortcuts(self):
        """Starts the program that runs GNOME's custom shortcuts."""
        names = " ".join(("DISPLAY", "XAUTHORITY", "XDG_CURRENT_DESKTOP", "XDG_SESSION_TYPE"))
        subprocess.run(["dbus-update-activation-environment", *names.split()], env=self.env, check=True)
        self.run("/usr/libexec/gsd-media-keys")
        wait_for("the shortcuts", lambda: self._owned("org.gnome.SettingsDaemon.MediaKeys"))

    def _owned(self, name):
        return self._call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "NameHasOwner",
                          GLib.Variant("(s)", (name,))).unpack()[0]

    def _run_bus(self, address):
        self.run("dbus-daemon", "--session", "--nofork", f"--address={address}")
        wait_for("the message bus", lambda: os.path.exists(self.path("bus")))

    def _start_bus(self):
        address = f"unix:path={self.path('bus')}"
        self.env["DBUS_SESSION_BUS_ADDRESS"] = address
        self._run_bus(address)
        for schema, key, value in SETTINGS:
            self.set(schema, key, value)
        flags = Gio.DBusConnectionFlags
        self.bus = Gio.DBusConnection.new_for_address_sync(
            address, flags.AUTHENTICATION_CLIENT | flags.MESSAGE_BUS_CONNECTION, None, None)
        self._answer_as_systemd()
        self.packagekit = PackageKit(self.bus)
        threading.Thread(target=GLib.MainLoop().run, daemon=True).start()

    def _answer_as_systemd(self):
        """GNOME Shell waits for systemd before it starts XWayland. Qlyro starts its recorder and its login start with it."""
        self.started, self.enabled = [], set()

        def answer(bus, _sender, path, interface, method, args, call):
            if method in ("Subscribe", "Reload"):
                return call.return_value(None)
            if method == "EnableUnitFiles":
                self.enabled.update(args.unpack()[0])
                return call.return_value(GLib.Variant("(ba(sss))", (True, [])))
            if method == "DisableUnitFiles":
                self.enabled.difference_update(args.unpack()[0])
                return call.return_value(GLib.Variant("(a(sss))", ([],)))
            if method == "GetUnitFileState":
                state = "enabled" if args.unpack()[0] in self.enabled else "disabled"
                return call.return_value(GLib.Variant("(s)", (state,)))
            self.started.append(args.unpack()[0])
            job = "/org/freedesktop/systemd1/job/1"
            call.return_value(GLib.Variant("(o)", (job,)))
            done = GLib.Variant("(uoss)", (1, job, args.unpack()[0], "done"))
            GLib.timeout_add(50, lambda: bus.emit_signal(None, path, interface, "JobRemoved", done) and False)
        interface = Gio.DBusNodeInfo.new_for_xml(SYSTEMD).interfaces[0]
        self.bus.register_object("/org/freedesktop/systemd1", interface, answer, None, None)
        Gio.bus_own_name_on_connection(self.bus, "org.freedesktop.systemd1", 0, None, None)

    def _call(self, name, path, interface, method, args=None):
        return self.bus.call_sync(name, path, interface, method, args, None, 0, 10000, None)

    def _wait_for_shell(self):
        """GNOME opens its overview some time after it starts, and the overview would take the keys."""
        def overview(method, *value):
            return self._call("org.gnome.Shell", "/org/gnome/Shell", "org.freedesktop.DBus.Properties", method,
                              GLib.Variant("(ss" + "v" * len(value) + ")", ("org.gnome.Shell", "OverviewActive", *value)))
        closed_since = None

        def stays_closed():
            nonlocal closed_since
            try:
                if overview("Get").unpack()[0]:
                    overview("Set", GLib.Variant("b", False))
                    closed_since = time.monotonic()
            except GLib.Error:
                pass
            return closed_since and time.monotonic() - closed_since > 0.7
        wait_for("GNOME Shell", stays_closed)

    def _start_x11(self):
        cookie = self.path("xauthority")
        read, write = os.pipe()
        open(cookie, "w").close()
        subprocess.run(["xauth", "-q", "-f", cookie, "add", ":0", ".", secrets.token_hex(16)], check=True)
        server, env = ["Xvfb", "-screen", "0", "1920x1080x24"], self.env
        if self.window:
            server = ["Xephyr", "-screen", "1440x810", "-title", "Qlyro test desktop (Ctrl+Shift sends all keys here)"]
            env = {name: os.environ[name] for name in ("PATH", "DISPLAY", "XAUTHORITY") if name in os.environ}
        self.server = self.run(*server, "-displayfd", str(write), "-auth", cookie, "-nolisten", "tcp",
                               pass_fds=[write], env=env)
        os.close(write)
        with os.fdopen(read) as file:
            display = f":{file.readline().strip()}"
        entry = subprocess.run(["xauth", "-f", cookie, "list"], capture_output=True, text=True, check=True)
        subprocess.run(["xauth", "-q", "-f", cookie, "add", display, ".", entry.stdout.split()[-1]], check=True)
        self.env |= {"DISPLAY": display, "XAUTHORITY": cookie}
        subprocess.run(["setxkbmap", "-rules", "evdev", "-model", "pc105", "-layout", "us"], env=self.env, check=True)
        self.run("gnome-shell", "--x11")
        self._wait_for_shell()
        self._open_xtest(display, cookie)

    def _open_xtest(self, display, cookie):
        x11, xtest = ctypes.CDLL("libX11.so.6"), ctypes.CDLL("libXtst.so.6")
        x11.XOpenDisplay.restype = ctypes.c_void_p
        before = os.environ.get("XAUTHORITY")
        os.environ["XAUTHORITY"] = cookie
        connection = ctypes.c_void_p(x11.XOpenDisplay(display.encode()))
        os.environ.pop("XAUTHORITY") if before is None else os.environ.update(XAUTHORITY=before)
        assert connection.value, "cannot send keys to the hidden display"

        def key(code, down):
            xtest.XTestFakeKeyEvent(connection, code + 8, int(down), ctypes.c_ulong(0))
            x11.XSync(connection, 0)

        def mouse(dx, dy):
            xtest.XTestFakeRelativeMotionEvent(connection, int(dx), int(dy), ctypes.c_ulong(0))
            x11.XSync(connection, 0)

        def button(code, down):
            xtest.XTestFakeButtonEvent(connection, {LEFT: 1, RIGHT: 3}[code], int(down), ctypes.c_ulong(0))
            x11.XSync(connection, 0)
        self._key, self._mouse, self._button = key, mouse, button

    def _start_wayland(self):
        self.run("gnome-shell", "--headless", "--wayland", "--wayland-display", "qlyro-test",
                 "--virtual-monitor", "1920x1080")

        def x_display():
            with open(self.path("gnome-shell.log")) as file:
                return re.search(r"public X11 display (:\d+)", file.read())
        display = wait_for("the X11 display", x_display)[1]
        runtime = self.env["XDG_RUNTIME_DIR"]
        cookies = wait_for("the X11 cookie", lambda: [f for f in os.listdir(runtime) if "Xwaylandauth" in f])
        self.env |= {"WAYLAND_DISPLAY": "qlyro-test", "DISPLAY": display, "XAUTHORITY": os.path.join(runtime, cookies[0])}
        self._wait_for_shell()
        remote = self._call(REMOTE, "/org/gnome/Mutter/RemoteDesktop", REMOTE, "CreateSession").unpack()[0]
        self._call(REMOTE, remote, REMOTE + ".Session", "Start")
        def notify(method, kinds, *values):
            self._call(REMOTE, remote, REMOTE + ".Session", method, GLib.Variant(kinds, values))
        self._key = lambda code, down: notify("NotifyKeyboardKeycode", "(ub)", code, down)
        self._mouse = lambda dx, dy: notify("NotifyPointerMotionRelative", "(dd)", dx, dy)
        self._button = lambda code, down: notify("NotifyPointerButton", "(ib)", code, down)
        # The first key only makes GNOME add a keyboard, so apps never see it.
        self.keys("shift")
        time.sleep(0.3)
