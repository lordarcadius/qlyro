"""A virtual machine with a real Ubuntu 22.04 desktop. It needs no admin rights, and changes nothing on the computer that runs it.

- Its files are in `target/vm`. The first start downloads and installs the desktop there.
- Each `Machine` works on a disk of its own, which it deletes at the end.
"""
import json
import os
import shlex
import shutil
import socket
import subprocess
import tempfile
import time

from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
FOLDER = os.path.realpath(os.path.join(HERE, "../../target/vm"))
IMAGES = "https://cloud-images.ubuntu.com/jammy/current/"
IMAGE = "jammy-server-cloudimg-amd64.img"
SIGNER = "/usr/share/keyrings/ubuntu-cloudimage-keyring.gpg"
KEY = FOLDER + "/key"
DESKTOP = FOLDER + "/desktop.qcow2"
APPS = FOLDER + "/apps.qcow2"
PERSON = "person"
SESSIONS = {"x11": "ubuntu-xorg", "wayland": "ubuntu-wayland"}
KEYS = {"super": "meta_l", "enter": "ret", "space": "spc", "-": "minus", ".": "dot"}
# Without the first window of a new account and the updates, which would take the focus or the lock of apt.
FIRST_START = """#cloud-config
hostname: qlyro
users:
  - name: {person}
    shell: /bin/bash
    sudo: "ALL=(ALL) NOPASSWD:ALL"
    ssh_authorized_keys: ["{key}"]
package_update: true
packages: [linux-generic, ubuntu-desktop-minimal, gedit, python3-gi]
runcmd:
  - systemctl disable apt-daily.timer apt-daily-upgrade.timer unattended-upgrades.service
  - rm -f /etc/xdg/autostart/update-notifier.desktop
  - printf '[daemon]\\nAutomaticLoginEnable=true\\nAutomaticLogin={person}\\n' > /etc/gdm3/custom.conf
  - install -d -o {person} -g {person} /home/{person}/.config
  - install -o {person} -g {person} -m 644 /dev/null /home/{person}/.config/gnome-initial-setup-done
  - echo yes > /home/{person}/.config/gnome-initial-setup-done
  - systemctl set-default graphical.target
  - touch /ready
power_state: {{mode: poweroff}}
"""


def wait_for(what, check, seconds=60):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if result := check():
            return result
        time.sleep(0.3)
    raise TimeoutError(f"{what} did not come in {seconds} seconds")


def run(*command, **options):
    return subprocess.run(command, check=True, **options)


def download():
    if os.path.exists(f"{FOLDER}/{IMAGE}"):
        return
    with tempfile.TemporaryDirectory(dir=FOLDER) as folder:
        for name in ("SHA256SUMS", "SHA256SUMS.gpg", IMAGE):
            run("curl", "-fsSL", "-o", f"{folder}/{name}", IMAGES + name)
        run("gpgv", "--quiet", "--keyring", SIGNER, folder + "/SHA256SUMS.gpg", folder + "/SHA256SUMS")
        run("sha256sum", "--check", "--ignore-missing", "--strict", "SHA256SUMS", cwd=folder)
        os.rename(f"{folder}/{IMAGE}", f"{FOLDER}/{IMAGE}")


def install_desktop():
    """Takes about ten minutes, once."""
    os.makedirs(FOLDER, exist_ok=True)
    if os.path.exists(DESKTOP):
        return
    download()
    if not os.path.exists(KEY):
        run("ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", "qlyro-vm", "-f", KEY)
    with tempfile.TemporaryDirectory(dir=FOLDER) as folder:
        disk, seed = folder + "/disk.qcow2", folder + "/seed.iso"
        with open(KEY + ".pub") as key, open(folder + "/user-data", "w") as file:
            file.write(FIRST_START.format(person=PERSON, key=key.read().strip()))
        with open(folder + "/meta-data", "w") as file:
            file.write("instance-id: qlyro\n")
        run("genisoimage", "-quiet", "-volid", "cidata", "-joliet", "-rock", "-output", seed,
            folder + "/user-data", folder + "/meta-data")
        run("qemu-img", "create", "-q", "-f", "qcow2", "-F", "qcow2", "-b", f"{FOLDER}/{IMAGE}", disk, "30G")
        with open(FOLDER + "/install.log", "wb") as log:
            machine = subprocess.Popen([*hardware(disk), "-cdrom", seed, "-nic", "user,model=virtio", "-serial", "stdio"],
                                       stdin=subprocess.DEVNULL, stdout=log, stderr=log)
            try:
                machine.wait(3600)
            finally:
                machine.kill()
        os.rename(disk, DESKTOP)


def install_apps():
    """Adds the apps that get pastes to a second disk. This PC must know the sources of Chrome and VS Code."""
    if os.path.exists(APPS):
        return
    with tempfile.TemporaryDirectory(dir=FOLDER) as folder, Machine() as machine:
        run("apt-get", "download", "google-chrome-stable", "code", cwd=folder)
        for name in os.listdir(folder):
            machine.send(f"{folder}/{name}")
        machine.shell("sudo apt-get update")
        machine.shell("sudo DEBIAN_FRONTEND=noninteractive apt-get install -y libreoffice-writer libreoffice-gtk3 /tmp/*.deb")
        machine.shell("rm /tmp/*.deb; sync")
        machine.try_shell("sudo poweroff")
        machine.process.wait(120)
        os.rename(machine.disk, APPS)


