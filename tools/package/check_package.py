#!/usr/bin/python3
"""Installs, upgrades and removes the package in a virtual machine with a real Ubuntu desktop, on X11 and Wayland."""
import ast
import os
import re
import shlex
import shutil
import subprocess
import sys
import time

from vm import FOLDER, Machine, wait_for

HERE = os.path.dirname(os.path.abspath(__file__))
PROJECT = os.path.join(HERE, "../..")
SHOTS = os.path.join(PROJECT, "target/check")
SERVICES = ("qlyro.service", "qlyro-recorder.service")
HELPER = "/usr/libexec/qlyro-paste"
FILES = HELPER + """ /usr/bin/qlyro /usr/bin/qlyro-recorder /usr/lib/systemd/user/qlyro.service
/usr/lib/systemd/user/qlyro-recorder.service /usr/share/applications/app.qlyro.desktop
/usr/share/icons/hicolor/scalable/apps/app.qlyro.svg /usr/share/keyrings/qlyro.gpg /etc/apt/sources.list.d/qlyro.list
/usr/share/doc/qlyro/copyright /usr/share/doc/qlyro/THIRD_PARTY_NOTICES"""
MEDIA_KEYS = "org.gnome.settings-daemon.plugins.media-keys"
KEY_FOLDER = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/"
OWN = f"['{KEY_FOLDER}custom0/']"
NOTIFICATIONS = "org.gnome.shell.keybindings toggle-message-tray"
HISTORY = "import os, sqlite3; db = sqlite3.connect('file:' + os.path.expanduser('~/.local/share/qlyro/history.db') + '?mode=ro', uri=True); "


def make_key(home):
    """Makes a signing key that only the checks know, in a folder of its own."""
    os.mkdir(home, 0o700)
    gpg = ["gpg", "--homedir", home, "--batch", "--quiet"]
    subprocess.run([*gpg, "--passphrase", "", "--quick-generate-key", "Qlyro check", "ed25519", "sign", "never"], check=True)
    return subprocess.run([*gpg, "--export"], check=True, stdout=subprocess.PIPE).stdout


def build(version, key=b"no key", package_version=None):
    """Packages a copy of the project with this version. Another version for the package alone is quick to make."""
    copy, path = FOLDER + "/source", f"{FOLDER}/qlyro_{package_version or version}-1_amd64.deb"
    shutil.rmtree(copy, ignore_errors=True)
    files = subprocess.run(["git", "ls-files", "--cached", "--others", "--exclude-standard", "-z"], cwd=PROJECT,
                           check=True, stdout=subprocess.PIPE, text=True).stdout
    for name in filter(None, files.split("\0")):
        os.makedirs(os.path.dirname(f"{copy}/{name}"), exist_ok=True)
        shutil.copy2(f"{PROJECT}/{name}", f"{copy}/{name}")
    with open(copy + "/Cargo.toml") as file:
        settings = re.sub(r'^version = ".*"', f'version = "{version}"', file.read(), count=1, flags=re.MULTILINE)
    with open(copy + "/Cargo.toml", "w") as file:
        file.write(settings)
    os.makedirs(copy + "/crates/qlyro/data/share/keyrings", exist_ok=True)
    with open(copy + "/crates/qlyro/data/share/keyrings/qlyro.gpg", "wb") as file:
        file.write(key)
    subprocess.run(["cargo", "update", "--workspace", "--offline", "--quiet"], cwd=copy, check=True)
    settings = {"CARGO_TARGET_DIR": FOLDER + "/build", "DEB_VERSION": f"{package_version or version}-1"}
    subprocess.run(["scripts/build.sh", "package"], cwd=copy, env=os.environ | settings, check=True)
    os.replace(f"{FOLDER}/build/debian/qlyro_{version}-1_amd64.deb", path)
    return path


