#!/usr/bin/python3
"""Pastes chosen items into real apps in hidden GNOME sessions: check_paste.py [x11] [wayland]"""
import os
import time

from app_check import AppCheck, chosen_kinds, run
from session import wait_for

# A new profile of LibreOffice opens a window with a tip, which would get the keys.
NO_TIPS = """<?xml version="1.0"?><oor:items xmlns:oor="http://openoffice.org/2001/registry">
<item oor:path="/org.openoffice.Office.Common/Misc"><prop oor:name="ShowTipOfTheDay"><value>false</value></prop></item>
</oor:items>"""
WORDS = "pasted नमस्ते from Qlyro"


class Check(AppCheck):
    def newest_text(self):
        return self.db.execute("SELECT coalesce(max(copied), 0), text FROM items").fetchone()[1] or ""

    def text_becomes(self, text):
        """Copies everything in the app until it is this text."""
        def copied():
            self.press("ctrl+a", "ctrl+c")
            time.sleep(0.4)
            return self.newest_text().strip() == text
        return self.becomes(copied)

    def opens(self, name, *command, **options):
        """Starts an app, and leaves one `x` in it with the cursor behind."""
        app = self.session.run(*command, **options)

        def typed():
            self.press("ctrl+a", "x", "ctrl+a", "ctrl+c")
            time.sleep(0.4)
            return self.newest_text().strip() == "x"
        wait_for(name, typed, 60)
        self.press("ctrl+end")
        return app

    def place(self):
        """Makes the item the second one, so that it is not on the clipboard already."""
        self.save(WORDS)
        self.save("another item")

    def choose(self):
        self.place()
        self.open()
        self.press("down", "enter")
        self.closes()
        time.sleep(0.6)

    def text_apps(self):
        chrome = ("google-chrome", f"--user-data-dir={self.session.path('chrome')}", "--no-first-run",
                  "--password-store=basic", f"--ozone-platform={self.session.kind}",
                  "data:text/html,<textarea autofocus rows=20 cols=80></textarea>")
        # `code` itself only starts this program and ends.
        code = ("/usr/share/code/code", "--new-window", "--disable-workspace-trust", "--skip-welcome", "--skip-release-notes",
                "--disable-telemetry", "--disable-updates", "--disable-extensions", "--password-store=basic",
                f"--user-data-dir={self.session.path('code')}", self.session.path("code.txt"))
        office = self.session.path("office")
        os.makedirs(office + "/user")
        with open(office + "/user/registrymodifications.xcu", "w") as file:
            file.write(NO_TIPS)
        apps = {"gedit": ("gedit", "--standalone", self.session.path("note.txt")), "Chrome": chrome, "VS Code": code,
                "LibreOffice Writer": ("soffice", "--writer", "--norestore", f"-env:UserInstallation=file://{office}")}
        for name, command in apps.items():
            app = self.opens(name, *command)
            self.choose()
            self.report(f"Enter pastes into {name}, once", self.text_becomes("x" + WORDS))
            if name == "gedit":
                self.more_ways()
            self.session.stop(app)

    def more_ways(self):
        """Everything else about pasting, with gedit open and `x` and the item in it."""
        self.press("ctrl+end")
        self.place()
        self.open()
        self.press("down")
        self.session.hold("shift")
        self.press("enter")
        time.sleep(0.4)
        self.session.release("shift")
        time.sleep(0.4)
        self.report("Shift Enter pastes as soon as Shift is up", self.text_becomes("x" + WORDS * 2))
        self.press("ctrl+end")
        self.place()
        # The first line opens the popup.
        self.choose_in_bar(3)
        time.sleep(0.6)
        self.report("a click in the bar menu pastes", self.text_becomes("x" + WORDS * 3))
        self.set(paste=0)
        self.press("ctrl+end")
        self.choose()
        self.report("nothing is pasted while the setting is off", self.text_becomes("x" + WORDS * 3))
        self.set(paste=1)

    def terminal(self):
        path = self.session.path("terminal.txt")
        app = self.session.run("gnome-terminal", "--wait", "--", "sh", "-c", f"cat > {path}")
        wait_for("the terminal", lambda: os.path.exists(path), 30)
        time.sleep(1)
        self.type("x")
        self.choose()
        self.press("enter")
        read = lambda: open(path, encoding="utf-8").read()
        self.report("Enter pastes into GNOME's terminal, once", self.becomes(lambda: read() == f"x{WORDS}\n"))
        self.press("ctrl+d")
        self.session.stop(app)

    def no_app(self):
        """With no window, the item is on the clipboard and nothing else happens."""
        self.choose()
        time.sleep(1.5)
        with open(self.session.path("app.log"), errors="replace") as file:
            log = file.read()
        self.report("without an app the item is only copied", "pasted: false" in log and self.holds(WORDS))

    def run(self):
        self.setup()
        self.set(paste=1)
        if self.session.kind == "x11":
            self.text_apps()
            self.terminal()
            self.no_app()
        else:
            self.choose()
            self.report("on Wayland the item is only copied", self.holds(WORDS))


def check(session):
    paste = Check(session)
    paste.run()
    return paste.failed


run(chosen_kinds(), check)
