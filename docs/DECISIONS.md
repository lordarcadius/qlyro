# Decisions

Each settled choice and the reason for it. Dates are when it was decided.

## 2026-12-23: X11 and Wayland, both from one app
Vipul uses X11 daily, so X11 comes first. This replaces the earlier Wayland-only choice. Tested on Ubuntu 22.04, GNOME 42.9 and GTK 4.6.9 in hidden X11 and Wayland sessions. A real Wayland login is still to do.

- **One recorder for both sessions.** It uses X11 selection events: directly on X11, through XWayland on Wayland. Both caught 50 of 50 copies made 100 ms apart and 50 of 50 made 20 ms apart.
- **Use a separate X11 property for each transfer.** After a timeout, late data from the old transfer mixed into the next one.
- **Time out a stuck transfer and move on.** GTK 4.6.9 on X11 never sends a copy larger than 16 MB. Two ordinary apps could not pass 20 MB between them either.
- **Save each text once.** X11 apps offer the same text as `UTF8_STRING`, `STRING`, `TEXT` and `COMPOUND_TEXT` as well.
- **Put copies back after the source app closes.** On both sessions GNOME keeps only plain text. With all saved formats put back, a spreadsheet kept its colours and formula after Calc was closed.
- **Find the active app through the accessibility service on Wayland.** It named GTK4, gedit, LibreOffice, Chrome and Terminal correctly with default settings. Its cost in Chrome is not measured yet: check in stage 3.
- **Paste with `Ctrl+V`, or `Ctrl+Shift+V` in terminals.** If the app is unknown, `Shift+Insert` worked in Terminal, gedit and Chrome when the middle-click clipboard held the same text.
- **Send and read whole messages between the shortcut command and the popup.** A message sent in pieces crashed the test popup.

## 2026-12-23: Stage 0 results
- **Use GTK's CPU renderer (`GSK_RENDERER=cairo`) for the popup.** With the default GPU renderer, GTK sometimes never sent the picture, so the popup stayed invisible (6 of 80 opens in one run). With the CPU renderer, every open worked: 260 on Wayland in the first test, then 100 on each session with clicks and typing in another app before each open.
- **Draw the popup inside a transparent, maximised window.** A Wayland app cannot place its own window. This gives a centred popup on both sessions.
- **Skip a copy when `x-kde-passwordManagerHint` is present, whatever its value.** The mark is visible through XWayland. Its value could not be tested, because the GTK 4 test app cannot send it.
- **Show recent items in the bar menu.** One click opens it and one click copies. It uses the tray support that Ubuntu ships.
- **Never use a format name as a file name.** LibreOffice's names are too long and contain special characters.

## 2026-12-23: Scope and approach
- V1 follows the Clipboard Indicator flow as a standalone app. See `PLAN.md`.
- Claude writes the code in a session. Kronos runs the tests and reviews each stage from stage 1.
- The paste helper is not approved yet. It is needed only for stage 4 on Wayland.
