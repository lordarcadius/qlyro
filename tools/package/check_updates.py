#!/usr/bin/python3
"""Updates Qlyro from a signed repository in a virtual machine, with apt and with the app's own button."""
import os
import shlex
import shutil
import sys
import tempfile
import time

from check_package import Check, build, make_key
from vm import FOLDER, Machine

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "../release"))
import repository

SOURCE = "/etc/apt/sources.list.d/qlyro.list"
LINE = f"deb [arch=amd64 signed-by=/usr/share/keyrings/qlyro.gpg] {repository.ADDRESS} stable main"
KEY_FILE = "/usr/share/keyrings/qlyro.gpg"
SERVER = "http://127.0.0.1:8000"
PASSWORD = "secret"
CHECK, NEWEST = "Check for updates", "This is the newest version."
READ_WINDOW = "import os, sys; sys.path.insert(0, '/tmp'); from controls import Controls; " \
              "window = Controls(os.environ['DBUS_SESSION_BUS_ADDRESS']); "
# PackageKit believes that there is no internet until NetworkManager has a connection of its own.
GO_ONLINE = """sudo touch /etc/NetworkManager/conf.d/10-globally-managed-devices.conf
sudo systemctl restart NetworkManager
sudo nmcli connection add type dummy ifname online con-name online ipv4.method manual ipv4.addresses 10.9.9.1/24 \
    ipv4.gateway 10.9.9.254 ipv4.route-metric 5000"""


def offer(folder, name, package, key_home):
    """Makes a repository with this package, as an archive for the machine."""
    os.environ["GNUPGHOME"] = key_home
    packages, changelog = f"{folder}/{name}-packages", f"{folder}/{name}.md"
    os.mkdir(packages)
    shutil.copy(package, packages)
    version = os.path.basename(package).split("_")[1].split("-")[0]
    with open(changelog, "w") as file:
        file.write(f"# Changelog\n\n## {version}\n\n- News of {version}.\n")
    repository.make(packages, changelog, f"{folder}/{name}", SERVER)
    return shutil.make_archive(f"{folder}/{name}", "tar", f"{folder}/{name}")


