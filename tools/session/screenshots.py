#!/usr/bin/python3
"""Takes the README's pictures of the popup and the window into docs/images, in the light and the dark theme."""
import io
import os
import sqlite3
import time

from PIL import Image, ImageChops, ImageDraw

from app_check import HERE, AppCheck
from session import Session

IMAGES = os.path.realpath(os.path.join(HERE, "../../docs/images"))
BACKGROUND = {"light": "#dfe5e9", "dark": "#0c0e10"}
SCHEME = {"light": "default", "dark": "prefer-dark"}
MARGIN = 12


def photo():
    """A small landscape, so that no picture of somebody else is needed."""
    image = Image.new("RGB", (960, 600))
    draw = ImageDraw.Draw(image)
    for y in range(600):
        draw.line((0, y, 960, y), fill=(255 - y // 8, 196 - y // 10, 140 + y // 8))
    draw.ellipse((640, 130, 760, 250), fill=(255, 244, 214))
    draw.polygon([(0, 430), (230, 220), (430, 400), (620, 260), (960, 470), (960, 600), (0, 600)], fill=(86, 98, 132))
    draw.polygon([(0, 520), (300, 390), (560, 520), (780, 430), (960, 520), (960, 600), (0, 600)], fill=(45, 56, 84))
    data = io.BytesIO()
    image.save(data, "PNG")
    return data.getvalue()


COPIES = [
    "Buy milk, bread and coffee",
    "ssh deploy@staging.example.com",
    "#00647c",
    {"text/uri-list": b"file:///usr/share/doc/bash/README.gz\r\n", "x-special/gnome-copied-files": b"copy\nfile:///usr/share/doc/bash/README.gz"},
    "SELECT name, total FROM orders WHERE total > 100 ORDER BY total DESC;",
    "https://doc.rust-lang.org/book/",
    {"image/png": photo()},
    {"text/html": b"<h2>Meeting on Thursday</h2><p>Bring the <b>release plan</b> and the numbers for March.</p>",
     "text/plain;charset=utf-8": b"Meeting on Thursday\nBring the release plan and the numbers for March."},
    "git log --oneline --since='2 weeks ago'",
]
TAGS = {"work": ("SELECT%", "Meeting%"), "commands": ("ssh%", "git%")}


def take(session, name):
    """Saves what stands in front of the plain background, with a margin."""
    path = session.path("shot.png")
    session.screenshot(path)
    with Image.open(path) as image:
        below_bar = image.convert("RGB").crop((0, 40, *image.size))
    plain = Image.new("RGB", below_bar.size, below_bar.getpixel((5, 5)))
    left, top, right, bottom = ImageChops.difference(below_bar, plain).getbbox()
    shown = below_bar.crop((left - MARGIN, top - MARGIN, right + MARGIN, bottom + MARGIN))
    shown.save(f"{IMAGES}/{name}.png", optimize=True)
    print(name, shown.size, flush=True)


with Session("x11") as session:
    os.makedirs(IMAGES, exist_ok=True)
    session.set("org.gnome.desktop.background", "picture-options", "'none'")
    session.set("org.gnome.desktop.background", "picture-uri", "''")
    app = AppCheck(session)
    app.set(setup_done=1)
    session.start_shortcuts()
    app.start_copier()
    app.start("--background")
    for formats in COPIES:
        app.save(formats)
    with sqlite3.connect(app.folder + "/history.db", isolation_level="IMMEDIATE") as db:
        for tag, texts in TAGS.items():
            number = db.execute("INSERT INTO tags (name) VALUES (?)", (tag,)).lastrowid
            for text in texts:
                db.execute("INSERT INTO item_tags (tag, item) SELECT ?, id FROM items WHERE text LIKE ?", (number, text))
        db.execute("UPDATE items SET pinned = 1 WHERE text LIKE 'ssh%'")
    time.sleep(1)
    for theme in ("light", "dark"):
        session.set("org.gnome.desktop.background", "primary-color", f"'{BACKGROUND[theme]}'")
        session.set("org.gnome.desktop.interface", "color-scheme", f"'{SCHEME[theme]}'")
        time.sleep(1)
        session.run(app.build + "/qlyro", "open")
        app.wait_for_popup()
        time.sleep(1)
        take(session, f"popup-{theme}")
        app.press("esc")
        app.closes()
        session.run(app.build + "/qlyro", "window")
        time.sleep(2)
        app.press("home", "down", "down")
        time.sleep(1)
        take(session, f"window-{theme}")
        app.press("alt+f4")
        time.sleep(1)
