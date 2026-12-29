# Tracker

Status is one of: to do, building, testing, done. A feature is done only after its test passes on X11 and Wayland and the Kronos check passes.

## Stages

- Stage 0, proof: done on X11 and Wayland, in hidden sessions.
- Stage 1: done on X11 and Wayland, in hidden sessions. The Kronos check passed.
- Stage 2: done on X11 and Wayland, in hidden sessions. The Kronos check passed. It ran `cargo test` and read the code. The checks in hidden sessions were run by Claude.
  - Accepted by Vipul on 2026-12-24: the very first shortcut of an X11 session opens the popup in 79 to 122 ms, over the 50 ms target. See `BENCHMARKS.md`.
- Stage 3: done on X11 and Wayland, in hidden sessions. The Kronos check passed. It ran `cargo test` and read the code. The checks in hidden sessions were run by Claude.
  - Accepted by Vipul on 2026-12-24, both with 100,000 items. See `BENCHMARKS.md`.
    - Memory on X11 after a search is 115 to 122 MB. The target of 100 MB is for the idle app, which takes 53 MB.
    - Searching inside a tag with 50,000 items takes 17 to 34 ms, over the target of 16 ms.
- Stage 4, X11: done, in hidden sessions. The Kronos check passed. It ran `cargo test` and read the code. The checks in hidden sessions were run by Claude.
- Stage 4, Wayland: done, in the virtual machine with real logins and real apps. Vipul approved the helper on 2026-12-24. The Kronos check passed. It ran `cargo test` and read the code. The checks in the machine were run by Claude.
- Stage 5: done as far as it goes without this PC. The package installs, upgrades and is removed cleanly in a virtual machine with a real Ubuntu 22.04 desktop, with real logins on X11 and Wayland. The Kronos check passed. It ran `cargo test` and read the code. The checks in the machine were run by Claude.
  - Open, for Vipul to do: install it on this PC, log in once with Wayland, and use it daily.
- Stage 6, releases and updates: testing. Updates with `apt` and with the button work in the virtual machine, on X11 and Wayland from a repository with a key for tests, and on X11 from the real repository. Version 0.1.3 was the first release.
  - The download pages at `downloads.vipuljha.com` are live since 2026-12-29. A package downloaded from there was the same as the one on GitHub.
  - The files for apt moved to `downloads.vipuljha.com/apt/qlyro` on 2026-12-29. 0.1.4 is the first version that knows this address. The checks in the machine passed with it on X11 and Wayland, from a repository with a key for tests.
  - Open: the Kronos check. For Vipul to do: install 0.1.4 on this PC by hand once, when it is out, and keep the backup of the signing key somewhere safe.

## Stage 1 features

| No. | Feature | Status | X11 | Wayland | Proved by |
|---|---|---|---|---|---|
| 1 | Text, rich text, images and files in original formats | done | pass | pass | `saves_every_format_unchanged`, `leaves_out_names_that_only_work_inside_one_app`, real apps, `LibreOffice Writer gets its older copy back` |
| 2 | Every copy saved, including fast ones | done | pass | pass | `saves_50_copies_made_20_ms_apart`, `saves_a_small_copy_made_during_a_100_mb_copy`, real apps |
| 3 | Duplicates and items copied from Qlyro move to the top | done | pass | pass | `a_repeated_copy_moves_to_the_top_with_its_newest_formats`, real apps, the three tests of `move_to_top` in `store.rs`, `a copied item goes to the top`, `a copied item keeps its place when the setting is off` and `these two shortcuts leave the order alone` of `check_popup.py`, `the copied item goes to the top and stays chosen` and `a new first row comes into view` of `check_window.py` |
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
| 11 | Bar icon: a click opens the popup, a right click opens Settings | done | pass | pass | `a click on the bar icon opens the popup, ready for typing`, `a second click closes it, and it stays closed`, `the bar icon shows private mode`, `the bar icon has no box around it under the mouse`, `the icon comes back with the bar, and is nowhere without it`, `the icon comes when the app starts before the bar`, on Wayland `the icon comes back after a crash of XWayland, with private mode set in the meantime` and `a click on that icon opens the popup`, and `a right click on the bar icon opens the settings for the keyboard` of `check_window.py` |
| 12 | Centred popup with search | done | pass | pass | `the popup takes typing at once`, `a mistyped search finds the item`, `a click outside closes the popup`, speed run |
| 13 | Shortcuts: open, next, previous, clear, private mode | done | pass | pass | the shortcut checks, `setup adds five shortcuts and keeps the person's own`, `holding the shortcut opens or closes the popup once` |
| 14 | Pin | done | pass | pass | `Ctrl P pins an item`, `a pinned item outlives the limit`, `clear leaves the pinned items`, pin tests in `store.rs` |
| 15 | Delete and clear, with confirm and undo | done | pass | pass | `Ctrl Z brings it back`, `clear asks first`, `Undo in the notification brings all back`, `a removed item does not come back after a crash` |
| 16 | Image and text preview | done | pass | pass | `Space shows a picture large, and the panel keeps its size`, `a preview of 107 MB of text does not block the popup` |
| 17 | Copy as plain text | done | pass | pass | `Shift Enter copies only the plain text` |
| 18 | Full keyboard control | done | pass | pass | `match case works with keys`, `regex search works with keys`, `the private button works with keys`, `the clear button works with keys`, and all checks without a click |
| 19 | Light and dark themes | done | pass | pass | `the popup follows the desktop's light and dark style`, `a chosen theme wins` |
| 20 | Optional notifications | done | pass | pass | `a notification for each copy, only when chosen`, `a password is in no notification and no log` |
| 21 | First-run setup and start at login | done | pass | pass | `nothing changes before setup is finished`, `both programs start at login`, the settings checks of `check_window.py`, `check_login.py` with a real systemd |