class UpdateCheck(Check):
    def log_in(self, kind):
        super().log_in(kind)
        self.machine.send(os.path.join(HERE, "../session/controls.py"))

    def prepare(self):
        self.shell(f"sudo usermod -aG sudo person; echo person:{PASSWORD} | sudo chpasswd")
        # Only Qlyro can have an update then.
        self.shell("sudo mv /etc/apt/sources.list /etc/apt/sources.list.off; sudo apt-get update")

    def serve(self, archive):
        self.machine.send(archive)
        self.shell(f"""systemctl --user stop repository 2>/dev/null; rm -rf /tmp/served; mkdir /tmp/served
            tar -xmf /tmp/{os.path.basename(archive)} -C /tmp/served
            systemd-run --user --quiet --collect --unit=repository python3 -m http.server 8000 --bind 127.0.0.1 -d /tmp/served""")
        time.sleep(1)

    def use_server(self):
        """The machine has not read this source before."""
        self.shell(f"sudo sed -i 's|{repository.ADDRESS}|{SERVER}|' {SOURCE}; sudo rm -f /var/lib/apt/lists/127.0.0.1*")

    def source(self):
        return self.shell(f"cat {SOURCE} 2>/dev/null || true")

    def installed(self):
        return self.shell("dpkg-query -W -f '${Version}' qlyro")

    # The window

    def window(self, question):
        return self.shell(f"python3 -c {shlex.quote(READ_WINDOW + f'print({question})')}")

    def says(self, words, seconds=30):
        return self.becomes(lambda: words in self.window("[control['name'] for control in window.all()]"), seconds)

    def open_settings(self):
        self.shell("systemd-run --user --quiet --collect /usr/bin/qlyro settings")
        self.says("Start when I log in")
        time.sleep(1)

    def choose(self, name):
        """The button of the updates is the last one of the window, or the first one of the settings."""
        for _ in range(12):
            if self.window("window.focused()") == name:
                return self.press("space")
            self.press("shift+tab")
        raise RuntimeError(f"no {name} in the window")

    def dialog(self):
        asks = self.becomes(lambda: self.machine.try_shell("pgrep -f polkit-agent-helper"))
        time.sleep(1)
        return asks

    # The steps

    def update(self, name, version, act):
        """`act` starts the update to this version, which must keep everything else."""
        programs, kept = self.programs(), self.kept()
        act()
        self.report(f"{name} installs {version} and starts it", self.becomes(
            lambda: self.installed() == f"{version}-1" and len(new := self.programs()) == 2 and all(
                new[name][0] != programs[name][0] and new[name][1] == f"/usr/bin/{name}" for name in new), 60))
        time.sleep(2)
        self.report("it keeps the history, the settings and the shortcuts", self.kept() == kept)
        self.open_settings()
        self.report("the settings show the new version", self.says(f"'Qlyro {version}'") and self.says(NEWEST))

    def button(self, version, cancel=False):
        self.choose(CHECK)
        self.report("the app finds the new version and its news", self.says(f"Qlyro {version} is ready")
                    and self.says(f"News of {version}."))
        self.machine.screenshot(f"{FOLDER}/../check/updates-{self.kind}-ready.png")
        if cancel:
            self.press("space")
            asks = self.dialog()
            self.press("esc")
            self.report("without a password nothing changes", asks and self.says(f"Qlyro {version} is ready")
                        and self.installed() != f"{version}-1")

        def act():
            self.press("space")
            self.report("the system asks for the password", self.dialog())
            self.machine.screenshot(f"{FOLDER}/../check/updates-{self.kind}-password.png")
            self.machine.type(PASSWORD)
            self.press("enter")
        self.update("the button", version, act)
        self.report("the app forgets the choice after it told", self.becomes(
            lambda: self.ask("SELECT value FROM settings WHERE name = 'chosen_update'") in ([], [("",)])))

    def run(self, packages, archives):
        self.log_in("x11")
        self.prepare()
        self.own_shortcut()
        self.install(packages["0.1.2"])
        self.shell(f"sudo rm {SOURCE}")  # The real 0.1.2 brought none.
        self.install(packages["0.1.90"])
        self.report("an upgrade from a version without a source sets it up", self.source() == LINE)
        self.finish_setup("the first start sets everything up")
        self.use("one")
        self.open_settings()
        self.choose(CHECK)
        self.report("no internet is told", self.says("There is no internet connection."))
        self.shell(GO_ONLINE)

        self.shell(f"sudo sed -i 's/^deb/# deb/' {SOURCE}")
        self.install(packages["0.1.90.1"])
        self.report("a source that is switched off stays off at an upgrade", self.source() == f"# {LINE}")
        self.open_settings()
        self.report("the app tells that it is off", self.says("Updates are switched off"))
        self.shell(f"sudo sed -i 's/^# deb/deb/' {SOURCE}")
        self.use_server()

        self.serve(archives["0.1.91"])
        self.shell("sudo apt-get update")
        self.report("the app hears of it when apt has read the sources", self.says("Qlyro 0.1.91 is ready"))
        self.update("apt upgrade", "0.1.91", lambda: self.apt("upgrade"))

        self.serve(archives["wrong"])
        said = self.shell("sudo apt-get update 2>&1")
        self.report("apt refuses a wrong signature",
                    "couldn't be verified" in said and "0.1.92" not in self.shell("apt-cache policy qlyro"))
        self.choose(CHECK)
        self.report("the app refuses it too", self.says("The list of new versions has no valid signature."))
        self.serve(archives["0.1.92"])
        self.button("0.1.92", cancel=True)

        self.apt("remove qlyro")
        self.report("a removal takes the source and the key away",
                    not self.shell(f"ls {SOURCE}* {KEY_FILE} 2>/dev/null || true"))
        self.install(packages["0.1.90"])
        self.report("a new installation brings the source back", self.source() == LINE)

        self.log_in("wayland")
        self.use_server()
        self.serve(archives["0.1.91"])
        self.finish_setup("the setup shows again")
        self.open_settings()
        self.button("0.1.91")


def main():
    with tempfile.TemporaryDirectory(dir=FOLDER) as folder:
        homes = [f"{folder}/{name}" for name in ("key", "other-key")]
        key, _ = map(make_key, homes)
        packages = {version: build(version, key) for version in ("0.1.90", "0.1.91", "0.1.92")}
        packages |= {version: build("0.1.90", key, version) for version in ("0.1.2", "0.1.90.1")}
        archives = {version: offer(folder, version, packages[version], homes[0]) for version in ("0.1.91", "0.1.92")}
        archives["wrong"] = offer(folder, "wrong", packages["0.1.92"], homes[1])
        with Machine() as machine:
            check = UpdateCheck(machine)
            check.run(packages, archives)
    sys.exit(f"{check.failed} failed" if check.failed else 0)


if __name__ == "__main__":
    main()
