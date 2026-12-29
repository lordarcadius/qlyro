#!/usr/bin/python3
"""Makes the signed apt repository: repository.py FOLDER_OF_PACKAGES CHANGELOG.md NEW_FOLDER

It signs with the only secret key in `GNUPGHOME`.
"""
import glob
import gzip
import hashlib
import os
import shutil
import subprocess
import sys

from changelog import section, sections

ADDRESS = "https://downloads.vipuljha.com/apt/qlyro"
POOL = "pool/main/q/qlyro"
INDEX = "dists/stable/main/binary-amd64"
PAGE = "https://downloads.vipuljha.com/qlyro/"
FIELDS = {"Origin": "Qlyro", "Label": "Qlyro", "Suite": "stable", "Codename": "stable", "Architectures": "amd64",
          "Components": "main", "Acquire-By-Hash": "yes"}


def output(*command, **options):
    return subprocess.run(command, check=True, stdout=subprocess.PIPE, **options).stdout


def write(path, content):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as file:
        file.write(content)


def debian_changelog(path, package_version):
    """This version and all older ones, in the form that apt and PackageKit read."""
    version, revision = package_version.rsplit("-", 1)
    section(path, version)
    parts = sections(path)
    known = list(parts)
    text = ""
    for one in known[known.index(version):]:
        lines = "\n".join("  " + line.replace("- ", "* ", 1) if line else "" for line in parts[one].splitlines())
        text += f"qlyro ({one}-{revision}) stable; urgency=medium\n\n{lines}\n\n -- Qlyro <qlyro@localhost>  \n\n"
    return text.encode()


def make(packages, changelog, target, address=ADDRESS):
    os.makedirs(f"{target}/{POOL}")
    for package in glob.glob(f"{packages}/*.deb"):
        shutil.copy(package, f"{target}/{POOL}/")
        version = output("dpkg-deb", "--field", package, "Version", text=True).strip()
        write(f"{target}/changelogs/main/q/qlyro/qlyro_{version}", debian_changelog(changelog, version))

    index = output("apt-ftparchive", "packages", POOL, cwd=target)
    for name, content in (("Packages", index), ("Packages.gz", gzip.compress(index, mtime=0))):
        write(f"{target}/{INDEX}/{name}", content)
        # A server can still hand out the older index for some minutes, but never under this name.
        write(f"{target}/{INDEX}/by-hash/SHA512/{hashlib.sha512(content).hexdigest()}", content)

    page = f'<!doctype html><title>Qlyro</title><meta http-equiv="refresh" content="0; url={PAGE}">\n'
    write(f"{target}/index.html", page.encode())

    options = [f"--option=APT::FTPArchive::Release::{name}={value}" for name, value in FIELDS.items()]
    folder = f"{target}/dists/stable"
    changelogs = f"Changelogs: {address}/changelogs/@CHANGEPATH@\n"
    write(f"{folder}/Release", changelogs.encode() + output("apt-ftparchive", *options, "release", folder))
    sign = ["gpg", "--batch", "--yes", "--armor", "--output"]
    subprocess.run([*sign, f"{folder}/InRelease", "--clearsign", f"{folder}/Release"], check=True)
    subprocess.run([*sign, f"{folder}/Release.gpg", "--detach-sign", f"{folder}/Release"], check=True)


if __name__ == "__main__":
    make(*sys.argv[1:])
