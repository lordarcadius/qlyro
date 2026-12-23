#!/usr/bin/python3
"""Runs the recorder with real apps in hidden GNOME sessions: check_recorder.py [x11] [wayland]"""
import json
import os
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


class Check:
    def __init__(self, session):
        self.session = session
        self.failed = 0
        folder = session.path("xdg_data_home/qlyro")
        self.recorder = session.run(RECORDER)
        wait_for("the recorder", lambda: "recording" in self.read(session.path("qlyro-recorder.log")))
        self.db = sqlite3.connect(f"file:{folder}/history.db?mode=ro", uri=True)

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

    def stays_unsaved(self, name, text, before):
        """The text must be on the clipboard, or the copy never happened."""
        time.sleep(0.8)
        self.report(name, (self.clipboard()[1] or "").replace("\r\n", "\n") == text and self.items() == before)

    def set_private(self, on):
        with sqlite3.connect(self.session.path("xdg_data_home/qlyro/history.db"), isolation_level="IMMEDIATE") as db:
            db.execute("INSERT OR REPLACE INTO settings (name, value) VALUES ('private', ?)", (int(on),))

    def large_copy(self):
        """GTK 4 cannot send this much on X11, so a GTK 3 app does it there."""
        if self.session.kind == "wayland":
            app = self.session.run(sys.executable, os.path.join(HERE, "copier.py"))
            keys = [("6",)]
        else:
            code = ("import gi; gi.require_version('Gtk', '3.0'); from gi.repository import Gtk, Gdk;"
                    "Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD).set_text('0123456789abcde\\n' * (100 * 65536), -1); Gtk.main()")
            app = self.session.run(sys.executable, "-c", code)
            keys = []
        self.copy_until("100 MB of text", keys,
                        lambda f: f.get(TEXT) == b"0123456789abcde\n" * (100 * 65536))
        self.session.stop(app)

    def idle_cost(self):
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
            check.real_apps()
            check.large_copy()
            check.idle_cost()
            failed += check.failed
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
