#!/usr/bin/python3
"""Uses the app's window with keys and mouse in hidden GNOME sessions: check_window.py [x11] [wayland]"""
import os
import re
import sqlite3
import sys
import time

from app_check import (DARK, HERE, KEY_FOLDER, LIGHT, MEDIA_KEYS, REACTION, TEXT, AppCheck, chosen_kinds, picture,
                       run)
from controls import Controls
from packagekit import ADDRESS
from session import RIGHT, wait_for

# Below the text of a short item, the first two rows of the list, and the slider and the end of its scroll bar.
DETAIL, FIRST_ROW, SECOND_ROW, SLIDER, LIST_END = (1200, 700), (838, 283), (838, 330), (1011, 285), (1011, 830)
LAST_ROW = (838, 786)
# The dot next to Settings in the sidebar.
DOTS, ACCENT = {"x11": (627, 801), "wayland": (627, 776)}, (0, 100, 127)
OLDEST = "the very first copy"
with open(os.path.join(HERE, "../../Cargo.toml")) as file:
    VERSION = re.search(r'^version = "(.*)"', file.read(), re.MULTILINE)[1]
SWITCHES = {
    "Show a notification for each copy": "notify",
    "Clear after a restart": "clear_after_reboot",
    "Remove spaces around copied text": "trim",
    "Move an item to the top when I copy it": "to_top",
    "Private mode": "private",
}
# Copies its first argument once it has the focus, and tells the window's class to GNOME.
VAULT = """
import sys, gi; gi.require_version("Gdk", "3.0"); gi.require_version("Gtk", "3.0"); from gi.repository import Gdk, GLib, Gtk
GLib.set_prgname("vault"); Gdk.set_program_class("Vault")
def key(_, event):
    Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD).set_text(sys.argv[1], -1)
window = Gtk.Window(title="Vault"); window.connect("key-press-event", key); window.show_all(); window.present(); Gtk.main()
"""
OTHER_APP = """
import gi; gi.require_version("Gtk", "3.0"); from gi.repository import Gtk
window = Gtk.Window(title="Other"); window.maximize(); window.show_all(); window.present(); Gtk.main()
"""


