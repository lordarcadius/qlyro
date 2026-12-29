#!/usr/bin/python3
"""Opens the development build of Qlyro on an X11 desktop of its own, in a window, until somebody closes it."""
import os

from session import Session, wait_for

BUILD = os.path.realpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../target/debug"))

with Session("x11", window=True) as session:
    session.start_shortcuts()
    session.run(BUILD + "/qlyro-recorder")
    wait_for("the recorder", lambda: os.path.exists(session.path("xdg_data_home/qlyro/recorder.sock")))
    session.run(BUILD + "/qlyro")
    print("Qlyro is open. Close the window or press Ctrl+C to end it.", flush=True)
    try:
        session.server.wait()
    except KeyboardInterrupt:
        pass
