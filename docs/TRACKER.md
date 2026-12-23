# Tracker

Status is one of: to do, building, testing, done. A feature is done only after its test passes on X11 and Wayland and the Kronos check passes.

## Stages

- Stage 0, proof: done on X11 and Wayland, in hidden sessions. Real Wayland login check: before release.
- Stage 1: done on X11 and Wayland, in hidden sessions. The Kronos check passed.
- Stage 2: to do.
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

### Small issues left from the last Kronos check
None of them blocked stage 1. Found by reading the code, not reproduced yet.

- `capture.rs`: when an extra format is over the size limit, copying the same content again can replace the item's full formats with fewer.
- `clip.rs`: with trim on (off by default), a copy whose text is only spaces is dropped even if it also holds a picture.
- `search.rs`: a common word together with a short word that matches nothing may take longer than 16 ms. The benchmark does not cover it.

## Stage 2 features

| No. | Feature | Status | X11 | Wayland | Proved by |
|---|---|---|---|---|---|
| 11 | Bar menu with recent items, click to copy | to do | | | |
| 12 | Centred popup with search | to do | | | |
| 13 | Shortcuts: open, next, previous, clear, private mode | to do | | | |
| 14 | Pin | to do | | | |
| 15 | Delete and clear, with confirm and undo | to do | | | |
| 16 | Image and text preview | to do | | | |
| 17 | Copy as plain text | to do | | | |
| 18 | Full keyboard control | to do | | | |
| 19 | Light and dark themes | to do | | | |
| 20 | Optional notifications | to do | | | |
| 21 | First-run setup and start at login | to do | | | |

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
