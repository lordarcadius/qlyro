#!/usr/bin/env bash
# Installs what this computer needs to build and test Qlyro.
# Usage: setup.sh [--check | --yes]
# - no option: lists what is missing, asks once, and installs only that
# - --check: only lists, and fails if something needed is missing
# - --yes: installs without a question
set -euo pipefail
cd "$(dirname "$0")/.."
PATH=$HOME/.cargo/bin:$PATH

cargo_deb=3.8.0
cargo_deb_sum=c6bd0a4affaa232814cc615b2597457f1d44fdfe1c8ebd643f3a491a1f244040

packages=(
    build-essential pkg-config libgtk-4-dev librsvg2-common git curl ca-certificates xz-utils python3
    xvfb xauth x11-xkb-utils xserver-xephyr libxtst6 dbus python3-gi python3-pil gir1.2-gtk-3.0
)
desktop_tools=(gnome-shell gnome-settings-daemon gnome-shell-extension-appindicator)
desktop_apps=(gedit gnome-terminal google-chrome-stable code libreoffice-calc libreoffice-writer xclip)
machine_tools=(qemu-system-x86 qemu-utils genisoimage ubuntu-cloudimage-keyring apt-utils)

mode=${1:-ask}
case $mode in
    ask | --check | --yes) ;;
    *) sed -n '2,6s/^# //p' "$0"; exit 2 ;;
esac

rust=$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)
# In this folder, even `cargo --version` would install Rust.
export RUSTUP_AUTO_INSTALL=0

show() {
    printf '  %-8s %-28s %s\n' "$1" "$2" "$3"
}

# Usage: report <key> <name> <what was found, or nothing>
report() {
    if [ -n "$3" ]; then
        show ok "$2" "$3"
    else
        show MISSING "$2" ""
        missing+=("$1")
    fi
}

is_missing() {
    case " ${missing[*]} " in *" $1 "*) ;; *) return 1 ;; esac
}

# Prints nothing for a package that is not installed.
package_version() {
    { dpkg-query -W -f '${db:Status-Status} ${Version}\n' "$1" 2>/dev/null || true; } | sed -n 's/^installed //p' | head -n 1
}

rust_found() {
    if { cargo clippy --version && cargo fmt --version; } >/dev/null 2>&1; then rustc --version; fi
}

cargo_deb_found() {
    if [ -n "$(rust_found)" ]; then cargo deb --version 2>/dev/null | grep -Fx "cargo-deb $cargo_deb"; fi || true
}

check() {
    local name
    missing=()
    missing_packages=()
    echo "Needed to build and test Qlyro:"
    for name in "${packages[@]}"; do
        report "$name" "$name" "$(package_version "$name")"
    done
    missing_packages=("${missing[@]}")
    report rustup rustup "$( (cd / && rustup --version) 2>/dev/null || true)"
    report rust "Rust $rust" "$(rust_found)"
    report cargo-deb "cargo-deb $cargo_deb" "$(cargo_deb_found)"
}

# Usage: show_optional <package>...
show_optional() {
    local name version
    for name in "$@"; do
        version=$(package_version "$name")
        show "$([ -n "$version" ] && echo ok || echo -)" "$name" "${version:-not installed}"
    done
}

check_optional() {
    echo
    echo "Only for run.sh, and for the checks in a hidden desktop (check.sh recorder, popup, window, paste, login):"
    show_optional "${desktop_tools[@]}"
    echo
    echo "Only for the checks with other apps (check.sh recorder, paste, login):"
    show_optional "${desktop_apps[@]}"
    echo
    echo "Only for the checks in a virtual machine (check.sh package, updates, package-paste):"
    show_optional "${machine_tools[@]}"
    if [ -w /dev/kvm ]; then show ok /dev/kvm "can be used"; else show - /dev/kvm "cannot be used by this account"; fi
    echo
}

install_cargo_deb() {
    local folder
    if [ "$(uname -m)" != x86_64 ]; then
        cargo install --locked "cargo-deb@$cargo_deb"
        return
    fi
    folder=$(mktemp -d)
    curl -fsSL --max-time 120 -o "$folder/cargo-deb.deb" \
        "https://github.com/kornelski/cargo-deb/releases/download/v$cargo_deb/cargo-deb_$cargo_deb-1_amd64.deb"
    sha256sum --quiet --check <<<"$cargo_deb_sum  $folder/cargo-deb.deb"
    dpkg-deb -x "$folder/cargo-deb.deb" "$folder"
    install -D "$folder/usr/bin/cargo-deb" "${CARGO_HOME:-$HOME/.cargo}/bin/cargo-deb"
    rm -r "$folder"
}

if ! command -v dpkg-query >/dev/null; then
    echo "This script needs Ubuntu or Debian. Qlyro is made for Ubuntu 22.04. It needs these packages there: ${packages[*]}" >&2
    exit 1
fi
system=$(sed -n 's/^PRETTY_NAME="\(.*\)"$/\1/p' /etc/os-release)
case $system in
    "Ubuntu 22.04"*) ;;
    *) printf 'WARNING: this is %s. Qlyro is built and tested only on Ubuntu 22.04.\n\n' "$system" ;;
esac

check
check_optional
if [ ${#missing[@]} = 0 ]; then
    echo "Everything needed is there. Build with ./scripts/build.sh"
    exit
fi
if [ "$mode" = --check ]; then
    echo "Install what is missing with ./scripts/setup.sh"
    exit 1
fi
if [ "$mode" = ask ]; then
    if [ ! -t 0 ]; then
        echo "There is no terminal to ask in. Run this again with --yes to install what is missing." >&2
        exit 1
    fi
    read -r -p "Install what is missing: ${missing[*]}? [y/N] " answer
    case $answer in [yY]*) ;; *) exit 1 ;; esac
fi

if [ ${#missing_packages[@]} != 0 ]; then
    sudo=sudo
    if [ "$(id -u)" = 0 ]; then sudo=; fi
    $sudo apt-get update
    $sudo env DEBIAN_FRONTEND=noninteractive apt-get install --yes --no-install-recommends "${missing_packages[@]}"
fi
if is_missing rustup; then
    curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none
fi
if is_missing rust; then rustup toolchain install --no-self-update; fi
if is_missing cargo-deb; then install_cargo_deb; fi

echo
check
if [ ${#missing[@]} != 0 ]; then
    echo "Something is still missing. The lines above this list say why." >&2
    exit 1
fi
echo "Ready. Open a new terminal, then build with ./scripts/build.sh"
