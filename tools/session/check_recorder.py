#!/usr/bin/python3
"""Runs the recorder with real apps in hidden GNOME sessions: check_recorder.py [x11] [wayland]"""
import itertools
import json
import os
import signal
import socket
import sqlite3
import sys
import time

from session import Session, wait_for

HERE = os.path.dirname(os.path.abspath(__file__))
RECORDER = os.path.join(HERE, "../../target/debug/qlyro-recorder")
TEXT = "text/plain;charset=utf-8"
CELLS = """<?xml version="1.0"?><office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
xmlns:of="urn:oasis:names:tc:opendocument:xmlns:of:1.2" office:version="1.2"
office:mimetype="application/vnd.oasis.opendocument.spreadsheet"><office:body><office:spreadsheet><table:table table:name="S">
<table:table-row><table:table-cell table:formula="of:=20+1" office:value-type="float" office:value="21"><text:p>21</text:p>
</table:table-cell></table:table-row></table:table></office:spreadsheet></office:body></office:document>"""
# Wayland lets an app read the clipboard only while its window has the focus.
READ_CLIPBOARD = """
import gi, json; gi.require_version("Gtk", "3.0"); from gi.repository import Gtk, Gdk
def read(window, _):
    clipboard = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
    names = [t.name() for t in clipboard.wait_for_targets()[1] or []]
    print(json.dumps([names, clipboard.wait_for_text()])); Gtk.main_quit()
window = Gtk.Window(title="Reader"); window.connect("focus-in-event", read); window.show_all(); window.present(); Gtk.main()
"""
# On Wayland this runs in XWayland, like many password managers.
COPY_AND_QUIT = """
import gi, sys; gi.require_version("Gtk", "3.0"); from gi.repository import Gtk, Gdk, GLib
clipboard = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
clipboard.set_text(sys.argv[1], -1); GLib.timeout_add(int(sys.argv[2]), Gtk.main_quit); Gtk.main()
"""


