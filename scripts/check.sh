#!/usr/bin/env bash
# Checks a change to Qlyro.
# Usage: check.sh [what] [x11 | wayland]
# - nothing: format, lint, tests and scripts. A pull request must pass these.
# - recorder, popup, window, paste, login: the development build with real apps, keys and mouse, in a hidden desktop
# - package, updates, package-paste: the package in a virtual machine with a real Ubuntu desktop
# - x11, wayland: only this session, for recorder, popup and window
set -euo pipefail
cd "$(dirname "$0")/.."
PATH=$HOME/.cargo/bin:$PATH

what=${1:-all}
shift || true
case $what in
    all)
        cargo fmt --check
        cargo clippy --locked --all-targets -- -D warnings
        cargo test --locked
        /usr/bin/python3 tools/release/test_changelog.py
        if command -v shellcheck >/dev/null; then
            shellcheck scripts/*.sh
        else
            echo "shellcheck is not installed, so the scripts are not checked here. GitHub checks them."
        fi
        ;;
    recorder | popup | window | paste | login)
        cargo build
        exec /usr/bin/python3 "tools/session/check_$what.py" "$@"
        ;;
    package | updates) exec /usr/bin/python3 "tools/package/check_$what.py" "$@" ;;
    package-paste) exec /usr/bin/python3 tools/package/check_paste.py "$@" ;;
    *) sed -n '2,7s/^# //p' "$0"; exit 2 ;;
esac
