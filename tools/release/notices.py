#!/usr/bin/python3
"""Writes the licenses of the libraries that are built into Qlyro to a file for the package."""
import html
import json
import os
import re
import subprocess

PROJECT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../..")
NAMES = re.compile(r"(licen[sc]e|copying|copyright|notice|unlicense)", re.IGNORECASE)


def cargo(*command):
    return subprocess.run(["cargo", *command], cwd=PROJECT, check=True, stdout=subprocess.PIPE, text=True).stdout


def texts(folder):
    """The license files of a library. Some keep them in a folder of their own."""
    for name in sorted(os.listdir(folder)):
        path = f"{folder}/{name}"
        if NAMES.match(name):
            if os.path.isdir(path):
                yield from (read(f"{path}/{inside}") for inside in sorted(os.listdir(path)))
            else:
                yield read(path)


def read(path):
    with open(path, encoding="utf-8", errors="replace") as file:
        return file.read().strip()


def rust_folder():
    return subprocess.run(["rustc", "--print", "sysroot"], cwd=PROJECT, check=True, stdout=subprocess.PIPE,
                          text=True).stdout.strip()


def plain(page):
    return html.unescape(re.sub(r"<[^>]*>", "", page)).strip()


tree = cargo("tree", "--locked", "--workspace", "--edges", "normal,no-proc-macro", "--prefix", "none",
             "--no-dedupe", "--format", "{p}")
linked = {tuple(line.split()[:2]) for line in tree.splitlines() if line}
users = {}
for package in json.loads(cargo("metadata", "--locked", "--format-version", "1"))["packages"]:
    if package["source"] and (package["name"], "v" + package["version"]) in linked:
        name = f"{package['name']} {package['version']} ({package['license']})"
        found = list(texts(os.path.dirname(package["manifest_path"])))
        assert found, f"{name} brings no license text"
        for text in found:
            users.setdefault(text, []).append(name)
own, *others = read(rust_folder() + "/share/doc/rust/COPYRIGHT-library.html").split("<h3>\N{PACKAGE} ")
users[re.sub(r"\n\s*\n", "\n", plain(own[own.index("<body>"):]))] = ["The Rust standard library"]
for part in others:
    name, license = part.split("</h3>")[0], re.search(r"<b>License:</b> (.*?)</p>", part)[1]
    for text in re.findall(r"<pre>(.*?)</pre>", part, re.DOTALL):
        users.setdefault(plain(text), []).append(f"{name} ({license}), in the Rust standard library")

with open(PROJECT + "/crates/qlyro/data/THIRD_PARTY_NOTICES", "w", encoding="utf-8") as file:
    file.write("Qlyro is built with these libraries. Each one is under its own license.\n")
    for text, names in sorted(users.items(), key=lambda pair: pair[1]):
        file.write("\n" + "=" * 80 + "\n" + "\n".join(names) + "\n" + "-" * 80 + "\n" + text + "\n")