The names are the checks of `tools/session/check_popup.py`, which uses the app with keys and mouse on both sessions. `check_login.py` runs on X11 only, because systemd does the same on both.

## Stage 3 features

| No. | Feature | Status | X11 | Wayland | Proved by |
|---|---|---|---|---|---|
| 7 | Ignore chosen apps | done | pass | pass, apart from the known limit | the `ignored app` checks of `check_recorder.py`, `an open app can be chosen to be ignored`, `its copies are not saved from then on` |
| 22 | Complete history | done | pass | pass | `the app opens with all items, ready for typing`, `End reaches the oldest item`, `the scroll bar reaches the oldest item`, `finds_every_change_of_a_long_history` |
| 23 | Tags that also work as folders | done | pass | pass | `a tag shows only its items`, `tagged items outlive a clear and the limits`, `a tag is deleted after a question, and its item stays`, tag tests in `store.rs` |
| 24 | Edit text | done | pass | pass | `an edited item keeps its place, pin and tag`, `only the new text can be found`, `the clipboard gets the new text`, `closing asks before it drops an unsaved text` |
| 25 | Export and import | done | pass | pass | `importing it again changes nothing`, `a foreign file is refused and changes nothing`, `the import raises the limits when asked to, and brings all back exactly`, tests in `transfer.rs` |
| 26 | All settings | done | pass | pass | one check for each switch, choice, limit and shortcut, `a lower limit asks first, and Esc keeps all`, `private mode works at once` |

The names are the checks of `tools/session/check_window.py`, which uses the window with keys and mouse on both sessions, and the tests of `cargo test`.

## Stage 4 features

| No. | Feature | Status | X11 | Wayland | Proved by |
|---|---|---|---|---|---|
| 27 | Auto-paste, with the right shortcut in terminals | done | pass | pass | `tools/session/check_paste.py` on X11 and `tools/package/check_paste.py` on Wayland, both with gedit, GNOME Terminal, Chrome, VS Code and LibreOffice Writer and with other layouts. `finds_the_key_in_the_layout_in_use`, `knows_if_the_usual_key_types_v`, `knows_two_commands`, `obeys_only_the_person_at_the_screen`, `on_wayland_it_answers_once_gnome_took_a_picked_item_over` |

On Wayland, each of these runs of 100 pastes, with two items in turn, arrived in full: gedit and GNOME Terminal, both from the popup and the bar menu of that time, and an app that does not name itself, from the popup. On a machine with twice as much work as processors, 80 of 80 arrived in GNOME Terminal.

On 2026-12-28 the bar icon got the popup in place of its menu. From there, 20 of 20 pastes arrived in gedit and 20 of 20 in GNOME Terminal on Wayland, and 10 of 10 in gedit on X11, in the virtual machine. The layouts of `check_paste.py` passed too. Its whole run of half an hour was not repeated.

## Stage 5, the package

| What | X11 | Wayland | Proved by |
|---|---|---|---|
| Install, and set up from the icon | pass | pass | `an installation starts nothing`, `the first start sets everything up` |
| Start at a real login, copy, and bring an item back with `Super+V` | pass | pass | `both programs start at login`, `copies are saved`, `Super V brings the older one back` |
| Upgrade | pass, started from the icon | pass, started at login | `an upgrade restarts both`, `an upgrade changes nothing else` |
| Removal | pass, started at login | pass, started at login and from the icon | `a removal ends both programs`, `only the person's own shortcut stays`, `the notifications get Super V back`, `the history stays` |
| New installation after a removal | | pass | `a new installation shows the setup again`, `and finds the old history` |

The names are the checks of `tools/package/check_package.py`.

## Stage 6, releases and updates

| What | X11 | Wayland | Proved by |
|---|---|---|---|
| The source is set up once, stays off when switched off, and goes with the package | pass | same scripts | `an upgrade from a version without a source sets it up`, `a source that is switched off stays off at an upgrade`, `a removal takes the source and the key away`, `a new installation brings the source back` |
| Update with `apt upgrade` | pass | same scripts | `the app hears of it when apt has read the sources`, `apt upgrade installs 0.1.91 and starts it` |
| Update with the button | pass | pass | `the app finds the new version and its news`, `without a password nothing changes`, `the button installs`, `it keeps the history, the settings and the shortcuts` |
| A wrong signature is refused | pass | same service | `apt refuses a wrong signature`, `the app refuses it too`. The message also on Wayland: `a wrong signature is told apart` of `check_window.py` |
| All states in Settings, the dot, and one notification | pass | pass | the update checks of `check_window.py`, tests in `updates.rs` |
| Release with changelog, never twice | | | `test_changelog.py`. The workflow's build ran in a bare Ubuntu 22.04, and its other steps with a stand-in for GitHub. On GitHub itself: 0.1.3 came out on 2026-12-29 with its changelog and package |

The names are the checks of `tools/package/check_updates.py`, unless another file is named.

## Later versions

- Snippets, text transforms, multi-paste, paste queue, Ctrl+1 to 9, emoji picker, quick actions.
- Type recognition and filters, most-used sorting, app names, secret detection with auto-delete, ignore text patterns, middle-click clipboard, accent colour.