def hardware(disk):
    return ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-smp", "4", "-m", "4096", "-display", "none",
            "-vga", "none", "-device", "virtio-vga,xres=1920,yres=1080", "-device", "virtio-keyboard-pci", "-device", "virtio-tablet-pci",
            "-drive", f"file={disk},if=virtio"]


class Machine:
    def __init__(self, with_apps=False):
        self.with_apps = with_apps

    def __enter__(self):
        install_desktop()
        if self.with_apps:
            install_apps()
        self.folder = tempfile.mkdtemp(dir=FOLDER, prefix="run-")
        self.disk = self.folder + "/disk.qcow2"
        run("qemu-img", "create", "-q", "-f", "qcow2", "-F", "qcow2", "-b", APPS if self.with_apps else DESKTOP, self.disk)
        with socket.socket() as free:
            free.bind(("127.0.0.1", 0))
            self.port = free.getsockname()[1]
        control = self.folder + "/control"
        with open(FOLDER + "/run.log", "wb") as log:
            self.process = subprocess.Popen(
                [*hardware(self.disk), "-nic", f"user,model=virtio,hostfwd=tcp:127.0.0.1:{self.port}-:22",
                 "-qmp", f"unix:{control},server=on,wait=off", "-serial", "stdio"],
                stdin=subprocess.DEVNULL, stdout=log, stderr=log)
        try:
            wait_for("the machine", lambda: os.path.exists(control))
            self.control = socket.socket(socket.AF_UNIX)
            self.control.connect(control)
            self.answers = self.control.makefile()
            self.answers.readline()
            self._tell("qmp_capabilities")
            wait_for("the network", lambda: self.try_shell("true"), 180)
        except BaseException:
            self.__exit__()
            raise
        return self

    def __exit__(self, *_):
        self.process.kill()
        self.process.wait()
        shutil.rmtree(self.folder)

    def _tell(self, command, **arguments):
        self.control.sendall(json.dumps({"execute": command, "arguments": arguments}).encode() + b"\n")
        while True:
            answer = json.loads(self.answers.readline())
            if "error" in answer:
                raise RuntimeError(answer["error"])
            if "return" in answer:
                return

    def _ssh(self, program, port, *command):
        return [program, "-q", "-F", "/dev/null", "-i", KEY, port, str(self.port), "-o", "StrictHostKeyChecking=no",
                "-o", f"UserKnownHostsFile={self.folder}/hosts", "-o", "ConnectTimeout=5", *command]

    def _run(self, command):
        login = self._ssh("ssh", "-p", f"{PERSON}@127.0.0.1", command)
        return subprocess.run(login, stdin=subprocess.DEVNULL, capture_output=True, text=True)

    def shell(self, command):
        done = self._run(command)
        if done.returncode:
            raise RuntimeError(f"{command}: {done.stdout[-2000:]}{done.stderr[-2000:]}")
        return done.stdout.strip()

    def try_shell(self, command):
        return self._run(command).returncode == 0

    def send(self, path):
        run(*self._ssh("scp", "-P", path, f"{PERSON}@127.0.0.1:/tmp/"))

    def send_key(self, name, down):
        key = {"type": "key", "data": {"down": down, "key": {"type": "qcode", "data": KEYS.get(name, name)}}}
        self._tell("input-send-event", events=[key])

    def keys(self, *names):
        """Presses the keys together, like a shortcut."""
        for down, order in ((True, names), (False, names[::-1])):
            for name in order:
                self.send_key(name, down)
                time.sleep(0.02)

    def type(self, text):
        for letter in text:
            self.keys(KEYS["space"] if letter == " " else letter)

    def click(self, x, y, button="left"):
        place = [{"type": "abs", "data": {"axis": axis, "value": at * 0x7FFF // size}}
                 for axis, at, size in (("x", x, 1920), ("y", y, 1080))]
        self._tell("input-send-event", events=place)
        for down in (True, False):
            time.sleep(0.1)
            self._tell("input-send-event", events=[{"type": "btn", "data": {"down": down, "button": button}}])

    def screenshot(self, path):
        raw = self.folder + "/screen.ppm"
        self._tell("screendump", filename=raw)
        with Image.open(raw) as image:
            image.save(path)

    def log_in(self, kind):
        """Restarts with this kind of session."""
        account = f"[User]\nSession={SESSIONS[kind]}\nSystemAccount=false\n"
        self.shell(f"printf %s {shlex.quote(account)} | sudo tee /var/lib/AccountsService/users/{PERSON}")
        started = self.shell("cat /proc/sys/kernel/random/boot_id")
        self._run("sudo reboot")
        again = lambda: self._run("cat /proc/sys/kernel/random/boot_id")
        wait_for("the restart", lambda: (now := again()).returncode == 0 and now.stdout.strip() != started, 180)
        wait_for("the desktop", lambda: self.try_shell("systemctl --user is-active graphical-session.target"), 180)
        # A screen lock would take the keys.
        self.shell("gsettings set org.gnome.desktop.session idle-delay 0")
        time.sleep(8)

    def session_kind(self):
        """What the login itself says."""
        return self.shell(f"loginctl show-session -p Type --value $(loginctl show-user {PERSON} -p Display --value)")
