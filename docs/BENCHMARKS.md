# Benchmarks

Speed and memory after each stage, on the same PC.

## Build time and package size
2026-12-29, Ryzen 7 5700G with 16 threads, Rust 1.100.1. Each build started from an empty folder, without any cache.

| Build | Before | Now |
|---|---|---|
| `build.sh debug`, all programs | 45 s | 45 s |
| `build.sh debug` after a change in one file | | 1.1 s |
| `build.sh release`, all programs | 61.5 s | 55.6 s |
| `build.sh package`, with the `.deb` | | 56.5 s |
| Size of the `.deb` | 3.73 MB | 2.93 MB, with the licenses of the libraries |

The settings that were tried for the release build. These runs were not alone on the PC, so their times are only rough:

| Link-time optimization | Parts per library | Level | Clean build | `.deb` |
|---|---|---|---|---|
| thin | 16 | 3, as before | 63 s | 3.73 MB |
| off | 16 | 3 | 59 s | 3.98 MB |
| thin | 1 | 3 | 102 s | 3.47 MB |
| fat | 16 | 3 | 126 s | 3.51 MB |
| fat | 1 | 3 | 102 s | 3.35 MB |
| fat | 1 | 2 | 98 s | 3.03 MB |
| fat | 1 | s | 98 s | 2.48 MB |
| fat | 1 | z | 79 s | 2.44 MB |
| fat | 16 | s | 82 s | 2.57 MB |
| thin | 16 | s | 57 s | 2.68 MB |
| **thin** | **16** | **s, but SQLite 2, `qlyro-core` and `image` 3** | **56 s** | **2.91 MB** |

Three searches in 100,000 items, from builds that ran at the same time:

| Search | Level 3 | Level s | Chosen |
|---|---|---|---|
| Exact, no result | 5.9 ms | 7.8 ms | 5.6 ms |
| With letter case | 16.8 ms | 21.3 ms | 17.2 ms |
| In a tag with 50,000 items | 21.0 ms | 27.6 ms | 21.4 ms |

The app with 100,000 items, the build before and the chosen one in turn. The PC was in use, with other programs that build and test:

| | Session | Before | Chosen |
|---|---|---|---|
| Popup, typical | X11 | 46 to 47 ms | 44 to 46 ms |
| Popup, typical | Wayland | 34 ms | 33 to 35 ms |
| App memory after the start (PSS) | X11 | 50 MB | 50 MB |
| App memory after the start (PSS) | Wayland | 35 MB | 34 MB |
| App memory after 20 popups (PSS) | X11 | 60 MB | 64 to 66 MB |
| App memory after 20 popups (PSS) | Wayland | 40 MB | 39 MB |
| Recorder memory (PSS) | both | 4 MB | 4 MB |

- Slowest open after the first with the chosen build: 49 to 51 ms on X11 and 42 to 64 ms on Wayland. First open: 85 to 86 ms and 49 to 60 ms.
- Its searches, from `cargo bench`: a rare word 0.9 ms, a common word 0.3 ms, no result 5.2 ms, two letters 15 ms, one mistyped word 0.8 ms, with letter case 16.5 ms, regex 17.4 ms. Inside a tag with 50,000 items: 21 to 35 ms.
- **Over the target of 16 ms:** searches with letter case and with a regex, by up to 1.4 ms, and searches inside a tag with 50,000 items. The build before was within 0.4 ms of that next to it.
- Again on a PC with little else to do, 101 searches each: with letter case 15.9 ms, regex 16.7 ms, two letters 14.2 ms, no result 5.1 ms. So only the regex is over the target then, by 0.7 ms.

Reading a picture, best of two or three runs, with the app's own code. Each cell is the small picture of the list, and then the preview:

| Picture | Before | Chosen | Picture libraries and the app at level 3 |
|---|---|---|---|
| Photo, 12 MP, JPEG | 70 and 103 ms | 64 and 115 ms | 72 and 103 ms |
| Photo, 3 MP, PNG | 21 and 34 ms | 27 and 43 ms | 21 and 34 ms |
| Photo, 3 MP, WebP | 49 and 61 ms | 70 and 86 ms | 49 and 62 ms |
| Screenshot, 1080p, PNG | 8 and 18 ms | 12 and 25 ms | 8 and 18 ms |
| Screenshot, 4K, PNG | 28 and 47 ms | 41 and 69 ms | 28 and 47 ms |
| Screenshot, 4K, lossless WebP | 74 and 93 ms | 107 and 135 ms | 75 and 93 ms |
| Screenshot, 4K, TIFF | 51 and 69 ms | 62 and 90 ms | 50 and 68 ms |
| Screenshot, 4K, BMP | 40 and 58 ms | 41 and 68 ms | 41 and 59 ms |
| GIF, 1080p | 9 and 18 ms | 11 and 25 ms | 9 and 17 ms |
| Size of the `.deb` | 3.73 MB | 2.93 MB | 3.27 MB |

