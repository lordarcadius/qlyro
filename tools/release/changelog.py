#!/usr/bin/python3
"""Prints what is new in one version: changelog.py CHANGELOG.md 0.1.3"""
import re
import sys


def sections(path):
    """The text below each version's heading, newest version first."""
    with open(path, encoding="utf-8") as file:
        _, *parts = re.split(r"^## (\S+)\n", file.read(), flags=re.MULTILINE)
    return {version: text.strip() for version, text in zip(parts[::2], parts[1::2])}


def section(path, version):
    text = sections(path).get(version)
    if not text:
        sys.exit(f"{path} says nothing about version {version}. Add a part with the heading \"## {version}\".")
    return text


if __name__ == "__main__":
    print(section(*sys.argv[1:]))