class Check:
    def __init__(self, session):
        self.session = session
        self.failed = 0
        folder = session.path("xdg_data_home/qlyro")
        self.start_recorder()
        self.db = sqlite3.connect(f"file:{folder}/history.db?mode=ro", uri=True)

    def start_recorder(self):
        log = self.session.path("qlyro-recorder.log")
        starts = self.read(log).count("recording") if os.path.exists(log) else 0
        self.recorder = self.session.run(RECORDER)
        wait_for("the recorder", lambda: self.read(log).count("recording") > starts)

    @staticmethod
    def read(path):
        with open(path) as file:
            return file.read()

    def items(self):
        return self.db.execute("SELECT id, text FROM items ORDER BY copied DESC").fetchall()

    def formats(self):
        """The formats of the newest item."""
        query = "SELECT name, data FROM formats WHERE item = (SELECT id FROM items ORDER BY copied DESC LIMIT 1)"
        return dict(self.db.execute(query).fetchall())

    def report(self, name, passed):
        self.failed += not passed
        print(f"{self.session.kind:8} {'pass' if passed else 'FAIL'}  {name}", flush=True)

    def copy_until(self, name, keys, ready):
        """Repeats the keys, because an app takes a moment to open, until the newest item fits."""
        def attempt():
            for shortcut in keys:
                self.session.keys(*shortcut)
            time.sleep(0.4)
            formats = self.formats()
            return ready(formats) and formats
        try:
            found = wait_for(name, attempt, 25)
        except TimeoutError:
            found = None
        self.report(name, bool(found))
        return found

    def clipboard(self):
        """The format names on the clipboard, and its text."""
        reader = self.session.run(sys.executable, "-c", READ_CLIPBOARD, stdout=-1, text=True)
        return json.loads(reader.communicate(timeout=10)[0] or "[[], null]")

    def comes_back(self, name, wanted):
        before = len(self.items())
        try:
            wait_for(name, lambda: wanted in self.clipboard()[0], 5)
            self.report(name, len(self.items()) == before)
        except TimeoutError:
            self.report(name, False)

    def real_apps(self):
        select_and_copy = [("ctrl", "a"), ("ctrl", "c")]
        with open(self.session.path("note.txt"), "w") as file:
            file.write("gedit says नमस्ते\non two lines")
        app = self.session.run("gedit", "--standalone", "note.txt")
        self.copy_until("text from gedit", select_and_copy,
                        lambda f: f.get(TEXT) == "gedit says नमस्ते\non two lines".encode())
        self.session.stop(app)
        self.comes_back("gedit's own format after gedit closes", "application/x-gtk-text-buffer-rich-text")

        with open(self.session.path("open.txt"), "w") as file:
            file.write("open")
        app = self.session.run("gedit", "--standalone", "open.txt")
        self.copy_until("one line from gedit", select_and_copy, lambda f: f.get(TEXT) == b"open")
        before = self.items()
        self.set_private(True)
        for shortcut in [("ctrl", "a"), ("a",), ("enter",), ("b",), *select_and_copy]:
            self.session.keys(*shortcut)
        time.sleep(0.5)
        self.set_private(False)
        self.session.stop(app)
        self.stays_unsaved("two private lines from gedit are not saved, even after it closes", "a\nb", before)

        app = self.session.run("gedit", "--standalone", "note.txt")
        self.copy_until("a copy before a clear", select_and_copy, lambda f: b"gedit says" in f.get(TEXT, b""))
        self.change_settings(clear_every_minutes=1000, next_clear=1)
        self.copy_until("the timed clear leaves only the next copy", select_and_copy,
                        lambda f: b"gedit says" in f.get(TEXT, b"") and len(self.items()) == 1)
        self.clear()
        self.copy_until("the same copy again after a clear", select_and_copy, lambda f: b"gedit says" in f.get(TEXT, b""))
        self.clear()
        self.session.stop(app)
        self.stays_unsaved("a cleared copy stays cleared when its app closes", "gedit says नमस्ते\non two lines", [])

        app = self.session.run(
            "google-chrome", f"--user-data-dir={self.session.path('chrome')}", "--no-first-run", "--password-store=basic",
            f"--ozone-platform={self.session.kind}", "data:text/html,<b>Bold</b> page")
        self.copy_until("text with HTML from Chrome", select_and_copy,
                        lambda f: f.get(TEXT, b"").strip() == b"Bold page" and b"<b" in f.get("text/html", b""))
        self.session.stop(app)
        self.comes_back("Chrome's HTML after Chrome closes", "text/html")

        with open(self.session.path("cells.fods"), "w") as file:
            file.write(CELLS)
        self.session.env["SAL_USE_VCLPLUGIN"] = "gtk3"
        app = self.session.run("libreoffice", "--norestore", "--nologo", "--calc", "cells.fods")
        cells = self.copy_until("a cell from LibreOffice Calc", [("ctrl", "c")],
                                lambda f: f.get(TEXT, b"").strip() == b"21" and len(f) > 5)
        self.session.stop(app)
        own = next((name for name in cells or {} if "embed-source" in name), "")
        self.comes_back("Calc's own format after Calc closes", own)

    def exact_copies(self):
        app = self.session.run(sys.executable, os.path.join(HERE, "copier.py"))
        self.copy_until("text with HTML from a GTK 4 app", [("1",)],
                        lambda f: f == {TEXT: "GTK 4 नमस्ते 🎉".encode(), "text/html": b"<b>GTK 4</b>"})
        self.copy_until("a picture", [("2",)],
                        lambda f: list(f) == ["image/png"] and f["image/png"].startswith(b"\x89PNG"))
        self.copy_until("a file", [("3",)], lambda f: len(f) == 3 and f["text/uri-list"] == b"file:///etc/hostname\r\n")
        self.session.keys("5")
        time.sleep(2)
        quick = {text for _, text in self.items() if text.startswith("quick ")}
        self.report(f"50 copies 20 ms apart ({len(quick)} saved)", len(quick) == 50)

        before = self.items()
        self.session.keys("4")
        time.sleep(0.5)
        self.session.stop(app)
        self.stays_unsaved("a password is not saved, even after its app closes", "hunter2", before)

        app = self.session.run(sys.executable, os.path.join(HERE, "copier.py"))
        self.copy_until("a repeated copy moves to the top", [("1",)],
                        lambda f: "text/html" in f and len(self.items()) == len(before))
        before = self.items()
        self.set_private(True)
        self.session.keys("3")
        time.sleep(0.5)
        self.set_private(False)
        self.session.stop(app)
        self.stays_unsaved("a private copy is not saved, even after its app closes", "/etc/hostname", before)

    def leftovers(self):
        """What GNOME offers after an app closes, for copies that are not plain text."""
        def is_drawing(formats):
            return set(formats) == {"image/png", "image/svg+xml"}

        app = self.session.run(sys.executable, os.path.join(HERE, "copier.py"))
        self.copy_until("a drawing", [("0",)], is_drawing)
        self.session.stop(app)
        self.comes_back("all formats of the drawing after its app closes", "image/png")

        app = self.session.run(sys.executable, os.path.join(HERE, "copier.py"))
        self.copy_until("the next copy after the drawing", [("1",)], lambda f: "text/html" in f)
        before = self.items()
        self.set_private(True)
        self.session.keys("0")
        time.sleep(0.5)
        self.set_private(False)
        self.session.stop(app)
        self.stays_unsaved("a private drawing is not saved, even after its app closes", "image/svg+xml", before)

        app = self.session.run(sys.executable, os.path.join(HERE, "copier.py"))
        self.copy_until("the next copy after a private one", [("2",)], lambda f: list(f) == ["image/png"])
        before = self.items()
        self.session.keys("9")
        time.sleep(0.5)
        self.session.stop(app)
        self.stays_unsaved("a password in an old text format is not saved either", "text/plain", before)

    def over_the_limit(self):
        def copy_too_much():
            log = self.session.path("qlyro-recorder.log")
            skipped = self.read(log).count("skipped")
            self.session.keys("8")
            wait_for("the skip", lambda: self.read(log).count("skipped") > skipped)

        self.change_settings(max_copy_mb=5)
        app = self.session.run(sys.executable, os.path.join(HERE, "copier.py"))
        self.copy_until("a small copy under a lower limit", [("1",)], lambda f: "text/html" in f)
        copy_too_much()
        self.session.keys("2")
        time.sleep(0.5)
        self.report("a picture right after a copy over the limit", list(self.formats()) == ["image/png"])
        before = self.items()
        copy_too_much()
        self.session.stop(app)
        kept = "over the limit.\n" * (4 * 65536)
        self.stays_unsaved("what GNOME keeps of a copy over the limit is not saved", kept, before)
        self.change_settings(max_copy_mb=200)

    def ignored_apps(self):
        vault = self.session.path("vault.py")
        with open(vault, "w") as file:
            file.write(COPY_AND_QUIT)
        python = os.path.realpath("/usr/bin/python3")
        self.ignored_while_active()
        self.ignore(f"/usr/bin/gedit\tgedit\n{python} {vault}\tVault")
        time.sleep(0.3)

        with open(self.session.path("ignored.txt"), "w") as file:
            file.write("from an ignored app")
        before = self.items()
        app = self.session.run("gedit", "--standalone", "ignored.txt")
        for _ in range(5):
            time.sleep(1)
            self.session.keys("ctrl", "a")
            self.session.keys("ctrl", "c")
        self.report("copies from an ignored app are not saved", self.items() == before)
        self.session.stop(app)
        self.stays_unsaved("not even after it closes", "from an ignored app", before)

        for wait in (0, 5, 50, 500):
            before = self.items()
            x11 = {**self.session.env, "GDK_BACKEND": "x11"}
            self.session.run("/usr/bin/python3", vault, f"vault {wait}", str(wait), env=x11).wait()
            time.sleep(0.8)
            self.report(f"an ignored app that closes {wait} ms after its copy", self.items() == before)

        app = self.session.run(sys.executable, os.path.join(HERE, "copier.py"))
        self.copy_until("a copy from an app that is not ignored", [("1",)],
                        lambda f: "text/html" in f and self.items() != before)
        self.session.stop(app)

    def ignored_while_active(self):
        """Nothing tells about an app that was active before, so the recorder has to ask for it."""
        # A frozen app makes the answer slow.
        frozen = self.session.run("/usr/bin/python3", "-c", "import gi; gi.require_version('Gtk', '3.0'); "
                                  "from gi.repository import Gtk; Gtk.Window(title='Frozen').show_all(); Gtk.main()")
        time.sleep(1)
        frozen.send_signal(signal.SIGSTOP)
        with open(self.session.path("early.txt"), "w") as file:
            file.write("before the app is ignored")
        app = self.session.run("gedit", "--standalone", "early.txt")
        self.copy_until("a copy before its app is ignored", [("ctrl", "a"), ("ctrl", "c")],
                        lambda f: f.get(TEXT) == b"before the app is ignored")
        self.session.keys("a")
        before = self.items()
        self.ignore("/usr/bin/gedit\tgedit")
        self.session.keys("ctrl", "a")
        self.session.keys("ctrl", "c")
        time.sleep(1.5)
        self.stays_unsaved("a copy right after its app is ignored is not saved", "a", before)
        frozen.send_signal(signal.SIGCONT)
        self.session.stop(app)
        self.session.stop(frozen)
        self.ignore("")

    def ignore(self, apps):
        self.change_settings(ignored=apps)
        with socket.socket(socket.AF_UNIX) as recorder:
            recorder.connect(self.session.path("xdg_data_home/qlyro/recorder.sock"))
            recorder.sendall(b"settings\n")

    def stays_unsaved(self, name, offered, before):
        """The offered text or format must be on the clipboard, or the copy never happened."""
        time.sleep(0.8)
        names, text = self.clipboard()
        there = offered in names or offered == (text or "").replace("\r\n", "\n")
        self.report(name, there and self.items() == before)

    def set_private(self, on):
        self.change_settings(private=int(on))

    def change_settings(self, **values):
        with sqlite3.connect(self.session.path("xdg_data_home/qlyro/history.db"), isolation_level="IMMEDIATE") as db:
            db.executemany("INSERT OR REPLACE INTO settings (name, value) VALUES (?, ?)", values.items())

    def clear(self):
        """The search index stays, because this Python cannot open it."""
        with sqlite3.connect(self.session.path("xdg_data_home/qlyro/history.db"), isolation_level="IMMEDIATE") as db:
            db.execute("PRAGMA foreign_keys = ON")
            db.execute("DELETE FROM items")
            db.execute("DELETE FROM words")

    def large_app(self, line, key):
        """GTK 4 cannot send this much on X11, so a GTK 3 app does it there, without a key."""
        if self.session.kind == "wayland":
            return self.session.run(sys.executable, os.path.join(HERE, "copier.py")), [(key,)]
        code = ("import gi; gi.require_version('Gtk', '3.0'); from gi.repository import Gtk, Gdk;"
                f"Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD).set_text({line!r} * (100 * 65536), -1); Gtk.main()")
        return self.session.run(sys.executable, "-c", code), []

    def large_copy(self):
        line = "0123456789abcde\n"
        app, keys = self.large_app(line, "6")
        self.copy_until("100 MB of text", keys, lambda f: f.get(TEXT) == line.encode() * (100 * 65536))
        before = self.items()
        self.session.stop(app)
        time.sleep(1.5)
        whole = self.clipboard()[1] == line * (100 * 65536)
        self.report("all 100 MB come back after the app closes", whole and self.items() == before)

    def kill_during_a_save(self):
        line = "a second copy..\n"
        before = self.items()
        def written():
            return int(self.read(f"/proc/{self.recorder.pid}/io").split("wchar:")[1].split()[0])
        start = written()
        app, keys = self.large_app(line, "7")
        presses = itertools.count()
        def saving():
            # The app takes a moment to open, so the key is pressed again until it copies.
            if keys and next(presses) % 20 == 0:
                self.session.keys(*keys[0])
            return self.happens_soon(lambda: written() > start + 20_000_000)
        wait_for("the save", saving)
        self.session.stop(self.recorder)
        intact = self.db.execute("PRAGMA integrity_check").fetchone()[0] == "ok"
        self.report("a kill in the middle of a save damages nothing", intact and self.items() == before)
        self.start_recorder()
        self.copy_until("the copy being saved is there after a restart", [],
                        lambda f: f.get(TEXT) == line.encode() * (100 * 65536) and self.items()[1:] == before)
        self.session.stop(app)

    @staticmethod
    def happens_soon(ready):
        """Looks often for 50 ms, because a save takes only about 200 ms."""
        end = time.monotonic() + 0.05
        while time.monotonic() < end:
            if ready():
                return True
        return False

    def idle_cost(self):
        """Runs after the large copies, whose memory must be free again once something else is copied."""
        app = self.session.run(sys.executable, os.path.join(HERE, "copier.py"))
        self.copy_until("a small copy after the large ones", [("1",)], lambda f: "text/html" in f)
        self.session.stop(app)
        time.sleep(1)
        def cpu_ticks():
            fields = self.read(f"/proc/{self.recorder.pid}/stat").rsplit(")", 1)[1].split()
            return int(fields[11]) + int(fields[12])
        before = cpu_ticks()
        time.sleep(5)
        used = (cpu_ticks() - before) * 1000 // os.sysconf("SC_CLK_TCK")
        status = self.read(f"/proc/{self.recorder.pid}/status")
        memory = int(next(line for line in status.splitlines() if line.startswith("VmRSS")).split()[1]) // 1024
        self.report(f"idle: {used} ms of CPU in 5 s, {memory} MB of memory", used <= 10 and memory < 100)


def main():
    failed = 0
    for kind in sys.argv[1:] or ["x11", "wayland"]:
        with Session(kind) as session:
            check = Check(session)
            check.exact_copies()
            check.leftovers()
            check.over_the_limit()
            check.real_apps()
            check.large_copy()
            check.kill_during_a_save()
            check.ignored_apps()
            check.idle_cost()
            failed += check.failed
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