Compression of the package that was chosen: `xz` level 6, which cargo-deb uses, gives 2.906 MB, its highest level 2.907 MB, and that with the filter for x86 programs 2.954 MB. With two of the other settings, `zstd` was 9 to 10% larger than `xz` at level 19, and 3 to 7% at its highest level.

## Compared with Clipboard Indicator
2026-12-29, Qlyro 0.1.4 and version 47 of the extension from extensions.gnome.org, set to its most items, 200. Each ran alone in a hidden GNOME 42 session, with the same texts and without animations. A small extension for the test read the times inside GNOME Shell. Typical values:

| | Qlyro, X11 | Qlyro, Wayland | Extension, X11 | Extension, Wayland |
|---|---|---|---|---|
| Open with 200 texts | 56 ms | 47 ms | 33 to 35 ms | 31 ms |
| Open with 100 texts of 100 KB | | | 21 ms | 19 ms |
| Open with 100,000 texts | 56 ms | 43 ms | | |
| Find a word in 200 texts | 0.03 to 0.3 ms | | 0.4 to 0.5 ms | 0.4 to 0.5 ms |
| Find a word in 100 texts of 100 KB | 0.04 to 0.4 ms | | 2.8 to 2.9 ms | 2.8 to 3.5 ms |
| Find a word in 100,000 texts | 0.2 to 5.1 ms | | | |
| Pause at a copy of 100 characters | 2 ms | 2 ms | 2 ms | 2 ms |
| The same with 100 texts of 100 KB in the history | 2 ms | 2 ms | 20 to 25 ms | 23 ms |
| Pause at a copy of 1 MB | 2 ms | 2 ms | 23 ms | 23 ms |
| Pause at a copy of 10 MB | 2 ms | 2 ms | 230 ms | 226 ms |

- **Open:** from the key press until the content is on the screen. The other tables here end sooner, when the app has drawn its first frame, which on X11 is about 11 ms before GNOME shows it.
- **Find a word:** the search alone, without drawing the result. Qlyro's does not depend on the session.
- **Pause:** the longest time in which GNOME Shell does nothing else. Without any clipboard manager it is 2 ms too, so Qlyro adds nothing.
- Twice on X11, GNOME did not answer for more than 10 seconds with the extension: once during 200 copies of 50 KB without a break, and once at a copy of 10 MB. The second case went well when it was repeated, and the cause is not known, so the README does not mention it.
- Both saved 50 of 50 copies that were made 50 ms apart.

## Stage 3 (full app)
100,000 items, release build, same PC, which was in use during the runs.

Window, in hidden sessions, from the key press to the new text on the right side:

| Step | X11 | Wayland |
|---|---|---|
| Open the window | 60 to 80 ms | 55 to 160 ms |
| The list is there with the first item | 0.37 to 0.56 s | 0.26 to 0.31 s |
| The same with 6 items | 0.21 to 0.26 s | 0.15 to 0.20 s |
| Arrow keys and Page Down | 18 to 27 ms | 19 to 29 ms |
| Jump to the oldest item | 0.22 s | 0.06 s |

- The second and third line include the time that the test itself needs to read the window.
- A new copy while the window is open costs about 0.2 s of processor time on X11 and 0.14 s on Wayland. While it is closed: 20 to 60 ms.
- 12 seconds after the last key, the open window uses no processor time.
- App memory without its share of common libraries (PSS): 53 MB on X11 and 39 MB on Wayland after the start, 83 MB and 64 MB with the window open. The target of under 100 MB while idle holds there.
- **Over 100 MB after use on X11:** after a search and new copies it is 115 to 122 MB, and 98 MB on Wayland. About 40 MB of that is the history file, which the system can take back.
- Recorder: 5 MB (PSS). No measurable CPU in 5 seconds.
- Popup: opens in 42 ms on X11 (at most 48, first time 81) and 32 ms on Wayland (at most 46, first time 48).

Recorder: finding the program behind a copy takes 0.13 to 0.33 ms, on a thread that no copy waits for. The list of open apps takes 0.9 ms on X11 and 6 ms on Wayland.

Storage and search, from the same benchmark as before:

| Step | Time |
|---|---|
| Search inside a small tag, no result | 4.2 ms, with two letters 9.4 ms |
| Search inside a tag with 50,000 items | 17 to 34 ms |
| First page of a tag | 0.24 ms, with 50,000 items 17 ms |
| Number of items in each tag | 1.9 ms |
| Count the kept items, for each key press in the search | 0.01 ms, without its index 13 ms |
| Delete a tag with 50,000 items | 0.18 s |
| Export | 0.23 s |
| Check an export file | 1.4 s |
| Import into an empty history | 21.5 s, in batches, while the app stays usable |

- **Over the target of 16 ms:** searching inside a tag with 50,000 items. Tags are set by hand, so one of that size is not expected.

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
