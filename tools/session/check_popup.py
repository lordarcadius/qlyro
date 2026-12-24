#!/usr/bin/python3
"""Uses the app with keys and mouse in hidden GNOME sessions: check_popup.py [x11] [wayland] [HISTORY.db]

With the path of a large history, it only times how fast the release build opens the popup with it.
"""
import base64
import json
import os
import re
import shutil
import sqlite3
import statistics
import subprocess
import sys
import time

from PIL import Image

from session import Session, wait_for

HERE = os.path.dirname(os.path.abspath(__file__))
TARGET = os.path.join(HERE, "../../target")
TEXT = "text/plain;charset=utf-8"
MEDIA_KEYS = "org.gnome.settings-daemon.plugins.media-keys"
KEY_FOLDER = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/"
LIGHT, DARK = (0xFC, 0xFD, 0xFD), (0x1B, 0x1D, 0x20)
# Inside the search field of the popup, and outside of the popup.
PANEL, OUTSIDE = (1000, 290), (300, 900)
# On Wayland, GNOME shows a screen sharing icon next to it while the check runs.
BAR_ICON = {"x11": (1812, 14), "wayland": (1782, 14)}
# Nobody presses the next key sooner after a shortcut.
REACTION = 0.1
# Wayland lets an app read the clipboard only while its window has the focus.
READ_CLIPBOARD = """
import base64, gi, json; gi.require_version("Gtk", "3.0"); from gi.repository import Gtk, Gdk
def read(window, _):
    clipboard = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
    names = [t.name() for t in clipboard.wait_for_targets()[1] or [] if "/" in t.name()]
    data = {n: clipboard.wait_for_contents(Gdk.atom_intern(n, False)) for n in names}
    print(json.dumps({n: base64.b64encode(d.get_data()).decode() for n, d in data.items() if d})); Gtk.main_quit()
window = Gtk.Window(title="Reader"); window.connect("focus-in-event", read); window.show_all(); window.present(); Gtk.main()
"""


def picture(colour, size):
    path = f"/dev/shm/qlyro-picture-{os.getpid()}.png"
    Image.new("RGB", size, colour).save(path)
    with open(path, "rb") as file:
        data = file.read()
    os.remove(path)
    return data


