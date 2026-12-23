# Decisions

Each settled choice and the reason for it. Dates are when it was decided.

## 2026-12-23: Stage 0 results
Tested on Ubuntu 22.04, GNOME 42.9, GTK 4.6.9, in a hidden Wayland session. Not yet repeated in a real Wayland login.

- **Record copies through XWayland.** A background listener saw text, HTML, images and files copied in a Wayland app. It caught 50 of 50 copies made 100 ms apart and 50 of 50 made 20 ms apart. A 100 MB text arrived intact in 0.7 s for two formats, and GNOME stayed responsive.
- **Use GTK's CPU renderer (`GSK_RENDERER=cairo`) for the popup.** With the default GPU renderer, GTK sometimes never sent the picture, so the popup stayed invisible (6 of 80 opens in one run). With the CPU renderer, 260 of 260 opens worked.
- **Draw the popup inside a transparent, maximised window.** A Wayland app cannot place its own window. This gives a centred popup.
- **Put copies back after the source app closes.** GNOME alone keeps only plain text. With all saved formats put back, a spreadsheet kept its colours and formula after Calc was closed.
- **Skip a copy when `x-kde-passwordManagerHint` is present, whatever its value.** The mark is visible through XWayland. Its value could not be tested, because the GTK 4 test app cannot send it.
- **Save each text once.** The same text is offered under several names, such as `UTF8_STRING`. Storing every one doubles the space.
- **Show recent items in the bar menu.** One click opens it and one click copies. It uses the tray support that Ubuntu ships.
- **Never use a format name as a file name.** LibreOffice's names are too long and contain special characters.

## 2026-12-23: Scope and approach
- V1 follows the Clipboard Indicator flow as a standalone app. See `PLAN.md`.
- Wayland only, with XWayland used only to record copies and put them back.
- Claude writes the code in a session. Kronos runs the tests and reviews each stage from stage 1.
- The paste helper is not approved yet. It is needed only for stage 4.