class Check(AppCheck):
    # What the window shows

    def __init__(self, session):
        super().__init__(session)
        self.controls = Controls(session.env["DBUS_SESSION_BUS_ADDRESS"])

    def focused(self):
        return self.controls.focused()

    def go_to(self, name, key="tab"):
        """Presses Tab until the control has the focus."""
        seen = []
        for _ in range(60):
            seen.append(self.focused())
            if seen[-1] == name:
                return
            self.press(key)
            time.sleep(0.03)
        raise LookupError(f"Tab does not reach {name}, only {seen}")

    def use(self, name):
        self.go_to(name)
        self.press("space")
        time.sleep(0.3)

    def detail(self):
        """The text of the item that the window shows."""
        found = [control for control in self.controls.all() if control["name"] == "GtkTextView"]
        return self.controls.text(found[0]) if found else None

    def details(self, text):
        return self.becomes(lambda: self.detail() == text)

    def newest_is(self, text):
        """Goes to the top again and again, because the window hears of a copy a moment later."""
        return self.becomes(lambda: self.press("home") or self.detail() == text)

    def says(self, *words):
        """Whether one label or button of the window has all these words."""
        names = lambda: [control["name"] for control in self.controls.all()]
        return self.becomes(lambda: any(all(word in name for word in words) for name in names()))

    def place(self):
        """The chosen place, which is the first pressed button."""
        pressed = [control["name"] for control in self.controls.all() if "pressed" in control["states"]]
        return pressed[0] if pressed else None

    def show(self, *command):
        log = open(self.session.path("app.log"), "ab")
        self.session.run(self.build + "/qlyro", *command, stdout=log, stderr=log)
        wait_for("the window", self.focused, 5)
        time.sleep(REACTION)

    def holds(self, text, plain_only=None):
        found = super().holds(text, plain_only)
        time.sleep(0.3)  # The window gets the focus back from the clipboard's reader.
        return found

    def search(self, text):
        self.press("ctrl+f", "ctrl+a")
        self.type(text)
        time.sleep(0.4)

    def value(self, sql, *values):
        found = self.db.execute(sql, values).fetchone()
        return found and found[0]

    def item(self, text):
        return self.value("SELECT id FROM items WHERE text = ?", text)

    def tags_of(self, text):
        return [name for name, in self.db.execute(
            "SELECT name FROM tags JOIN item_tags ON tag = tags.id JOIN items ON items.id = item WHERE text = ? ORDER BY name",
            (text,))]

    def is_open_now(self):
        return self.focused() is not None

    # The checks

    def history(self):
        self.save(OLDEST)
        self.save({TEXT: b"budget for friday", "text/html": b"<b>budget</b> for friday"})
        for number in range(150):
            self.save(f"note {number}")
        self.show()
        self.report("the app opens with all items, ready for typing",
                    (self.place(), self.focused()) == ("All", "Search") and self.details("note 149"))
        self.go_to("Settings")
        self.go_to("Search")
        self.report("Tab goes around the whole window, also without tags", True)
        self.press("end")
        self.report("End reaches the oldest item", self.details(OLDEST))
        self.press("home")
        self.details("note 149")
        self.session.drag(SLIDER, LIST_END)
        time.sleep(0.4)
        self.session.click(*LAST_ROW)
        self.report("the scroll bar reaches the oldest item", self.details(OLDEST))
        self.press("home", "down", "down", "pagedown")
        self.report("the arrow keys and Page Down move in the list", self.details("note 137"))
        self.save("a copy while it is open")
        self.report("a new copy shows up", self.newest_is("a copy while it is open"))
        self.search("budegt")
        self.report("a mistyped search finds the item", self.details("budget for friday"))
        self.press("enter")
        self.report("Enter copies all formats, and the window stays",
                    self.says("Copied") and self.holds("budget for friday", False) and self.is_open_now())
        self.press("shift+enter")
        self.report("Shift Enter copies only the plain text", self.holds("budget for friday", True))
        self.press("esc")
        time.sleep(0.4)
        self.session.click(*SECOND_ROW)
        self.use("Copy")
        self.report("a click chooses an item, and the Copy button copies it",
                    self.details("a copy while it is open") and self.holds("a copy while it is open"))
        self.report("the copied item goes to the top and stays chosen",
                    self.becomes(lambda: self.items()[1][:2] == ["a copy while it is open", "budget for friday"])
                    and self.details("a copy while it is open"))
        self.press("ctrl+f", "delete")
        gone = self.becomes(lambda: "a copy while it is open" not in self.items()[1])
        self.press("ctrl+z")
        self.report("Delete removes an item, and Ctrl Z brings it back",
                    gone and self.becomes(lambda: self.items()[1][0] == "a copy while it is open"))
        time.sleep(0.4)
        self.session.click(*FIRST_ROW)
        self.report("a new first row comes into view", self.details("a copy while it is open"))
        self.press("delete")
        gone = self.becomes(lambda: "a copy while it is open" not in self.items()[1]) and self.details("budget for friday")
        self.press("enter")
        copied = self.becomes(lambda: "Copied" in [control["name"] for control in self.controls.all()])
        self.press("ctrl+z")
        self.report("Ctrl Z brings it back also after another message",
                    gone and copied and self.becomes(
                        lambda: self.items()[1][:2] == ["budget for friday", "a copy while it is open"]))
        self.search("friday")
        self.press("ctrl+p")
        self.becomes(lambda: self.items()[0] == ["budget for friday"])
        self.use("Pinned")
        self.report("Pinned shows the pinned items", self.details("budget for friday"))
        self.press("esc", "esc")
        self.report("Esc closes the window", self.becomes(lambda: not self.is_open_now()))

    def tags(self):
        for text in ("invoice for march", "invoice for april", "a shell command"):
            self.save(text)
        self.show()
        self.use("New tag")
        self.type("work")
        self.press("enter")
        self.report("a new tag opens and is empty", self.becomes(lambda: self.place() == "work")
                    and self.says("Nothing here yet"))
        self.use("All")
        self.search("march")
        self.press("ctrl+t")
        time.sleep(0.3)
        self.go_to("work", "shift+tab")
        self.press("space")
        self.report("Ctrl T gives an item a tag", self.becomes(lambda: self.tags_of("invoice for march") == ["work"]))
        self.press("esc")
        time.sleep(0.3)
        self.search("command")
        self.press("ctrl+t")
        time.sleep(0.3)
        self.type("shell")
        self.press("enter")
        self.report("a new tag for an item", self.becomes(lambda: self.tags_of("a shell command") == ["shell"]))
        self.use("work")
        self.report("a tag shows only its items", self.details("invoice for march"))
        self.search("invoice")
        self.report("the search stays inside the tag", self.says("1 result") and self.details("invoice for march"))
        self.use("Rename or delete this tag")
        self.press("ctrl+a")
        self.type("bills")
        self.press("enter")
        self.report("a tag gets another name", self.becomes(lambda: self.tags_of("invoice for march") == ["bills"])
                    and self.becomes(lambda: self.place() == "bills"))
        self.press("ctrl+f10")
        time.sleep(0.6)
        self.press("enter")
        cleared = self.becomes(lambda: sorted(self.items()[1]) == ["a shell command", "invoice for march"])
        self.set(max_items=1)
        for text in ("one", "two"):
            self.save(text)
        self.report("tagged items outlive a clear and the limits", cleared and self.becomes(
            lambda: sorted(self.items()[1]) == ["a shell command", "invoice for march", "two"]))
        self.show()
        self.use("Rename or delete this tag")
        self.go_to("Delete tag")
        self.press("space")
        asked = self.says("Delete the tag", "bills")
        self.report("the question tells what a full history loses", self.says("The oldest item no longer fits"))
        self.press("esc")
        self.set(max_items=10000)
        time.sleep(0.3)
        kept = self.tags_of("invoice for march") == ["bills"]
        self.use("Rename or delete this tag")
        self.go_to("Delete tag")
        self.press("space")
        time.sleep(0.3)
        self.press("enter")
        self.report("a tag is deleted after a question, and its item stays",
                    asked and kept and self.becomes(lambda: self.tags_of("invoice for march") == [])
                    and self.item("invoice for march") and self.becomes(lambda: self.place() == "All"))

    def editing(self):
        self.save({TEXT: b"call the plumber", "text/html": b"<i>call</i> the plumber"})
        self.save("newer than the plumber")
        self.search("plumber")
        self.press("down", "ctrl+p", "ctrl+t")
        time.sleep(0.3)
        self.type("home")
        self.press("enter")
        self.becomes(lambda: self.tags_of("call the plumber") == ["home"])
        sql = "SELECT id, copied, pinned, tags FROM items WHERE text = ?"
        read = lambda text: self.db.execute(sql, (text,)).fetchone()
        old = read("call the plumber")
        self.press("enter")
        self.holds("call the plumber")
        self.becomes(lambda: read("call the plumber") != old)
        before = read("call the plumber")
        self.show()
        self.press("ctrl+e")
        time.sleep(0.4)
        self.press("ctrl+a")
        self.type("ring the electrician")
        self.press("esc")
        time.sleep(0.3)
        self.report("Esc keeps the text as it was", self.item("call the plumber") and self.details("call the plumber"))
        self.press("ctrl+e")
        time.sleep(0.4)
        self.press("ctrl+a")
        self.type("ring the electrician")
        self.press("ctrl+s")
        edited = self.becomes(lambda: read("ring the electrician") == before)
        copied = self.holds("ring the electrician")
        self.report("the clipboard gets the new text", copied)
        self.report("an edited item keeps its place, pin and tag",
                    before[2] is not None and before[3] == 1 and edited and read("ring the electrician") == before)
        self.show()
        self.search("call")
        nothing = self.says("Nothing found")
        self.search("electrician")
        self.report("only the new text can be found", nothing and self.details("ring the electrician"))
        self.press("ctrl+e")
        time.sleep(0.4)
        self.type("unsaved ")
        self.press("alt+f4")
        asked = self.says("Close without saving?")
        self.press("esc", "esc")
        time.sleep(0.3)
        self.report("closing asks before it drops an unsaved text", asked and self.is_open_now())
        self.press("ctrl+e")
        time.sleep(0.4)
        self.type("unsaved ")
        # Another program writes, so the save has to wait.
        busy = sqlite3.connect(self.folder + "/history.db", isolation_level=None)
        busy.execute("BEGIN IMMEDIATE")
        self.press("ctrl+s")
        self.type("more ")
        busy.close()
        self.becomes(lambda: self.item("unsaved ring the electrician"))
        time.sleep(0.3)
        self.press("ctrl+s")
        self.report("letters typed during a save stay for the next one",
                    self.becomes(lambda: self.item("unsaved more ring the electrician")))
        self.press("ctrl+e")
        time.sleep(0.4)
        self.press("ctrl+a")
        self.type("ring the electrician")
        self.press("ctrl+s")
        self.becomes(lambda: self.item("ring the electrician"))

    def everything(self, until=2**62):
        """What an export must bring back. The numbers of items and tags may differ."""
        db = sqlite3.connect(f"file:{self.folder}/history.db?mode=ro", uri=True)
        shown = f"FROM items WHERE copied <= {until} AND id NOT IN (SELECT id FROM removed)"
        items = db.execute(f"SELECT copied, kind, size, hash, text, pinned, tags {shown} ORDER BY copied").fetchall()
        pins = sorted(filter(None, (item[5] for item in items)))
        items = [(*item[:5], pins.index(item[5]) if item[5] else None, item[6]) for item in items]
        formats = db.execute("SELECT copied, position, name, data FROM formats JOIN items ON items.id = item"
                             f" WHERE item IN (SELECT id {shown}) ORDER BY 1, 2").fetchall()
        tags = db.execute("SELECT copied, name FROM item_tags JOIN items ON items.id = item"
                          " JOIN tags ON tags.id = tag ORDER BY 1, 2").fetchall()
        names = db.execute("SELECT name FROM tags ORDER BY 1").fetchall()
        db.close()
        return items, formats, tags, names

    def choose_file(self, button, path):
        """A slash opens the field for a path in GTK's file window."""
        self.use(button)
        time.sleep(1)
        if button == "Export":
            self.press("ctrl+a")
        self.type(path)
        time.sleep(0.5)
        self.press("enter")
        time.sleep(0.5)

    def transfer(self):
        self.save({"image/png": picture((20, 120, 60), (400, 300))})
        self.save({"text/uri-list": b"file:///tmp/plan.pdf\r\n", TEXT: b"/tmp/plan.pdf"})
        self.set(notify=1)
        path = self.session.path("export.qlyro")
        self.show("settings")
        self.choose_file("Export", path)
        done = self.says("Exported to export.qlyro")
        self.report("the page exports the history, only for this person's eyes",
                    done and os.stat(path).st_mode & 0o777 == 0o600)
        with sqlite3.connect(f"file:{path}?mode=ro", uri=True) as export:
            tables = {name for name, in export.execute("SELECT name FROM sqlite_master WHERE type = 'table'")}
        self.report("the export holds no settings and no removed items",
                    done and not tables & {"settings", "removed", "words", "totals"})
        before = self.everything()
        newest = before[0][-1][0]
        self.choose_file("Import", path)
        self.report("importing it again changes nothing", self.says("Imported 0 items", "were there already")
                    and self.everything() == before)
        other = self.session.path("other.qlyro")
        with open(other, "w") as file:
            file.write("not an export " * 1000)
        self.choose_file("Import", other)
        self.report("a foreign file is refused and changes nothing",
                    self.says("Not imported") and self.everything() == before)

        # A recorder with an empty history saves what is on the clipboard now.
        self.save("copied after the export")
        self.session.stop(self.app)
        self.session.stop(self.recorder)
        for name in os.listdir(self.folder):
            os.remove(os.path.join(self.folder, name))
        self.recorder = self.session.run(self.build + "/qlyro-recorder")
        wait_for("the recorder", lambda: os.path.exists(self.folder + "/recorder.sock"))
        self.db = sqlite3.connect(f"file:{self.folder}/history.db?mode=ro", uri=True)
        self.set(setup_done=1, max_items=2, max_total_mb=1)
        self.start("settings")
        wait_for("the window", self.focused, 5)
        self.choose_file("Import", path)
        asked = self.says("Your limits are too low")
        self.press("esc")
        self.report("an import over the limits asks first", asked and self.says("Not imported")
                    and self.everything(newest)[0] == [])
        self.choose_file("Import", path)
        self.says("Your limits are too low")
        self.press("enter")
        self.report("the import raises the limits when asked to, and brings all back exactly",
                    self.says("Imported") and self.everything(newest) == before and self.stored("max_items") > 2)
        self.save("the next copy")
        self.report("the next copy removes none of them", self.everything(newest) == before)

    def settings(self):
        opens = lambda: self.becomes(lambda: self.focused() == "Start when I log in")
        self.press("esc", "esc")
        closed = self.becomes(lambda: not self.is_open_now())
        self.click_bar_icon(RIGHT)
        self.report("a right click on the bar icon opens the settings for the keyboard", closed and opens())
        self.use("All")
        other = self.session.run("/usr/bin/python3", "-c", OTHER_APP)
        behind = self.becomes(lambda: not self.is_open_now())
        self.click_bar_icon(RIGHT)
        self.report("it brings the window to the front from behind another app", behind and opens())
        self.session.stop(other)
        # GNOME centres a window that opens while no other one is there.
        self.press("ctrl+f", "esc")
        self.becomes(lambda: not self.is_open_now())
        self.show("settings")
        self.press("space")
        off = self.becomes(lambda: self.session.enabled == set())
        self.press("space")
        self.report("start at login", off and self.becomes(lambda: len(self.session.enabled) == 2))
        switches = dict(SWITCHES)
        if self.session.kind == "x11":
            switches["Paste an item when I choose it"] = "paste"
        else:
            self.report("the page says that pasting needs the installed app",
                        self.says("On Wayland, only the installed app can do this."))
        for name, key in switches.items():
            before = self.stored(key) or 0
            self.use(name)
            changed = self.becomes(lambda: (self.stored(key) or 0) == 1 - before)
            self.press("space")
            self.report(f"the switch “{name}”", changed and self.becomes(lambda: (self.stored(key) or 0) == before))
        for name, key, value in (("Every day", "clear_every_minutes", 1440), ("Every week", "clear_every_minutes", 10080),
                                 ("Every hour", "clear_every_minutes", 60), ("Never", "clear_every_minutes", 0),
                                 ("Dark", "theme", 2), ("Light", "theme", 1)):
            self.use(name)
            colour = {"Dark": DARK, "Light": LIGHT}.get(name)
            fits = lambda: self.stored(key) == value and (not colour or self.pixel(DETAIL) == colour)
            self.report(f"the choice “{name}”", self.becomes(fits))
        self.use("System")

    def takes_effect(self):
        """What the recorder does with a setting right after its change in the page."""
        self.show("settings")
        self.use("Remove spaces around copied text")
        self.save("   a text with spaces   ")
        self.report("copies lose the spaces around them at once", self.items()[1][0] == "a text with spaces")
        self.press("space")
        self.use("Private mode")
        self.copy("written in private mode")
        time.sleep(0.6)
        self.report("private mode works at once", self.item("written in private mode") is None)
        self.press("space")
        time.sleep(0.3)
        self.enter_number("Skip copies larger than", "1")
        self.copy("large " * 300_000)
        time.sleep(1)
        self.report("a copy over the size limit is skipped", self.items()[1][0] == "a text with spaces")
        self.enter_number("Skip copies larger than", "200")

    def enter_number(self, name, number):
        self.go_to(name)
        self.press("ctrl+a")
        self.type(number)
        self.press("enter")
        time.sleep(0.4)

    def limits(self):
        for number in range(5):
            self.save(f"for the limits {number}")
        self.show("settings")
        count = len(self.items()[1])
        before = self.items()
        self.enter_number("Keep at most", "3")
        asked = self.says("oldest items?")
        self.press("esc")
        time.sleep(0.4)
        self.report("a lower limit asks first, and Esc keeps all",
                    asked and self.items() == before and self.stored("max_items") != 3)
        self.enter_number("Keep at most", "3")
        self.press("enter")
        kept = "SELECT count(*) FROM items WHERE NOT kept"
        self.report("the limit applies after a yes, and the kept items stay",
                    self.becomes(lambda: self.value(kept) == 3) and self.items()[0] == before[0]
                    and self.stored("max_items") == 3 and count > 3)
        self.enter_number("Keep at most", "20000")
        self.report("a higher limit asks nothing", self.becomes(lambda: self.stored("max_items") == 20000))
        self.enter_number("Use at most", "0")
        self.report("a limit of zero is refused", self.stored("max_total_mb") not in (0, None))
        self.enter_number("Use at most", "500")
        self.report("the limit for the size", self.becomes(lambda: self.stored("max_total_mb") == 500))

    def shortcuts(self):
        self.show("settings")
        paths = self.setting(MEDIA_KEYS, "custom-keybindings")
        keys = lambda command: self.setting(f"{MEDIA_KEYS}.custom-keybinding:{KEY_FOLDER}qlyro-{command}/", "binding")
        new = {"Open the popup": ("open", "ctrl+alt+b", "'<Control><Alt>b'"),
               "Previous item": ("previous", "ctrl+alt+j", "'<Control><Alt>j'"),
               "Next item": ("next", "ctrl+alt+k", "'<Control><Alt>k'"),
               "Clear history": ("clear", "ctrl+alt+x", "'<Control><Alt>x'"),
               "Private mode": ("private", "ctrl+alt+p", "'<Control><Alt>p'")}
        for name, (command, pressed, saved) in new.items():
            self.use(name)
            self.press(pressed)
            self.report(f"another shortcut for “{name}”", self.becomes(lambda: keys(command) == saved))
        self.report("the shortcuts of other apps and of GNOME stay",
                    self.setting(MEDIA_KEYS, "custom-keybindings") == paths
                    and self.setting("org.gnome.shell.keybindings", "toggle-message-tray") == "['<Super>m']")
        self.use("Next item")
        self.press("ctrl+alt+j", "esc")
        time.sleep(0.5)
        self.report("the keys of another shortcut are not taken over",
                    keys("next") == "'<Control><Alt>k'" and keys("previous") == "'<Control><Alt>j'")
        self.press("super+v")
        time.sleep(0.7)
        old = self.is_open()
        self.press("ctrl+alt+b")
        self.report("only the new shortcut opens the popup", self.becomes(self.is_open) and not old)
        self.press("esc")
        self.closes()
        self.show("settings")

    def ignored_apps(self):
        script = self.session.path("vault.py")
        with open(script, "w") as file:
            file.write(VAULT)
        env = self.session.env | {"GDK_BACKEND": "x11"}
        # A name of its own, because the app is known by its program.
        python = self.session.path("vault")
        os.symlink(os.path.realpath("/usr/bin/python3"), python)
        vault = self.session.run("/usr/bin/python3", script, "from the vault", env=env)
        time.sleep(1)
        self.press("a")
        saved = self.becomes(lambda: self.items()[1][0] == "from the vault")
        self.session.stop(vault)
        vault = self.session.run("/usr/bin/python3", script, "a secret of the vault", env=env)
        time.sleep(1)
        self.show("settings")
        self.use("Add app")
        time.sleep(0.7)
        self.go_to("Vault")
        self.press("space")
        listed = self.becomes(lambda: (self.stored("ignored") or "").endswith("\tVault"))
        self.report("an open app can be chosen to be ignored", saved and listed and self.says("Vault"))
        self.session.stop(vault)
        before = self.items()
        vault = self.session.run("/usr/bin/python3", script, "a secret of the vault", env=env)
        time.sleep(1)
        self.press("a")
        time.sleep(1)
        copied = self.clipboard().get(TEXT) == b"a secret of the vault"
        self.report("its copies are not saved from then on", copied and self.items() == before)
        self.session.stop(vault)
        self.show("settings")
        self.go_to("Remove")
        self.save("copied meanwhile")
        time.sleep(0.5)
        self.report("a new copy leaves the focus where it is", self.focused() == "Remove")
        self.press("space")
        self.report("an app can be taken off the list", self.becomes(lambda: self.stored("ignored") == ""))

    def updates(self):
        service = self.session.packagekit
        check, newest = "Check for updates", "This is the newest version."
        names = lambda: [control["name"] for control in self.controls.all()]
        ready = lambda version: self.says(f"Qlyro {version} is ready")
        dotted = lambda: self.pixel(DOTS[self.session.kind]) == ACCENT
        self.show("settings")
        self.report("the settings tell that this is the newest version", self.says(f"Qlyro {VERSION}") and self.says(newest))
        self.report("no dot without a new version", not dotted())

        self.go_to(check)
        for name, problem, words in (
                ("no internet", (2, "Cannot refresh cache whilst offline"), "There is no internet connection."),
                ("a wrong signature", (64, f"W: GPG error: {ADDRESS} stable: the signatures couldn't be verified"),
                 "The list of new versions has no valid signature."),
                ("a broken server", (64, f"E: {ADDRESS} stable InRelease is not (yet) available (404)"),
                 "The list of new versions could not be read."),
                ("a broken source of another app", (64, "E: https://other.org stable InRelease is not (yet) available"), newest)):
            service.problems = {"RefreshCache": problem}
            self.press("space")
            self.report(f"{name} is told apart", self.says(words))
        service.problems = {"CreateTransaction": None}
        self.press("space")
        self.report("a missing update service is told", self.says("The system's update service does not answer."))
        service.problems = {}

        service.holds, service.published = "RefreshCache", "0.9.0"
        self.press("space")
        looks = self.says("Looking for a new version")
        self.press("space")
        service.go_on()
        self.report("a check finds the new version and its news", looks and ready("0.9.0")
                    and self.says("The first news of 0.9.0.", "The second news.") and self.says("Update"))
        self.report("a dot at Settings shows it", self.becomes(dotted))
        self.report("nothing else tells about it while the person looks at it",
                    self.becomes(lambda: self.stored("told_update") == "0.9.0") and not self.in_messages("0.9.0"))
        self.looks_at("update")

        service.problems = {"UpdatePackages": (48, "Failed to obtain authentication.")}
        self.press("space")
        time.sleep(0.5)
        self.report("without a password it stays ready", ready("0.9.0") and self.stored("chosen_update") == "")
        service.problems = {"UpdatePackages": (46, "No space left on device")}
        self.press("space")
        self.report("a failed update tells why", self.says("The disk is full.") and self.stored("chosen_update") == "")
        service.problems = {}
        self.press("space")
        ready("0.9.0")
        service.holds = "UpdatePackages"
        self.press("space")
        installs = self.says("Installing the new version") and self.stored("chosen_update") == "0.9.0"
        self.press("space")
        service.go_on()
        self.report("the button installs exactly this version, once, and only with a signature", installs and self.becomes(
            lambda: service.updated == [(2, ["qlyro;0.9.0-1;amd64;stable"])]))

        self.session.stop(self.app)
        self.set(chosen_update=VERSION)
        service.known = "0.9.0"
        self.start("--background")
        self.report("the new version says once that it is installed", self.told(f"Qlyro {VERSION} is installed")
                    and self.becomes(lambda: self.stored("chosen_update") == ""))
        service.changed()
        time.sleep(5)  # Until that notification is gone.
        self.report("a version that the person knows is not told again", not self.in_messages("0.9.0"))
        service.known = "0.9.1"
        told = lambda: self.count_messages("Qlyro 0.9.1 is ready")
        service.changed()
        tells = self.told("Qlyro 0.9.1 is ready")
        time.sleep(0.8)
        self.session.move(960, 70)
        time.sleep(0.5)
        self.session.click(960, 70)
        self.report("a click on its only notification opens the settings, where it comes first", tells
                    and self.becomes(self.is_open_now) and ready("0.9.1")
                    and names().index("Qlyro 0.9.1 is ready") < names().index("Start when I log in"))
        service.changed()
        time.sleep(1)
        self.report("it is told only once", told() == 1)

        service.source_is_on = False
        service.changed()
        self.report("a source that is switched off is told, without a button",
                    self.says("Updates are switched off") and check not in names() and "Update" not in names())
        self.report("the dot goes away with it", self.becomes(lambda: not dotted()))
        service.source_is_on, service.known = True, None
        service.changed()
        self.says(newest)

    def count_messages(self, words):
        with open(self.session.path("messages.log"), errors="replace") as file:
            return file.read().count(words)

    def looks_at(self, name):
        """A picture for a person to look at."""
        folder = os.path.join(HERE, "../../target/check")
        os.makedirs(folder, exist_ok=True)
        self.session.screenshot(os.path.realpath(f"{folder}/window-{self.session.kind}-{name}.png"))

    def without_watcher(self):
        """All programs of a person share a small number of file watchers, so there can be none left."""
        self.session.stop(self.app)
        log = open(self.session.path("app.log"), "ab")
        none_left = 'echo 0 > /proc/sys/user/max_inotify_instances; exec "$0" --background'
        self.app = self.session.run("unshare", "-U", "--map-current-user", "--keep-caps", "sh", "-c", none_left,
                                    self.build + "/qlyro", stdout=log, stderr=log)
        time.sleep(1.5)
        self.show()
        self.save("copied without a watcher")
        with open(self.session.path("app.log"), errors="replace") as file:
            tried = "cannot watch the history" in file.read()
        self.report("the app works without a file watcher", tried and self.newest_is("copied without a watcher"))
        self.session.stop(self.app)
        self.start("--background")
        time.sleep(1)

    def no_complaints(self):
        with open(self.session.path("app.log"), errors="replace") as file:
            complaints = re.findall(r".*(?:WARNING|CRITICAL|ERROR|Bail out|panicked).*", file.read())
        self.report("the app has no complaints", not complaints)
        print(*complaints[:5], sep="\n")

    def looks(self):
        """Light and dark, with pictures of both for a person to look at."""
        folder = os.path.join(HERE, "../../target/check")
        os.makedirs(folder, exist_ok=True)
        colours = []
        for scheme in ("prefer-dark", "default"):
            self.session.set("org.gnome.desktop.interface", "color-scheme", f"'{scheme}'")
            self.show()
            self.use("All")
            colours.append(self.pixel(DETAIL))
            name = f"window {self.session.kind} {scheme}.png".replace(" ", "-")
            self.session.screenshot(os.path.realpath(os.path.join(folder, name)))
        self.report("the window follows the desktop's light and dark style", colours == [DARK, LIGHT])

    def undo_setup(self):
        """What the package runs before its removal."""
        paths, notifications = (MEDIA_KEYS, "custom-keybindings"), ("org.gnome.shell.keybindings", "toggle-message-tray")
        own, usual = f"['{KEY_FOLDER}custom0/']", "['<Super>v', '<Super>m']"

        def undo(**changes):
            """Returns what the program complains about."""
            env = self.session.env | changes
            return self.session.run(self.build + "/qlyro", "undo-setup", env=env, stderr=-1, text=True).communicate()[1]

        def set_up():
            self.start()
            time.sleep(1.5)
            self.press("enter")
            return self.becomes(lambda: self.setting(*paths).count("qlyro-") == 5 and len(self.session.enabled) == 2)
        self.session.stop(self.app)
        before = self.items()
        complaint = undo()
        self.report("a removal takes only Qlyro's shortcuts", not complaint and self.setting(*paths) == own
                    and "Mine" in self.setting(f"{MEDIA_KEYS}.custom-keybinding:{KEY_FOLDER}custom0/", "name"))
        self.report("GNOME's notifications get their keys back", self.setting(*notifications) == usual)
        self.report("nothing starts at login after a removal", not self.session.enabled)
        self.report("a removal keeps the history", self.items() == before and before[1])
        self.report("a new installation shows the setup again", set_up())

        self.session.stop(self.app)
        shortcuts = self.setting(*paths)
        busy = sqlite3.connect(self.folder + "/history.db", isolation_level=None)
        busy.execute("BEGIN IMMEDIATE")
        complaint = undo()
        busy.close()
        self.report("a removal gives all back while the history cannot be changed",
                    "locked" in complaint and self.setting(*paths) == own and self.setting(*notifications) == usual
                    and not self.session.enabled)

        nobody = self.session.path("nobody")
        self.session.set(*paths, shortcuts)
        undo(XDG_DATA_HOME=nobody)
        self.report("a removal without a history takes the shortcuts and creates none",
                    self.setting(*paths) == own and not os.path.exists(nobody))
        self.session.set(*paths, shortcuts)
        self.session.enabled.update(("qlyro.service", "qlyro-recorder.service"))
        os.makedirs(nobody + "/qlyro")
        with open(nobody + "/qlyro/history.db", "w") as file:
            file.write("damaged " * 1000)
        complaint = undo(XDG_DATA_HOME=nobody)
        self.report("a damaged history does not stop a removal", "not a database" in complaint
                    and self.setting(*paths) == own and not self.session.enabled)
        complaint = undo(XDG_DATA_HOME=nobody, DBUS_SESSION_BUS_ADDRESS="unix:path=/nowhere")
        self.report("the first of two problems is told", "not a database" in complaint)
        self.start()
        time.sleep(1)

    def run(self):
        for part in (self.setup, self.history, self.tags, self.editing, self.settings, self.takes_effect, self.limits,
                     self.shortcuts, self.ignored_apps, self.updates, self.without_watcher, self.looks, self.undo_setup,
                     self.transfer, self.no_complaints):
            part()


def check(session):
    window = Check(session)
    window.run()
    return window.failed


run(chosen_kinds(), check)