class Check:
    def __init__(self, session, build="debug", history=None):
        self.session = session
        self.build = os.path.join(TARGET, build)
        self.failed = 0
        self.folder = session.path("xdg_data_home/qlyro")
        os.mkdir(self.folder, 0o700)
        if history:
            shutil.copy(history, self.folder + "/history.db")
        session.env["G_MESSAGES_DEBUG"] = "qlyro"
        self.recorder = session.run(self.build + "/qlyro-recorder")
        wait_for("the recorder", lambda: os.path.exists(self.folder + "/recorder.sock"))
        self.db = sqlite3.connect(f"file:{self.folder}/history.db?mode=ro", uri=True)
        self.messages = open(session.path("messages.log"), "wb")
        session.run("dbus-monitor", "--session", "interface='org.freedesktop.Notifications',member='Notify'",
                    stdout=self.messages)

    # What the person sees and does

    def start(self, *command):
        log = open(self.session.path("app.log"), "ab")
        self.app = self.session.run(self.build + "/qlyro", *command, stdout=log, stderr=log)

    def pixel(self, place):
        path = self.session.path("screen.png")
        self.session.screenshot(path)
        with Image.open(path) as image:
            return image.convert("RGB").getpixel(place)

    def is_open(self):
        """Reads the app's log, because on X11 a screenshot takes the focus away for a moment."""
        with open(self.session.path("app.log"), errors="replace") as file:
            log = file.read()
        return log.count("popup shown") > log.count("popup hidden")

    def open(self):
        self.session.keys("super", "v")
        wait_for("the popup", self.is_open, 5)
        time.sleep(REACTION)

    def closes(self):
        try:
            return wait_for("the popup to close", lambda: not self.is_open(), 3)
        except TimeoutError:
            return False

    def type(self, text):
        for letter in text:
            self.session.keys({" ": "space"}.get(letter, letter))

    def press(self, *keys):
        for key in keys:
            self.session.keys(*key.split("+"))

    def choose_in_bar(self, place):
        """Clicks the bar icon and goes down to a place in its menu."""
        self.session.click(*BAR_ICON[self.session.kind])
        time.sleep(0.5)
        self.press(*["down"] * place, "enter")
        time.sleep(0.4)

    # What the programs did

    def copy(self, formats):
        if isinstance(formats, str):
            formats = {TEXT: formats.encode()}
        line = json.dumps({name: base64.b64encode(data).decode() for name, data in formats.items()})
        before = self.newest()
        self.copier.stdin.write(line + "\n")
        self.copier.stdin.flush()
        self.copier.stdout.readline()
        return before

    def save(self, formats):
        before = self.copy(formats)
        wait_for("the copy", lambda: self.newest() != before, 10)

    def newest(self):
        return self.db.execute("SELECT max(copied) FROM items").fetchone()

    def items(self):
        """The texts of the items that are not removed: pinned ones, then the others from new to old."""
        shown = "FROM items WHERE id NOT IN (SELECT id FROM removed) AND pinned IS"
        pinned = self.db.execute(f"SELECT text {shown} NOT NULL ORDER BY pinned").fetchall()
        recent = self.db.execute(f"SELECT text {shown} NULL ORDER BY copied DESC").fetchall()
        return [text for text, in pinned], [text for text, in recent]

    def clipboard(self):
        reader = self.session.run(sys.executable, "-c", READ_CLIPBOARD, stdout=-1, text=True)
        found = json.loads(reader.communicate(timeout=10)[0] or "{}")
        return {name: base64.b64decode(data) for name, data in found.items()}

    def holds(self, text, plain_only=None):
        """Whether the clipboard gets this text, and an HTML format too or not."""
        def right():
            found = self.clipboard()
            fits = plain_only is None or ("text/html" in found) != plain_only
            return found.get(TEXT, b"").decode() == text and fits
        try:
            return wait_for("the clipboard", right, 5)
        except TimeoutError:
            return False

    def told(self, *words):
        """Whether a notification with these words was sent."""
        return self.becomes(lambda: all(self.in_messages(word) for word in words))

    def in_messages(self, word):
        with open(self.session.path("messages.log"), errors="replace") as file:
            return word in file.read()

    def setting(self, schema, key):
        command = ["gsettings", "get", schema, key]
        return subprocess.run(command, env=self.session.env, capture_output=True, text=True, check=True).stdout.strip()

    def becomes(self, check):
        try:
            return bool(wait_for("a change", check, 5))
        except TimeoutError:
            return False

    def report(self, name, passed):
        self.failed += not passed
        print(f"{self.session.kind:8} {'pass' if passed else 'FAIL'}  {name}", flush=True)
        if not passed:
            os.makedirs(os.path.join(TARGET, "check"), exist_ok=True)
            self.session.screenshot(os.path.realpath(
                os.path.join(TARGET, "check", re.sub(r"\W+", "-", f"{self.session.kind} {name}")[:80] + ".png")))

    # The checks

    def setup(self):
        own = KEY_FOLDER + "custom0/"
        mark = self.session.path("own-shortcut")
        self.session.set(MEDIA_KEYS, "custom-keybindings", f"['{own}']")
        for key, value in (("name", "Mine"), ("binding", "<Super>c"), ("command", f"touch {mark}")):
            self.session.set(f"{MEDIA_KEYS}.custom-keybinding:{own}", key, value)
        self.session.start_shortcuts()
        shell_keys = ("org.gnome.shell.keybindings", "toggle-message-tray")
        before = self.setting(*shell_keys)
        self.start()
        wait_for("the setup window", lambda: "qlyro-recorder.service" in self.session.started)
        time.sleep(1.5)
        self.report("nothing changes before setup is finished", self.setting(*shell_keys) == before
                    and self.setting(MEDIA_KEYS, "custom-keybindings") == f"['{own}']" and not self.session.enabled)
        self.press("enter")
        paths = lambda: self.setting(MEDIA_KEYS, "custom-keybindings")
        self.report("setup adds five shortcuts and keeps the person's own",
                    self.becomes(lambda: paths().count("qlyro-") == 5 and own in paths()))
        self.report("GNOME's notifications stay on Super M", self.setting(*shell_keys) == "['<Super>m']")
        self.report("both programs start at login", self.becomes(
            lambda: self.session.enabled == {"qlyro.service", "qlyro-recorder.service"}))
        time.sleep(0.5)
        self.press("super+c")
        self.report("the person's own shortcut still works", self.becomes(lambda: os.path.exists(mark)))
        self.copier = self.session.run(sys.executable, os.path.join(HERE, "copies.py"), stdin=-1, stdout=-1, text=True,
                                       env=self.session.env | {"GDK_BACKEND": "x11"})

    def popup(self):
        self.save({TEXT: b"budget for friday", "text/html": b"<b>budget</b> for friday"})
        self.save("a_b_c snake")
        self.save("udget, for a lost first letter")
        self.save("newest text")
        self.press("super+v")
        time.sleep(REACTION)
        self.type("budget")
        time.sleep(0.3)
        self.press("enter")
        self.report("the popup takes typing at once, and Enter copies all formats", self.holds("budget for friday", False))
        self.report("a copied item keeps its place", self.items()[1][0] == "newest text")
        self.open()
        self.press("esc")
        self.report("Esc closes the popup", self.closes())
        self.open()
        self.session.click(*OUTSIDE)
        self.report("a click outside closes the popup", self.closes())
        self.open()
        self.press("super+v")
        self.report("the shortcut also closes the popup", self.closes())
        time.sleep(1)
        held = []
        for seconds in (0.6, 0.6, 1.2, 1.2):
            self.session.hold("super")
            self.session.hold("v")
            time.sleep(seconds)
            self.session.release("v")
            self.session.release("super")
            time.sleep(0.3)
            held.append(self.is_open())
            time.sleep(1)
        self.report("holding the shortcut opens or closes the popup once", held == [True, False] * 2)
        self.open()
        self.type("budget")
        time.sleep(0.3)
        self.press("shift+enter")
        self.report("Shift Enter copies only the plain text", self.holds("budget for friday", True))
        self.open()
        self.press("down", "down", "enter")
        self.report("the arrow keys choose an item", self.holds("a_b_c snake"))
        self.open()
        self.session.click(900, 397)
        self.report("a click copies an item", self.holds("newest text"))
        self.open()
        self.type("budgte")
        time.sleep(0.4)
        self.press("enter")
        self.report("a mistyped search finds the item", self.holds("budget for friday"))

    def pins(self):
        self.open()
        self.type("snake")
        time.sleep(0.3)
        self.press("ctrl+p")
        self.report("Ctrl P pins an item", self.becomes(lambda: self.items()[0] == ["a_b_c snake"]))
        self.press("esc", "esc")
        self.set(max_items=2)
        for text in ("one", "two", "three"):
            self.save(text)
        self.report("a pinned item outlives the limit",
                    self.becomes(lambda: self.items() == (["a_b_c snake"], ["three", "two"])))
        self.set(max_items=10000)
        self.open()
        self.type("snake")
        time.sleep(0.3)
        self.press("enter")
        self.report("a pinned item can be found and copied", self.holds("a_b_c snake"))

    def removing(self):
        self.open()
        self.press("delete")
        self.report("Delete removes an item", self.becomes(lambda: self.items()[1] == ["two"]))
        self.press("ctrl+z")
        self.report("Ctrl Z brings it back", self.becomes(lambda: self.items()[1] == ["three", "two"]))
        self.press("up", "delete")
        gone = lambda: self.db.execute("SELECT count(*) FROM items WHERE text = 'three'").fetchone() == (0,)
        self.becomes(lambda: self.items()[1] == ["two"])
        still_there = not gone()
        self.session.stop(self.app)
        os.remove(self.session.path("app.log"))
        self.start("--background")
        self.report("a removed item does not come back after a crash", still_there and self.becomes(gone))
        time.sleep(0.5)
        self.open()
        self.press("delete")
        self.becomes(lambda: self.items()[1] == [])
        self.report("a removed item is deleted for good after a while", bool(wait_for(
            "the end of undo", lambda: self.db.execute("SELECT count(*) FROM items").fetchone() == (1,), 15)))
        self.press("esc")
        self.closes()

    def clearing(self):
        self.save("before the clear")
        self.press("ctrl+f10")
        time.sleep(0.6)
        self.press("esc")
        time.sleep(0.3)
        self.report("clear asks first", self.items() == (["a_b_c snake"], ["before the clear"]))
        self.press("ctrl+f10")
        time.sleep(0.6)
        self.press("enter")
        self.report("clear leaves the pinned items", self.becomes(lambda: self.items() == (["a_b_c snake"], [])))
        self.report("clear tells about it", self.told("History cleared", "Your pinned or tagged item stays."))
        self.session.move(960, 70)
        time.sleep(0.8)
        self.session.click(960, 128)
        self.report("Undo in the notification brings all back",
                    self.becomes(lambda: self.items()[1] == ["before the clear"]))

    def shortcuts(self):
        for text in ("first", "second", "third"):
            self.save(text)
        self.press("ctrl+f11")
        self.report("the shortcut for the previous item", self.holds("second") and self.told("Item 2 of 5"))
        self.press("ctrl+f11")
        self.becomes(lambda: self.in_messages("Item 3 of 5"))
        self.press("ctrl+f12")
        self.report("the shortcut for the next item", self.holds("second"))
        self.press("ctrl+f8")
        on = self.told("Private mode is on")
        self.copy("a private text")
        time.sleep(0.6)
        saved = "a private text" in self.items()[1]
        self.press("ctrl+f8")
        self.report("the shortcut for private mode", on and not saved and self.told("Private mode is off"))

    def previews(self):
        self.save({"image/png": picture((200, 30, 30), (1600, 900))})
        self.open()
        self.press("space")
        # Just inside the panel's top edge, and just above it.
        edges = lambda: (self.pixel((960, 275)) in (LIGHT, DARK), self.pixel((960, 268)) in (LIGHT, DARK))
        self.report("Space shows a picture large, and the panel keeps its size",
                    self.becomes(lambda: self.pixel((960, 540)) == (200, 30, 30)) and edges() == (True, False))
        self.press("esc", "esc")
        still_open = not self.closes()
        self.report("Esc leaves the preview, then the popup", not still_open)
        self.save("a very long line " * (100 * 65536))
        self.open()
        start = time.monotonic()
        self.press("space", "down", "up", "esc", "esc")
        closed = self.closes()
        took = time.monotonic() - start
        self.report(f"a preview of 107 MB of text does not block the popup ({took:.1f} s)", closed and took < 1.5)

    def bar(self):
        for text in ("for the bar", "under_scores_here", "last one"):
            self.save(text)
        time.sleep(0.5)
        self.choose_in_bar(1)
        opened = self.becomes(self.is_open)
        self.type("bar")
        time.sleep(0.3)
        self.press("enter")
        self.report("the bar menu opens the popup, ready for typing", opened and self.holds("for the bar"))
        # Open Qlyro, one pinned item, then the recent ones.
        self.choose_in_bar(4)
        self.report("a click in the bar menu copies an item", self.holds("under_scores_here"))

    def controls(self):
        """Reaches every button of the popup with the Tab key."""
        for text in ("Alpha case", "alpha case", "code 123", "code abc"):
            self.save(text)
        back = "shift+tab"
        self.open()
        self.press("shift+a", *"lpha", "tab", "space", back)
        time.sleep(0.3)
        self.press("enter")
        self.report("match case works with keys", self.holds("Alpha case"))
        self.open()
        self.press(*"code.1", "tab", "tab", "space", back, back)
        time.sleep(0.3)
        self.press("enter")
        self.report("regex search works with keys", self.holds("code 123"))
        private = lambda: self.stored("private")
        self.open()
        self.press("tab", "tab", "tab", "space")
        on = self.becomes(lambda: private() == 1)
        self.press("space")
        self.report("the private button works with keys", on and self.becomes(lambda: private() == 0))
        before = self.items()
        self.press("tab", "enter")
        time.sleep(0.3)
        self.press("esc")
        time.sleep(0.3)
        asked = self.items() == before
        # Cancel gives the focus back to the search field.
        self.press("tab", "tab", "tab", "tab", "enter")
        time.sleep(0.3)
        self.press("enter")
        cleared = self.becomes(lambda: self.items() == (before[0], []))
        self.press("ctrl+z")
        self.report("the clear button works with keys, and Ctrl Z brings all back",
                    asked and cleared and self.becomes(lambda: self.items() == before))
        self.press("esc")
        self.closes()

    def settings(self):
        opening = f"{MEDIA_KEYS}.custom-keybinding:{KEY_FOLDER}qlyro-open/"
        paths = self.setting(MEDIA_KEYS, "custom-keybindings")
        kept = lambda: (self.setting(MEDIA_KEYS, "custom-keybindings") == paths
                        and self.setting("org.gnome.shell.keybindings", "toggle-message-tray") == "['<Super>m']")

        def change(keys, theme):
            """Goes through the window from the shortcut to the theme, and saves."""
            # Settings is the last line of the menu, and the arrow keys stop there.
            self.choose_in_bar(30)
            time.sleep(1)
            self.press("tab", "space")
            time.sleep(0.2)
            self.press(keys)
            self.press("tab", "space", "tab", "space", *["tab"] * theme, "space")
            time.sleep(0.3)
            self.session.screenshot(self.session.path("settings.png"))
            self.press(*["shift+tab"] * (theme + 3), "enter")

        change("ctrl+alt+b", theme=3)
        self.report("Settings changes the shortcut and keeps the others", self.becomes(
            lambda: self.setting(opening, "binding") == "'<Control><Alt>b'") and kept())
        self.report("Settings stores notifications and the theme", self.becomes(
            lambda: (self.stored("notify"), self.stored("theme")) == (1, 2)))
        self.report("Settings turns the start at login off", self.becomes(lambda: self.session.enabled == set()))
        time.sleep(0.5)
        self.press("super+v")
        time.sleep(0.7)
        old = self.is_open()
        self.press("ctrl+alt+b")
        self.report("only the new shortcut opens the popup, in the new theme",
                    self.becomes(self.is_open) and not old and self.becomes(lambda: self.pixel(PANEL) == DARK))
        self.press("esc")
        self.closes()
        change("super+v", theme=1)
        self.report("Settings changes everything back", self.becomes(
            lambda: self.setting(opening, "binding") == "'<Super>v'" and self.stored("theme") == 0
            and self.stored("notify") == 0 and len(self.session.enabled) == 2) and kept())
        time.sleep(0.5)

    def themes(self):
        colours = []
        for scheme in ("prefer-dark", "default"):
            self.session.set("org.gnome.desktop.interface", "color-scheme", f"'{scheme}'")
            time.sleep(0.4)
            self.open()
            colours.append(self.pixel(PANEL))
            self.press("esc")
            self.closes()
        self.report("the popup follows the desktop's light and dark style", colours == [DARK, LIGHT])
        self.set(theme=2)
        time.sleep(0.4)
        self.open()
        self.report("a chosen theme wins", self.pixel(PANEL) == DARK)
        self.press("esc")
        self.closes()

    def notifications(self):
        quiet = not self.in_messages('string "Copied"')
        self.set(notify=1)
        time.sleep(0.3)
        self.save("tell me about this")
        self.report("a notification for each copy, only when chosen",
                    quiet and self.told('string "Copied"', "tell me about this"))
        password = {TEXT: b"hunter2", "x-kde-passwordManagerHint": b"secret"}
        self.copy(password)
        time.sleep(0.8)
        logs = "".join(open(self.session.path(name), errors="replace").read()
                       for name in ("messages.log", "app.log", "qlyro-recorder.log"))
        self.report("a password is in no notification and no log", "hunter2" not in logs)
        self.session.stop(self.recorder)
        self.open()
        self.press("enter")
        self.report("a missing recorder is reported", self.told("Not copied"))

    def stored(self, name):
        found = self.db.execute("SELECT value FROM settings WHERE name = ?", (name,)).fetchone()
        return found and found[0]

    def set(self, **values):
        with sqlite3.connect(self.folder + "/history.db", isolation_level="IMMEDIATE") as db:
            db.executemany("INSERT OR REPLACE INTO settings (name, value) VALUES (?, ?)", values.items())

    def run(self):
        for part in (self.setup, self.popup, self.pins, self.removing, self.clearing, self.shortcuts, self.previews,
                     self.bar, self.controls, self.settings, self.themes, self.notifications):
            part()

    def speed(self, rounds=20):
        """From the key press to the first drawn picture of the popup."""
        self.set(setup_done=1)
        self.session.set(MEDIA_KEYS, "custom-keybindings", f"['{KEY_FOLDER}custom0/']")
        for key, value in (("name", "Qlyro"), ("binding", "<Super>v"), ("command", f"{self.build}/qlyro open")):
            self.session.set(f"{MEDIA_KEYS}.custom-keybinding:{KEY_FOLDER}custom0/", key, value)
        self.session.set("org.gnome.shell.keybindings", "toggle-message-tray", "['<Super>m']")
        self.session.start_shortcuts()
        self.start("--background")
        time.sleep(2)
        times = []
        with open(self.session.path("app.log")) as log:
            for _ in range(rounds):
                self.session.hold("super")
                pressed = time.monotonic() * 1000
                self.press("v")
                found = wait_for("the first frame", lambda: re.search(r"popup shown at (\d+)", log.read()), 5)
                self.session.release("super")
                times.append(int(found[1]) / 1000 - pressed)
                time.sleep(0.1)
                self.press("esc")
                time.sleep(0.2)
        median = statistics.median(times)
        self.report(f"the popup opens in {median:.0f} ms, at most {max(times[1:]):.0f} ms, the first time {times[0]:.0f} ms",
                    median <= 50)


def main():
    kinds = [kind for kind in sys.argv[1:] if kind in ("x11", "wayland")] or ["x11", "wayland"]
    history = next((path for path in sys.argv[1:] if path.endswith(".db")), None)
    failed = 0
    for kind in kinds:
        with Session(kind) as session:
            check = Check(session, "release", history) if history else Check(session)
            try:
                check.speed() if history else check.run()
            except BaseException:
                print(app_log(session))
                raise
            failed += check.failed
    sys.exit(f"{failed} failed" if failed else 0)


def app_log(session):
    with open(session.path("app.log"), errors="replace") as file:
        return file.read()[-2000:]


main()
