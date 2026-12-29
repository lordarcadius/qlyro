"""What the checks of the popup and of the window share: they use the app with keys and mouse in a hidden session."""
import base64
import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import time

from PIL import Image

from session import LEFT, Session, wait_for

HERE = os.path.dirname(os.path.abspath(__file__))
TARGET = os.path.join(HERE, "../../target")
TEXT = "text/plain;charset=utf-8"
MEDIA_KEYS = "org.gnome.settings-daemon.plugins.media-keys"
KEY_FOLDER = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/"
LIGHT, DARK = (0xFC, 0xFD, 0xFD), (0x1B, 0x1D, 0x20)
# The middle of the bar icon. On Wayland, GNOME shows a screen sharing icon next to it while the check runs.
BAR_ICON = {"x11": (1810, 16), "wayland": (1782, 16)}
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


class AppCheck:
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
        session.run("dbus-monitor", "--session", "destination='org.freedesktop.Notifications',member='Notify'",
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
        self.wait_for_popup()

    def open_from_bar(self):
        self.click_bar_icon()
        self.wait_for_popup()

    def wait_for_popup(self):
        wait_for("the popup", self.is_open, 5)
        time.sleep(REACTION)

    def closes(self):
        try:
            return wait_for("the popup to close", lambda: not self.is_open(), 3)
        except TimeoutError:
            return False

    def type(self, text):
        for letter in text:
            shift = ["shift"] if letter.isupper() or letter == "_" else []
            self.session.keys(*shift, {" ": "space", "_": "-"}.get(letter, letter.lower()))

    def press(self, *keys):
        for key in keys:
            self.session.keys(*key.split("+"))

    def click_bar_icon(self, button=LEFT):
        self.session.click(*BAR_ICON[self.session.kind], button)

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
        self.start_copier()

    def start_copier(self):
        self.copier = self.session.run(sys.executable, os.path.join(HERE, "copies.py"), stdin=-1, stdout=-1, text=True,
                                       env=self.session.env | {"GDK_BACKEND": "x11"})

    def stored(self, name):
        found = self.db.execute("SELECT value FROM settings WHERE name = ?", (name,)).fetchone()
        return found and found[0]

    def set(self, **values):
        with sqlite3.connect(self.folder + "/history.db", isolation_level="IMMEDIATE") as db:
            db.executemany("INSERT OR REPLACE INTO settings (name, value) VALUES (?, ?)", values.items())


def run(kinds, check):
    """Runs `check` in a new session of each kind. It returns how many of its checks failed."""
    failed = 0
    for kind in kinds:
        with Session(kind) as session:
            try:
                failed += check(session)
            except BaseException:
                print(app_log(session))
                raise
    sys.exit(f"{failed} failed" if failed else 0)


def chosen_kinds():
    return [kind for kind in sys.argv[1:] if kind in ("x11", "wayland")] or ["x11", "wayland"]


def app_log(session):
    with open(session.path("app.log"), errors="replace") as file:
        return file.read()[-2000:]
