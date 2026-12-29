#!/usr/bin/env bash
# Builds Qlyro. It uses all cores.
# Usage: build.sh [debug | release | package | all] [--install]
# - debug: quick to build, for work on the code. This is what it does without a word.
# - release: fast programs, to measure speed
# - package: the .deb for people, as small as possible
# - all: all three
# - --install: with package, also installs it on this computer
set -Eeuo pipefail
cd "$(dirname "$0")/.."
PATH=$HOME/.cargo/bin:$PATH
target=${CARGO_TARGET_DIR:-target}

what=${1:-debug}
case $what:${2:-} in
    debug: | release: | package: | all: | package:--install) ;;
    *) sed -n '2,8s/^# //p' "$0"; exit 2 ;;
esac

show() {
    echo
    du -h --apparent-size "$@"
}

debug() {
    cargo build
    show "$target"/debug/{qlyro,qlyro-recorder,qlyro-paste}
}

release() {
    cargo build --release
    show "$target"/release/{qlyro,qlyro-recorder,qlyro-paste}
}

package() {
    local version file
    version=$(cargo pkgid --locked -p qlyro | sed 's/.*[#@]//')
    file=$target/debian/qlyro_$version-1_amd64.deb
    /usr/bin/python3 tools/release/notices.py
    # The checks package one build with other version numbers.
    cargo deb --locked -p qlyro --deb-version "${DEB_VERSION:-$version-1}" --output "$file"
    show "$file"

    if [ "${1:-}" = --install ]; then
        # From the home folder, apt prints a note, because its own user cannot read the file there.
        cp "$file" /tmp/
        sudo apt-get install --yes --reinstall "/tmp/${file##*/}"
        rm "/tmp/${file##*/}"
    fi
}

trap 'printf "\nThe build failed. This is what the computer has:\n\n" >&2; scripts/setup.sh --check >&2 || true' ERR
case $what in
    debug) debug ;;
    release) release ;;
    package) package "${2:-}" ;;
    all) debug; release; package ;;
esac
