#!/usr/bin/python3
"""Pastes chosen items into real apps on Wayland, in the virtual machine. Hidden sessions cannot test this, because the
paste helper presses its keys on the real screen."""
import itertools
import os
import re
import shlex
import sys
import time

from check_package import HELPER, PROJECT, Check, build
from vm import Machine

CONTROLS = os.path.join(PROJECT, "tools/session/controls.py")
FOCUSED = "import os, sys; sys.path.insert(0, '/tmp'); from controls import Controls; " \
          "print(Controls(os.environ['DBUS_SESSION_BUS_ADDRESS']).focused())"
WRITE = "import os, sqlite3; db = sqlite3.connect(os.path.expanduser('~/.local/share/qlyro/history.db'), " \
        "isolation_level='IMMEDIATE'); db.execute('INSERT OR REPLACE INTO settings VALUES (?, ?)', ('paste', {})); db.commit()"
SWITCH = "Paste an item when I choose it"
SOURCES = "org.gnome.desktop.input-sources"
# The icon moves to the left if GNOME shows the layout.
ICON, ICON_BESIDE_LAYOUT = 1822, 1773
PAGE = "<textarea autofocus rows=20 cols=80></textarea>"
# A new profile of LibreOffice opens a window with a tip, which would get the keys.
NO_TIPS = """<?xml version="1.0"?><oor:items xmlns:oor="http://openoffice.org/2001/registry">
<item oor:path="/org.openoffice.Office.Common/Misc"><prop oor:name="ShowTipOfTheDay"><value>false</value></prop></item>
</oor:items>"""
GEDIT = "gedit --standalone /tmp/note.txt"
WRITER = "soffice --writer --norestore -env:UserInstallation=file:///tmp/office"
SILENT = f"env NO_AT_BRIDGE=1 {GEDIT}"
CHROME = "google-chrome --no-first-run --password-store=basic --user-data-dir=/tmp/chrome-{0} --ozone-platform={0} /tmp/page.html"
# What to call it, how to start it, and the seconds until it takes keys.
APPS = (("Chrome", CHROME.format("wayland"), 10), ("Chrome on XWayland", CHROME.format("x11"), 10),
        ("VS Code", "/usr/share/code/code --new-window --disable-workspace-trust --skip-welcome --skip-release-notes "
         "--disable-telemetry --disable-updates --disable-extensions --password-store=basic --user-data-dir=/tmp/code "
         "/tmp/code.txt", 15),
        ("LibreOffice Writer", WRITER, 20))
# What to call it, the layouts, the one in use, the key that types `v` there, and whether the helper's key does too.
LAYOUTS = (("a German layout", ["us", "de"], 1, "v", True), ("a layout without v", ["us", "ru"], 1, "v", True),
           ("Dvorak", ["us", "us+dvorak"], 1, "dot", False),
           ("Dvorak as the fourth layout", ["us", "ru", "de", "us+dvorak"], 3, "dot", False))


OTHER = "other"


