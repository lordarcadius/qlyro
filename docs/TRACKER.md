# Tracker

Status is one of: to do, building, testing, done. A feature is done only after its test passes on X11 and Wayland and the Kronos check passes.

## Stages

- Stage 0, proof: done on X11 and Wayland, in hidden sessions. Real Wayland login check: before release.
- Stage 1: done on X11 and Wayland, in hidden sessions. The Kronos check passed.
- Stage 2: done on X11 and Wayland, in hidden sessions. The Kronos check passed. It ran `cargo test` and read the code. The checks in hidden sessions were run by Claude.
  - Open, for Vipul to accept or not: the very first shortcut of an X11 session opens the popup in 79 to 122 ms, over the 50 ms target. See `BENCHMARKS.md`.
- Stage 3: to do.
- Stage 4: to do.
- Stage 5: to do.

## Stage 1 features

| No. | Feature | Status | X11 | Wayland | Proved by |
|---|---|---|---|---|---|
| 1 | Text, rich text, images and files in original formats | done | pass | pass | `saves_every_format_unchanged`, real apps |
| 2 | Every copy saved, including fast ones | done | pass | pass | `saves_50_copies_made_20_ms_apart`, `saves_a_small_copy_made_during_a_100_mb_copy`, real apps |
| 3 | Duplicates move to the top | done | pass | pass | `a_repeated_copy_moves_to_the_top_with_its_newest_formats`, real apps |
| 4 | Limits by count and size, auto-clear on a timer or at restart | done | pass | pass | limit and clear tests in `store.rs`, `skips_a_copy_over_the_size_limit`, `saves_the_next_copy_after_one_over_the_size_limit`, `a_cleared_copy_returns_only_when_it_is_copied_again`, timed clear with gedit |
| 5 | Skip passwords marked by password managers | done | pass | pass | the three `never_saves_a_password` tests, `a_slow_older_copy_changes_nothing_about_a_newer_secret`, real apps |
| 6 | Private mode | done | pass | pass | `saves_nothing_in_private_mode`, `private_mode_counts_from_the_moment_of_the_copy`, `a_leftover_picture_can_be_any_format_of_the_copy`, real apps |
| 8 | Option to trim spaces | done | pass | pass | `trims_only_when_asked` |
| 9 | Instant search that finds near words | done | pass | pass | search tests in `search.rs`, benchmark |
| 10 | Case-sensitive and regex search | done | pass | pass | `case_sensitive_search_is_exact_only`, `regex_search_reports_a_bad_pattern` |

"Real apps" means `tools/session/check_recorder.py`, run on both sessions with gedit, Chrome, LibreOffice Calc and a GTK 4 app. The recorder is the same program on both. Storage and search do not depend on the session.

## Stage 2 features

| No. | Feature | Status | X11 | Wayland | Proved by |
|---|---|---|---|---|---|
| 11 | Bar menu with recent items, click to copy | done | pass | pass | `the bar menu opens the popup`, `a click in the bar menu copies an item` |
| 12 | Centred popup with search | done | pass | pass | `the popup takes typing at once`, `a mistyped search finds the item`, `a click outside closes the popup`, speed run |
| 13 | Shortcuts: open, next, previous, clear, private mode | done | pass | pass | the shortcut checks, `setup adds five shortcuts and keeps the person's own`, `holding the shortcut opens or closes the popup once` |
| 14 | Pin | done | pass | pass | `Ctrl P pins an item`, `a pinned item outlives the limit`, `clear leaves the pinned items`, pin tests in `store.rs` |
| 15 | Delete and clear, with confirm and undo | done | pass | pass | `Ctrl Z brings it back`, `clear asks first`, `Undo in the notification brings all back`, `a removed item does not come back after a crash` |
| 16 | Image and text preview | done | pass | pass | `Space shows a picture large, and the panel keeps its size`, `a preview of 107 MB of text does not block the popup` |
| 17 | Copy as plain text | done | pass | pass | `Shift Enter copies only the plain text` |
| 18 | Full keyboard control | done | pass | pass | `match case works with keys`, `regex search works with keys`, `the private button works with keys`, `the clear button works with keys`, and all checks without a click |
| 19 | Light and dark themes | done | pass | pass | `the popup follows the desktop's light and dark style`, `a chosen theme wins` |
| 20 | Optional notifications | done | pass | pass | `a notification for each copy, only when chosen`, `a password is in no notification and no log` |
| 21 | First-run setup and start at login | done | pass | pass | `nothing changes before setup is finished`, `both programs start at login`, the four `Settings` checks, `only the new shortcut opens the popup`, `check_login.py` with a real systemd |

The names are the checks of `tools/session/check_popup.py`, which uses the app with keys and mouse on both sessions. `check_login.py` runs on X11 only, because systemd does the same on both.

## Stage 3 features

| No. | Feature | Status | X11 | Wayland | Proved by |
|---|---|---|---|---|---|
| 7 | Ignore chosen apps | to do | | | |
| 22 | Complete history | to do | | | |
| 23 | Tags that also work as folders | to do | | | |
| 24 | Edit text | to do | | | |
| 25 | Export and import | to do | | | |
| 26 | All settings | to do | | | |

## Stage 4 features

| No. | Feature | Status | X11 | Wayland | Proved by |
|---|---|---|---|---|---|
| 27 | Auto-paste, with the right shortcut in terminals | to do | | | |

## Later versions

- Snippets, text transforms, multi-paste, paste queue, Ctrl+1 to 9, emoji picker, quick actions.
- Type recognition and filters, most-used sorting, app names, secret detection with auto-delete, ignore text patterns, middle-click clipboard, accent colour.
