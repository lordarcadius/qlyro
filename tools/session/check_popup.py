#!/usr/bin/python3
"""Uses the app with keys and mouse in hidden GNOME sessions: check_popup.py [x11] [wayland] [HISTORY.db]

With the path of a large history, it only times how fast the release build opens the popup with it.
"""
import os
import re
import sqlite3
import statistics
import subprocess
import sys
import time

from PIL import Image

from app_check import BAR_ICON, DARK, KEY_FOLDER, LIGHT, MEDIA_KEYS, REACTION, TEXT, AppCheck, chosen_kinds, picture, run
from session import wait_for

# Inside the search field of the popup, and outside of the popup.
PANEL, OUTSIDE = (1000, 290), (300, 900)
BAR = "ubuntu-appindicators@ubuntu.com"


class Check(AppCheck):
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
        self.report("a copied item goes to the top", self.becomes(lambda: self.items()[1][0] == "budget for friday"))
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
        self.press("down", "down", "down", "enter")
        self.report("the arrow keys choose an item", self.holds("a_b_c snake"))
        self.open()
        self.session.click(900, 491)
        self.report("a click copies an item", self.holds("newest text"))
        self.open()
        self.type("budgte")
        time.sleep(0.4)
        self.press("enter")
        self.report("a mistyped search finds the item", self.holds("budget for friday"))
        in_order = self.becomes(lambda: self.items()[1][:2] == ["budget for friday", "newest text"])
        before = self.items()
        self.set(to_top=0)
        self.open()
        self.press("down", "enter")
        copied = self.holds("newest text")
        time.sleep(0.5)
        self.report("a copied item keeps its place when the setting is off", in_order and copied and self.items() == before)
        self.set(to_top=1)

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
        before = self.items()
        self.press("ctrl+f11")
        self.report("the shortcut for the previous item", self.holds("second") and self.told("Item 2 of 5"))
        self.press("ctrl+f11")
        self.becomes(lambda: self.in_messages("Item 3 of 5"))
        self.press("ctrl+f12")
        self.report("the shortcut for the next item", self.holds("second"))
        self.report("these two shortcuts leave the order alone", self.items() == before)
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
        for text in ("for the bar", "last one"):
            self.save(text)
        self.open_from_bar()
        self.type("bar")
        time.sleep(0.3)
        self.press("enter")
        self.report("a click on the bar icon opens the popup, ready for typing", self.holds("for the bar"))
        self.open_from_bar()
        time.sleep(0.5)
        self.click_bar_icon()
        closed = self.closes()
        time.sleep(1)
        self.report("a second click closes it, and it stays closed", closed and not self.is_open())

        self.session.move(*OUTSIDE)
        time.sleep(0.3)
        usual = self.icon()
        self.set(private=1)
        changed = self.becomes(lambda: self.icon() != usual)
        self.set(private=0)
        self.report("the bar icon shows private mode", changed and self.becomes(lambda: self.icon() == usual))
        self.session.move(*BAR_ICON[self.session.kind])
        time.sleep(0.3)
        hovered = self.icon()
        # The first place is just outside of the icon, and the others are its corners.
        beside, *corners = [hovered.getpixel(at) for at in ((0, 2), (2, 2), (17, 2), (2, 17), (17, 17))]
        self.report("the bar icon has no box around it under the mouse",
                    beside != usual.getpixel((0, 2)) and corners == [beside] * 4)
        self.session.move(*OUTSIDE)

        in_bar = self.has_icon() and self.icon_windows()
        self.show_bar(False)
        gone = self.becomes(lambda: not self.has_icon()) and not self.icon_windows()
        self.show_bar(True)
        self.report("the icon comes back with the bar, and is nowhere without it",
                    in_bar and gone and self.becomes(self.has_icon))
        self.open_from_bar()
        self.press("esc")
        self.closes()
        self.show_bar(False)
        self.session.stop(self.app)
        os.remove(self.session.path("app.log"))
        self.start("--background")
        time.sleep(1.5)
        alone = not self.has_icon() and not self.icon_windows()
        self.show_bar(True)
        self.report("the icon comes when the app starts before the bar", alone and self.becomes(self.has_icon))
        self.open_from_bar()
        self.press("esc")
        self.closes()

    def show_bar(self, on):
        """Turns the part of GNOME that shows such icons on or off, as a screen lock does."""
        self.session.set("org.gnome.shell", "enabled-extensions", str([BAR] if on else []))

    def icon(self, moved=0):
        """The bar icon with two pixels around it, or what is `moved` pixels left of its place."""
        path = self.session.path("screen.png")
        self.session.screenshot(path)
        x, y = BAR_ICON[self.session.kind]
        x -= moved
        with Image.open(path) as image:
            icon = image.convert("RGB").crop((x - 10, y - 10, x + 10, y + 10))
        # It holds the time of the screenshot, which would make any two differ.
        icon.info.clear()
        return icon

    def has_icon(self):
        return max(self.icon().convert("L").getdata()) > 200

    def icon_windows(self):
        command = ["xwininfo", "-root", "-tree"]
        windows = subprocess.run(command, env=self.session.env, capture_output=True, text=True, check=True).stdout
        return [line for line in windows.splitlines() if '("qlyro" "Qlyro")' in line]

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
        time.sleep(0.5)
        with open(self.session.path("messages.log"), errors="replace") as messages:
            messages.read()
            older = self.items()[1][1]
            self.open()
            self.press("down", "enter")
            moved = self.becomes(lambda: self.items()[1][0] == older)
            time.sleep(0.5)
            self.report("an item from the popup brings none", moved and 'string "Copied"' not in messages.read())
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

    def crash(self):
        """XWayland takes the recorder and the copier with it, so this has to be the last part."""
        self.session.move(*OUTSIDE)
        self.set(private=0)
        time.sleep(1)
        usual = self.icon()
        self.set(private=1)
        self.becomes(lambda: self.icon() != usual)
        private = self.icon()
        self.set(private=0)
        self.becomes(lambda: self.icon() == usual)
        self.session.kill("Xwayland")
        self.set(private=1)
        # GNOME keeps the place of the lost icon empty, and puts the new one beside it.
        moved = 24
        self.report("the icon comes back after a crash of XWayland, with private mode set in the meantime",
                    private != usual and self.becomes(lambda: self.icon(moved) == private))
        x, y = BAR_ICON[self.session.kind]
        self.session.click(x - moved, y)
        self.report("a click on that icon opens the popup", self.becomes(self.is_open))

    def run(self):
        for part in (self.setup, self.popup, self.pins, self.removing, self.clearing, self.shortcuts, self.previews,
                     self.bar, self.controls, self.themes, self.notifications):
            part()
        if self.session.kind == "wayland":
            self.crash()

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


def check(session):
    history = next((path for path in sys.argv[1:] if path.endswith(".db")), None)
    popup = Check(session, "release", history) if history else Check(session)
    popup.speed() if history else popup.run()
    return popup.failed


run(chosen_kinds(), check)