class PasteCheck(Check):
    words = map("".join, itertools.product("abcdefghijklmnopqrstuvwxyz", repeat=2))
    # How many times longer everything takes.
    pace = 1

    def helper(self):
        return self.shell("pgrep -x qlyro-paste || true").split()

    def set_paste(self, on):
        self.shell(f"python3 -c {shlex.quote(WRITE.format(int(on)))}")

    def hold(self, key, down):
        self.machine.send_key(key, down)
        time.sleep(0.1)

    def wait(self, seconds):
        time.sleep(seconds * self.pace)

    def app(self, command, wait=5):
        self.machine.try_shell("systemctl --user stop app")
        self.shell(f"systemd-run --user --quiet --collect --unit=app {command}")
        self.wait(wait)

    def place(self):
        """Copies a new word and another one in the app in use, and leaves one `x` in it with the cursor behind."""
        self.word = "word" + next(self.words)
        for text in (self.word, OTHER):
            self.press("ctrl+a")
            self.machine.type(text)
            self.press("ctrl+a", "ctrl+c")
            self.wait(0.6)
        self.press("ctrl+a", "x", "ctrl+end")

    # Each way to choose takes the place of the item: 0 is the other one, and 1 is the word.

    def choose(self, place=1, open_key="v"):
        self.press(f"super+{open_key}")
        self.wait(0.5)
        self.press(*["down"] * place, "enter")
        self.wait(0.8)

    def choose_in_bar(self, place=1, icon=ICON):
        self.machine.click(icon, 13)
        self.wait(0.8)
        self.press("down", "down", *["down"] * place, "enter")
        self.wait(1)

    def choose_with_shift(self, place=1, seconds=0.4):
        self.press("super+v")
        self.wait(0.5)
        self.press(*["down"] * place)
        self.hold("shift", True)
        self.press("enter")
        time.sleep(seconds)
        self.hold("shift", False)
        self.wait(0.8)

    def has(self, *texts):
        """Whether the app has the `x` and these texts."""
        def copied():
            self.press("ctrl+a", "ctrl+c")
            self.wait(0.6)
            return self.items()[0].strip() == "x" + "".join(texts)
        return self.becomes(copied, 5)

    def take_turns(self, times, act, then=lambda: None):
        """Chooses the two items in turn, because with only one nobody would see a paste of the item before."""
        texts = []
        for turn in range(1, times + 1):
            act(turn % 2)
            then()
            texts.append([OTHER, self.word][turn % 2])
        return texts

    def pastes(self, name, times=1, act=None):
        self.place()
        self.report(name, self.has(*self.take_turns(times, act or self.choose)))

    def pastes_into_terminal(self, name, times, act):
        self.app(GEDIT)
        self.place()
        self.machine.try_shell("rm /tmp/terminal.txt")
        self.app("gnome-terminal --wait -- sh -c 'cat > /tmp/terminal.txt'")
        texts = self.take_turns(times, act, lambda: self.press("enter"))
        self.wait(0.5)
        self.report(name, self.shell("cat /tmp/terminal.txt").split("\n") == texts)

    # The steps

    def prepare_apps(self):
        # Its message about an app that was stopped would take the keys.
        self.shell("sudo systemctl disable --now apport")
        self.shell(f"echo {shlex.quote(PAGE)} > /tmp/page.html; mkdir -p /tmp/office/user; "
                   f"echo {shlex.quote(NO_TIPS)} > /tmp/office/user/registrymodifications.xcu")

    def on_x11(self):
        self.set_paste(True)
        time.sleep(3)
        self.app(GEDIT)
        self.pastes("on X11 an item is pasted")
        self.report("and the helper does not run", not self.helper())
        self.app(WRITER, 20)
        self.pastes("LibreOffice Writer gets its older copy back", 3)
        self.set_paste(False)

    def settings_page(self):
        self.report("no helper runs while the setting is off", not self.helper())
        self.app(GEDIT)
        self.place()
        self.choose()
        self.report("and nothing is pasted", self.has())
        self.machine.click(ICON, 13)
        time.sleep(0.8)
        # Settings is the last line of the menu, and the arrow keys stop there.
        self.press(*["down"] * 30, "enter")
        time.sleep(2)
        for _ in range(40):
            self.press("tab")
            if self.shell(f"python3 -c {shlex.quote(FOCUSED)}") == SWITCH:
                break
        self.press("space")
        self.report("the switch on the settings page starts the helper", self.becomes(lambda: len(self.helper()) == 1))
        self.machine.screenshot(f"{PROJECT}/target/check/paste-settings.png")
        self.press("alt+f4")
        time.sleep(1.5)

    def next_login(self):
        self.log_in("wayland")
        self.prepare_apps()
        self.report("the helper runs from the next login on", len(self.helper()) == 1)
        self.app(GEDIT)
        self.pastes("and it pastes")

    def rights(self):
        helper, = self.helper()
        status = self.shell(f"cat /proc/{helper}/status")
        person = self.shell("id -u")
        self.report("the helper has no admin rights any more", re.search(rf"Uid:\t{person}\t{person}\t{person}\t{person}\n", status)
                    and re.search(r"CapPrm:\t0+\n", status) and re.search(r"CapEff:\t0+\n", status))
        self.report("other programs cannot take its keyboard", not self.machine.try_shell(f"ls /proc/{helper}/fd"))
        keyboard = self.shell("grep -A9 'Qlyro paste' /proc/bus/input/devices")
        keys = int(re.search(r"KEY=(\w+)", keyboard)[1], 16)
        self.report("it has only Ctrl, Shift and V", [bit for bit in range(64) if keys >> bit & 1] == [29, 42, 47])
        press = "(sleep 1.5; printf p; sleep 0.5) | {} " + HELPER
        self.app(GEDIT)
        self.place()
        self.choose()
        self.shell(press.format("sudo -u nobody"))
        self.report("another account cannot paste", self.has(self.word))
        self.press("ctrl+end")
        self.shell(press.format("env"))
        # Taking all text for the check above left it on the clipboard.
        self.report("while the person at the screen can", self.becomes(
            lambda: self.press("ctrl+a", "ctrl+c") or self.items()[0] == ("x" + self.word) * 2))

    def ways(self):
        self.app(GEDIT)
        self.pastes("the popup pastes into gedit, 100 times", 100)
        self.pastes("the bar menu pastes into gedit, 100 times", 100, self.choose_in_bar)
        self.pastes("Shift Enter pastes as soon as Shift is up", 3, self.choose_with_shift)
        self.place()
        self.choose_with_shift(seconds=1.6)
        self.press("ctrl+v")
        self.report("a key held for too long only copies", self.has(self.word))
        for name, layouts, steps, key, fits in LAYOUTS:
            for way, act in (("popup", lambda: self.choose(open_key=key)),
                             ("bar menu", lambda: self.choose_in_bar(icon=ICON_BESIDE_LAYOUT))):
                self.place()
                self.use_layouts(*layouts)
                self.hold("super", True)
                self.press(*["space"] * steps)
                self.hold("super", False)
                time.sleep(1)
                act()
                self.use_layouts("us")
                if not fits:
                    self.press("ctrl+v")
                self.report(f"the {way} {'pastes' if fits else 'only copies'} with {name}", self.has(self.word))

    def use_layouts(self, *names):
        """The first one gets active."""
        sources = str([("xkb", name) for name in names])
        self.shell(f"gsettings set {SOURCES} sources {shlex.quote(sources)}")
        time.sleep(1.5)

    def apps(self):
        for name, command, wait in APPS:
            self.app(command, wait)
            self.pastes(f"the popup pastes into {name}", 3)
            self.pastes(f"the bar menu pastes into {name}", 3, self.choose_in_bar)
        self.app(SILENT)
        self.pastes("the popup pastes into an app that does not name itself, 100 times", 100)
        self.pastes_into_terminal("the popup pastes into GNOME's terminal, 100 times", 100, self.choose)
        self.pastes_into_terminal("the bar menu pastes into GNOME's terminal, 100 times", 100, self.choose_in_bar)
        self.on_busy_pc()
        self.app(GEDIT)
        self.place()
        self.machine.try_shell("systemctl --user stop app")
        time.sleep(1)
        self.choose()
        self.app(GEDIT)
        self.press("ctrl+a", "x", "ctrl+v")
        self.report("with no window the item is on the clipboard", self.has(self.word))

    def on_busy_pc(self):
        """With twice as much work as the machine has processors, GNOME handles keys and copies much later."""
        for number in range(8):
            self.shell(f"systemd-run --user --quiet --collect --unit=work{number} sh -c 'while :; do :; done'")
        self.pace = 3
        self.pastes_into_terminal("the popup pastes on a busy PC, 40 times", 40, self.choose)
        self.pastes_into_terminal("the bar menu pastes on a busy PC, 40 times", 40, self.choose_in_bar)
        self.pace = 1
        self.shell("systemctl --user stop 'work*'")

    def ends(self, package):
        def renewed(change):
            before = self.helper()
            change()
            return self.becomes(lambda: len(now := self.helper()) == 1 and now != before)
        self.report("the helper ends with an app that crashes", renewed(lambda: self.shell("pkill -9 -x qlyro")))
        self.report("an upgrade replaces the helper", renewed(lambda: self.install(package)))
        self.app(GEDIT)
        self.pastes("and it pastes after that")
        self.set_paste(False)
        self.report("the helper ends when the setting is turned off", self.becomes(lambda: not self.helper()))
        self.set_paste(True)
        started = self.becomes(self.helper)
        self.apt("remove qlyro")
        self.report("a removal ends the helper", started and not self.helper())

    def run(self, packages):
        self.log_in("x11")
        self.prepare_apps()
        self.own_shortcut()
        self.install(packages[0])
        self.finish_setup("the first start sets everything up")
        self.on_x11()
        self.log_in("wayland")
        self.prepare_apps()
        self.machine.send(CONTROLS)
        self.settings_page()
        self.next_login()
        self.rights()
        self.ways()
        self.apps()
        self.ends(packages[1])


def main():
    packages = [build(version) for version in ("0.1.0", "0.1.1")]
    with Machine(with_apps=True) as machine:
        check = PasteCheck(machine)
        check.run(packages)
    sys.exit(f"{check.failed} failed" if check.failed else 0)


main()
