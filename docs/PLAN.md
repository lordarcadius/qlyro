# Qlyro V1 plan

**Goal:** the Clipboard Indicator flow you like, as a fast standalone app for Ubuntu 22.04 (GNOME 42), with a modern UI and no extension.
**Sessions:** X11 and Wayland, from one app and one history. X11 comes first because you use it daily. A feature is done only when it passes on both.
**Approach:** we carry over its features and flow, not its code. Its UI code only runs inside GNOME Shell, so everything is written new in Rust.
**Project folder:** `/home/vipul/Projects/Personal/qlyro`. The Clipboard Indicator and Ortu code is only read, never changed.

## V1 features

**Recording**
- 1 Text, rich text, images and files, kept in their original formats.
- 2 Every copy saved, including fast ones made back to back.
- 3 Duplicates move to the top, and so does an item that you copy from Qlyro. You can turn the second off. 4 Limits by count and size, plus auto-clear on a timer or at restart.
- 5 Skip passwords marked by password managers. 6 Private mode. 7 Ignore chosen apps. 8 Option to trim spaces.

**Search**
- 9 Instant search that also finds near words when you mistype. 10 Case-sensitive and regex options.

**Bar icon and popup**
- 11 One click on the bar icon opens the popup. A right click opens Settings.
- 12 Centred popup with search. 13 Shortcuts for open, next, previous, clear and private mode.
- 14 Pin. 15 Delete and clear, with confirm and undo. 16 Image and text preview. 17 Copy as plain text.
- 18 Full keyboard control. 19 Light and dark themes. 20 Optional notifications. 21 First-run setup and start at login.

**Full app**
- 22 Complete history. 23 Tags, which also work as folders: filter by tag. 24 Edit text. 25 Export and import. 26 All settings.

**Paste**
- 27 Auto-paste into the last app, including in terminals. On X11 it needs no special permission. On Wayland it uses the paste helper, which you approved on 2026-12-24.

## Later versions (nothing is dropped)
- Snippets, text transforms, multi-paste, paste queue, Ctrl+1 to 9, emoji picker, quick actions.
- Type recognition and filters, most-used sorting, app names, secret detection with auto-delete, ignore text patterns, middle-click clipboard, accent colour.

## What changes from Clipboard Indicator
- **Freezes:** it runs inside GNOME Shell, so its slow work stops the whole desktop. In its code, a preview of one 10 MB text took about 0.4 s on your PC. Qlyro is a separate process, and heavy work never runs in its window.
- **Lost copies:** it ignores a copy made while the previous one is being saved. Qlyro queues it.
- **Saving:** it rewrites the whole history on every copy. Qlyro writes only the new item.
- **Bar text:** V1 shows an icon only, not the copied text in the bar.
- **Settings:** the many show or hide switches for single buttons are not carried over, to keep it simple.

## X11 and Wayland
- **Same code on both:** recording, putting copies back, storage, search, bar icon, shortcuts and the popup.
- **Different code in only three places:** giving the popup keyboard focus, finding which app a copy came from, and pasting.
- **Switching:** choose either session at login. Qlyro starts in both and shows the same history.

## Tech stack
- **Language and UI:** Rust with GTK4 (`gtk4-rs`), which runs natively on X11 and Wayland, with own styling.
- **Recording and bar icon:** `x11rb`, event-driven, no polling. It connects directly on X11 and through XWayland on Wayland.
- **Storage and search:** SQLite (`rusqlite`, bundled) with its FTS5 index, plus our own typo matching.
- **Others:** `image` for thumbnails, XTEST for pasting on X11, `evdev` in the Wayland paste helper, `cargo-deb` for the `.deb`.
- **Shortcuts and login start:** GNOME custom shortcuts and a systemd user service.

## Structure
- `qlyro-core`: storage, search, limits and privacy rules. No UI code, so it is easy to test.
- `qlyro-recorder`: background service that saves copies and puts items back on the clipboard. Restarts after a crash.
- `qlyro`: popup, full window, settings and bar icon.
- `qlyro-paste`: presses only the paste shortcut, for Wayland only.

## Stages
0. **Proof: passed on X11 and Wayland on 2026-12-23,** see `DECISIONS.md`. It ran throwaway scripts in hidden sessions, cut off from your real desktop and clipboard.
   - All formats, copies 20 ms apart, 100 MB text and a spreadsheet after Calc closes all work.
   - The popup opens from a real shortcut, takes typing, and gives focus back when it closes.
   - Pasting works in Terminal, gedit and Chrome, and the active app can be found on Wayland too.
1. **Recording and search:** features 1 to 6 and 8 to 10. Done when nothing is lost or damaged if the recorder is killed mid-save, on both sessions.
2. **Bar icon and popup:** features 11 to 21. You approve the design before I build it.
3. **Full app:** features 7 and 22 to 26. Done when an exported history imports back exactly.
4. **Auto-paste:** feature 27. Done when it works in a text editor, terminal, browser, VS Code and LibreOffice. X11 first, then Wayland with the helper.
5. **Release:** `.deb`, tests for install, upgrade and removal, one check in a real Wayland login, then daily use on your PC.
6. **Updates:** GitHub releases each new version by itself, with its changelog. A signed apt repository brings it to `apt upgrade` and to a button in Settings. Done when a machine updates from the real repository both ways.

**Targets with 100,000 items:** popup in 50 ms, exact search in 16 ms, typo matches in 50 ms, near-zero idle CPU, under 100 MB idle memory, no freeze on a 100 MB copy.

## Tracking
- `docs/TRACKER.md`: all 27 features with stage, a separate X11 and Wayland result, and the test that proves each one. Later features are listed below them.
- `docs/DECISIONS.md`: each choice and why. `docs/BENCHMARKS.md`: speed and memory after each stage.
- Stages 1 to 5 are each one Kronos work item: plan, checklist from the tracker, tests, review, report. You get a short summary after each.
- Tracking stays in this project, not in your company's Jira. I commit each finished piece of work on `main`. I push only when you ask.

## What I need from you
- Now: nothing. You can stay in your X11 session.
- Before stage 2: install `libgtk-4-dev` and approve the design.
- Before stage 4: decide on the admin-level paste helper for Wayland. Done: you approved it on 2026-12-24. X11 does not need it.
- Before release: one login with the Wayland option for the real check. Logging out ends the session, so save your work first.

## Known limits
- Ignoring apps on Wayland relies on GNOME's accessibility service. An app that does not report to it cannot be ignored.
- On X11, a GTK4 app on Ubuntu 22.04 cannot pass on a copy larger than 16 MB. This is a GTK4 bug: a normal paste fails too, with or without Qlyro.
- If an app closes before handing over its data, there is nothing to save.
- Kronos checks take a few minutes each and spend Claude usage.