class Check:
    def __init__(self, machine):
        self.machine = machine
        self.shell = machine.shell
        self.failed = 0
        self.kind = None

    def report(self, name, passed):
        passed = bool(passed)
        print(f"{self.kind:8} {'pass' if passed else 'FAIL'}  {name}", flush=True)
        os.makedirs(SHOTS, exist_ok=True)
        if not passed:
            self.failed += 1
            self.machine.screenshot(f"{SHOTS}/package-{self.kind}-{name.replace(' ', '-').replace(chr(39), '-')}.png")

    def becomes(self, check, seconds=15):
        try:
            return wait_for("a change", check, seconds)
        except TimeoutError:
            return False

    def press(self, *keys):
        for key in keys:
            self.machine.keys(*key.split("+"))
            time.sleep(0.1)

    # What the machine knows

    def apt(self, command):
        self.shell(f"sudo DEBIAN_FRONTEND=noninteractive apt-get -y {command}")

    def install(self, path):
        self.machine.send(path)
        self.apt(f"install /tmp/{os.path.basename(path)}")
        # GNOME's search knows a new app only after some seconds.
        time.sleep(10)

    def ask(self, sql):
        return ast.literal_eval(self.shell(f"python3 -c {shlex.quote(HISTORY + f'print(db.execute({sql!r}).fetchall())')}"))

    def items(self):
        return [text for text, in self.ask("SELECT text FROM items ORDER BY copied DESC")]

    def programs(self):
        """The process of each program, and the file that it runs."""
        found = self.shell("for name in qlyro qlyro-recorder; do for pid in $(pgrep -x $name); do "
                           "echo $name $pid $(readlink /proc/$pid/exe); done; done")
        return {name: (int(pid), " ".join(file)) for name, pid, *file in map(str.split, found.splitlines())}

    def services(self, question):
        return [self.shell(f"systemctl --user {question} {name} || true") for name in SERVICES]

    def kept(self):
        """What an upgrade must not change. A new recorder can save the clipboard again, which moves its item."""
        shortcuts = self.shell(f"dconf dump {KEY_FOLDER}")
        return (sorted(self.items()), self.ask("SELECT * FROM settings WHERE name IN ('setup_done', 'theme', 'taken_keys')"),
                shortcuts, self.setting(NOTIFICATIONS), self.services("is-enabled"))

    def setting(self, name):
        return self.shell(f"gsettings get {name}")

    # The steps

    def log_in(self, kind):
        self.kind = kind
        self.machine.log_in(kind)
        self.report(f"the login is a real {kind} session", self.machine.session_kind() == kind)

    def own_shortcut(self):
        self.shell(f'gsettings set {MEDIA_KEYS} custom-keybindings "{OWN}"')
        for key, value in (("name", "Mine"), ("binding", "<Super>c"), ("command", "true")):
            self.shell(f"gsettings set {MEDIA_KEYS}.custom-keybinding:{KEY_FOLDER}custom0/ {key} '{value}'")

    def open_from_icon(self):
        """Finds the app like a person does."""
        self.press("super")
        time.sleep(2)
        self.machine.type("qlyro")
        time.sleep(2)
        self.press("enter")

    def finish_setup(self, name):
        self.open_from_icon()
        started = self.becomes(lambda: len(self.programs()) == 2)
        time.sleep(3)
        self.machine.screenshot(f"{SHOTS}/package-{self.kind}-setup.png")
        before = self.services("is-enabled")
        self.press("enter")
        shortcuts = lambda: self.setting(f"{MEDIA_KEYS} custom-keybindings")
        self.report(name, started and before == ["disabled"] * 2 and self.becomes(
            lambda: shortcuts().count("qlyro-") == 5 and "custom0" in shortcuts()
            and self.services("is-enabled") == ["enabled"] * 2))
        self.report("the notifications keep Super M", self.setting(NOTIFICATIONS) == "['<Super>m']")

    def use(self, name):
        """Copies two texts in a real app, and brings the older one back through the popup."""
        path = f"/tmp/{name}.txt"
        first, second = f"first {name}", f"second {name}"
        self.shell(f"systemd-run --user --quiet --collect --unit=editor gedit --standalone {path}")
        time.sleep(4)
        for text in (first, second):
            self.press("ctrl+a")
            self.machine.type(text)
            self.press("ctrl+a", "ctrl+c")
            time.sleep(0.7)
        self.report("copies are saved", self.becomes(lambda: self.items()[:2] == [second, first]))
        self.press("super+v")
        time.sleep(1)
        self.machine.screenshot(f"{SHOTS}/package-{self.kind}-popup-{name}.png")
        self.press("down", "enter")
        time.sleep(0.7)
        self.press("ctrl+a", "ctrl+v", "ctrl+s")
        self.report("Super V brings the older one back",
                    self.becomes(lambda: self.shell(f"cat {path} || true").strip() == first))
        self.shell("systemctl --user stop editor")
        time.sleep(1)

    def upgrade(self, path, started):
        programs, kept = self.programs(), self.kept()
        self.install(path)
        self.report(f"an upgrade restarts both, started {started}", self.becomes(
            lambda: len(new := self.programs()) == 2 and all(
                new[name][0] != programs[name][0] and new[name][1] == f"/usr/bin/{name}" for name in new)))
        self.report("both run as services after it", self.services("is-active") == ["active"] * 2)
        self.report("an upgrade changes nothing else", self.kept() == kept)

    def remove(self):
        items = sorted(self.items())
        self.apt("remove qlyro")
        self.report("a removal ends both programs", not self.programs())
        self.report("nothing starts at login after it",
                    not self.shell("find ~/.config/systemd/user -name 'qlyro*' 2>/dev/null || true"))
        self.report("only the person's own shortcut stays", self.setting(f"{MEDIA_KEYS} custom-keybindings") == OWN
                    and "Mine" in self.shell(f"dconf dump {KEY_FOLDER}")
                    and "qlyro" not in self.shell(f"dconf dump {KEY_FOLDER}"))
        self.report("the notifications get Super V back", self.setting(NOTIFICATIONS) == "['<Super>v', '<Super>m']")
        self.report("the history stays", sorted(self.items()) == items)
        self.report("no file of the package stays", not self.shell(f"ls {' '.join(FILES.split())} 2>/dev/null || true"))

    def run(self, packages):
        self.log_in("x11")
        self.own_shortcut()
        self.install(packages[0])
        self.report("the package brings all files", self.machine.try_shell(f"ls {' '.join(FILES.split())}"))
        self.report("the paste helper has admin rights", self.shell(f"stat -c '%U %G %a' {HELPER}") == "root root 4755")
        self.report("an installation starts nothing", not self.programs())
        self.finish_setup("the first start sets everything up")
        self.use("one")
        self.upgrade(packages[1], "from the icon")
        self.use("two")

        self.log_in("wayland")
        self.report("both programs start at login", self.becomes(
            lambda: len(self.programs()) == 2 and self.services("is-active") == ["active"] * 2))
        self.use("three")
        self.upgrade(packages[2], "at login")
        self.use("four")
        self.remove()

        self.install(packages[2])
        self.finish_setup("a new installation shows the setup again")
        self.report("and finds the old history", {"first one", "second four"} <= set(self.items()))
        self.report("started from the icon, the app is no service",
                    "qlyro" in self.programs() and self.services("is-active")[0] == "inactive")
        self.remove()

        self.install(packages[2])
        self.finish_setup("the setup shows again each time")
        self.log_in("x11")
        self.report("both programs start at login", self.becomes(
            lambda: len(self.programs()) == 2 and self.services("is-active") == ["active"] * 2))
        self.use("five")
        self.remove()


def main():
    packages = [build(version) for version in ("0.1.0", "0.1.1", "0.1.2")]
    with Machine() as machine:
        check = Check(machine)
        check.run(packages)
    sys.exit(f"{check.failed} failed" if check.failed else 0)


if __name__ == "__main__":
    main()
