# Benchmarks

Speed and memory after each stage, on the same PC.

## Stage 2 (bar icon and popup)
Popup with 100,000 items, release build, two runs of 20 opens with the real shortcut, from the press of `V` to the first drawn frame. Target: 50 ms. Run `check_popup.py` with the path of a filled history to repeat it.

| Session | Typical | Slowest after the first | First |
|---|---|---|---|
| X11 | 40 to 41 ms | 46 to 51 ms | 79 to 93 ms |
| Wayland | 32 to 33 ms | 34 to 46 ms | 46 to 55 ms |

- The PC was in use during these runs (load 4.5).
- The first open after each start of the app: 47 to 56 ms on X11 and 45 to 64 ms on Wayland.
- **Over the target:** the very first shortcut of a session on X11 takes 79 to 93 ms, and up to 122 ms in a separate test. With any other custom shortcut pressed before it, it took 51 to 74 ms, so most of the extra time is GNOME's own first use of a custom shortcut.
- App memory without its share of common libraries (PSS): 50 MB on X11 and 36 MB on Wayland after the start. After an open and a search it is 84 MB and 72 MB, of which about 30 MB is the history file, which the system can take back. With all shared libraries counted (RSS) it is 151 MB and 103 MB.
- Recorder memory: 4 MB (PSS).

Storage and search, same benchmark as stage 1:

| Search | Typical | Slowest |
|---|---|---|
| Exact, no result | 5.3 ms | 5.5 ms |
| Two letters, no result | 13.8 ms | 16.7 ms |
| A common word and a short one, no result | 12.8 ms | 13.1 ms |
| One mistyped word | 0.9 ms | 1.1 ms |
| Two mistyped words | 2.5 ms | 2.8 ms |
| Case-sensitive, no result | 14.7 ms | 15.3 ms |
| Regex, rare | 15.8 ms | 16.3 ms |

- If the short word is in some item but never together with the common word, about 4 ms are added.
- First page of the list: 0.2 ms. Clear all: 38 ms. Undo: 15 to 23 ms. Deleting 100,000 items for good: 1.1 s, on a thread that nothing waits for.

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

## Stage 1 (recorder and search)
100,000 items, 118 MB file, 15 runs of each search, from `cargo bench -p qlyro-core --bench history`. Target: 16 ms, one frame of a 60 Hz screen.

| Search | Typical | Slowest |
|---|---|---|
| Exact, rare word | 0.8 ms | 3.0 ms |
| Exact, common word, first 50 | 0.2 ms | 0.2 ms |
| Exact, middle of a word | 0.6 ms | 0.8 ms |
| Exact, no result | 5.1 ms | 5.3 ms |
| Two letters, no result | 10.7 ms | 13.6 ms |
| All words, any order | 2.0 ms | 2.5 ms |
| One mistyped word | 0.8 ms | 0.9 ms |
| Two mistyped words | 2.5 ms | 2.9 ms |
| Case-sensitive, no result | 12.2 ms | 13.4 ms |
| Regex, rare | 12.9 ms | 13.8 ms |

- Open the search: 23 ms, once. After old items are removed, the next search that finds too little can take this long again, because it reads the word list again.
- Save one copy when the history is full: 1.1 ms typical.
- Slowest single save while adding 100,000 items: 91 ms in one run and 364 ms in another. The clipboard thread does not wait for it.
- Two letters, case-sensitive and regex searches read every item, so their time grows with the history.
- Recorder when idle: no measurable CPU in 5 seconds. 10 MB of memory on X11 and 58 MB on Wayland, after two 100 MB copies and then a small one.
- Fast copies under heavy load: with about 10 test programs running at once, 10 of 182 runs lost at least one of their 50 copies made 20 ms apart. The test app stood still for up to 31 ms and the recorder got events up to 8 ms late, so an earlier copy was sometimes gone before it was read. The version before this change lost copies under the same load too: 1 of 48 runs, against 2 of 48. Without that load, and in both real sessions, all 50 are saved.
