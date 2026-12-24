#!/usr/bin/python3
"""Checks the start at login and the restart after a crash with a real systemd, in a hidden X11 session.

This systemd is separate from the one of the desktop: it has its own bus, home folder and units.
"""
import os
import shutil
import signal
import subprocess
import sys

from session import Session, wait_for

HERE = os.path.dirname(os.path.abspath(__file__))
TARGET = os.path.realpath(os.path.join(HERE, "../../target/debug"))
OWN_UNITS = os.path.join(HERE, "../../crates/qlyro/data/share/systemd/user")
UNITS = ("basic", "sockets", "paths", "timers", "shutdown", "exit", "graphical-session", "graphical-session-pre")
SERVICES = ("qlyro.service", "qlyro-recorder.service")


BUS_SERVICE = """[Unit]
Requires=dbus.socket
[Service]
ExecStart=/usr/bin/dbus-daemon --session --address=systemd: --nofork --nopidfile --syslog-only
"""


class SystemdSession(Session):
    def _run_bus(self, address):
        """Systemd starts the bus here, as after a real login."""
        units = self.path("units")
        os.mkdir(units)
        for name in [f"{unit}.target" for unit in UNITS] + ["systemd-exit.service", "app.slice"]:
            shutil.copy(f"/usr/lib/systemd/user/{name}", units)
        os.symlink("basic.target", units + "/default.target")
        with open(units + "/dbus.service", "w") as file:
            file.write(BUS_SERVICE)
        with open(units + "/dbus.socket", "w") as file:
            file.write(f"[Socket]\nListenStream={address.removeprefix('unix:path=')}\n")
        # Nothing may start the graphical session by hand, so a login does it through its own target.
        with open(units + "/login.target", "w") as file:
            file.write("[Unit]\nBindsTo=graphical-session.target\n")
        for name in SERVICES:
            with open(os.path.join(OWN_UNITS, name)) as source, open(f"{units}/{name}", "w") as copy:
                copy.write(source.read().replace("/usr/bin", TARGET))
        self.env["SYSTEMD_UNIT_PATH"] = f"{self.env['XDG_CONFIG_HOME']}/systemd/user:{units}"
        # It asks the desktop's systemd only for a control group of its own.
        inside = [f"{name}={value}" for name, value in self.env.items()]
        self.run("systemd-run", "--user", "--scope", "--quiet", "--collect", "--property=Delegate=yes",
                 "env", "-i", *inside, "/usr/lib/systemd/systemd", "--user", env=dict(os.environ))
        wait_for("systemd", lambda: self.systemctl("is-system-running") in ("running", "degraded"))
        self.systemctl("start", "dbus.socket", "dbus.service")

    def _answer_as_systemd(self):
        """Nothing to do, because a real one answers."""

    def close(self):
        # Systemd makes a folder that nobody may enter, not even to delete it.
        closed = self.env["XDG_RUNTIME_DIR"] + "/systemd/inaccessible/dir"
        if os.path.exists(closed):
            os.chmod(closed, 0o700)
        super().close()

    def systemctl(self, *command):
        done = subprocess.run(["systemctl", "--user", *command], env=self.env, capture_output=True, text=True)
        return done.stdout.strip()

    def pid(self, service):
        return int(self.systemctl("show", "--property=MainPID", "--value", service) or 0)


def main():
    failed = 0

    def report(name, check):
        nonlocal failed
        try:
            passed = bool(wait_for(name, check, 10))
        except TimeoutError:
            passed = False
        failed += not passed
        print(f"{'pass' if passed else 'FAIL'}  {name}", flush=True)

    with SystemdSession("x11") as session:
        session.systemctl("import-environment", "DISPLAY", "XAUTHORITY", "GSK_RENDERER", "XDG_DATA_DIRS")
        folder = session.path("xdg_data_home/qlyro")
        app = session.run(TARGET + "/qlyro")
        report("the first start of the app also starts the recorder", lambda: session.pid("qlyro-recorder.service"))
        state = lambda: [session.systemctl("is-enabled", name) for name in SERVICES]
        assert state() == ["disabled"] * 2
        wait_for("the setup window", lambda: "Set up Qlyro" in subprocess.run(
            ["xwininfo", "-root", "-tree"], env=session.env, capture_output=True, text=True).stdout)

        def enabled():
            session.keys("enter")
            return state() == ["enabled"] * 2
        report("setup turns on the start at login", enabled)
        session.stop(app)

        session.systemctl("stop", *SERVICES)
        report("both programs stop", lambda: not any(map(session.pid, SERVICES)))
        session.systemctl("start", "login.target")
        report("both programs start at login", lambda: all(map(session.pid, SERVICES)))
        for name in SERVICES:
            before = session.pid(name)
            os.kill(before, signal.SIGKILL)
            report(f"{name} starts again after a crash", lambda: session.pid(name) not in (0, before))

        wait_for("the recorder", lambda: os.path.exists(folder + "/recorder.sock"))
        text = "copied after the crash"
        copier = subprocess.Popen(["xclip", "-selection", "clipboard", "-in"], env=session.env, stdin=subprocess.PIPE,
                                  stderr=subprocess.DEVNULL)
        copier.communicate(text.encode())
        saved = lambda: text.encode() in b"".join(
            open(os.path.join(folder, name), "rb").read() for name in os.listdir(folder) if name.startswith("history.db"))
        report("the restarted recorder saves copies", saved)

        session.systemctl("stop", "login.target", "graphical-session.target")
        report("both programs stop at logout", lambda: not any(map(session.pid, SERVICES)))
    sys.exit(f"{failed} failed" if failed else 0)


main()
