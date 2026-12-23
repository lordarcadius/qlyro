# Benchmarks

Speed and memory after each stage, on the same PC.

## Stage 0 (test scripts, not the real app)
- Popup, CPU renderer, 260 opens: first frame 14 to 41 ms. Target: 50 ms.
- Popup keyboard focus, 130 opens with a new window each time: 25 to 53 ms.
- Popup memory: 46 to 53 MB (Python script). Target for the app: under 100 MB.
- Record 100 MB of text: 738 ms for two formats.
- Paste 100 MB of text into a Wayland app: 475 ms.
- Record 20 spreadsheet formats: 30 ms.

On both sessions, with another app in use before each open:
- Shortcut to popup hearing it: 16 to 17 ms typical, 21 ms at most.
- First frame after that: 16 to 17 ms typical. At most 21 ms on X11 and 36 ms on Wayland.
- X11, 100 MB from a GTK3 app to the test recorder: 200 ms.
- X11, 100 MB from the test recorder to a GTK4 app: 707 ms.
