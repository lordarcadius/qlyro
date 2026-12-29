#!/usr/bin/env bash
# Builds Qlyro and opens it on a desktop of its own, in a window.
# - It has its own clipboard, history and settings, so the Qlyro that you use notices nothing.
# - The desktop is X11, also when yours is Wayland.
# - Press Ctrl+Shift to send all keys to the window, such as Super+V, and again to get them back.
# - Close the window or press Ctrl+C here to end it. Its history is deleted then.
set -euo pipefail
cd "$(dirname "$0")/.."
PATH=$HOME/.cargo/bin:$PATH

cargo build
exec /usr/bin/python3 tools/session/try_app.py
