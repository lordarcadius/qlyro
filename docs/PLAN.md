# Qlyro V1 plan

**Goal:** the Clipboard Indicator flow you like, as a fast standalone Wayland app for Ubuntu 22.04 (GNOME 42), with a modern UI and no extension.
**Approach:** we carry over its features and flow, not its code. Its UI code only runs inside GNOME Shell, so everything is written new in Rust.
**Project folder:** `/home/vipul/Projects/Personal/qlyro`. The Clipboard Indicator and Ortu code is only read, never changed.

## V1 features

**Recording**
- 1 Text, rich text, images and files, kept in their original formats.
- 2 Every copy saved, including fast ones made back to back.
- 3 Duplicates move to the top. 4 Limits by count and size, plus auto-clear on a timer or at restart.
- 5 Skip passwords marked by password managers. 6 Private mode. 7 Ignore chosen apps. 8 Option to trim spaces.

**Search**
- 9 Instant search that also finds near words when you mistype. 10 Case-sensitive and regex options.

**Bar icon and popup**
- 11 One click on the bar icon shows recent items. Click one to copy it.
- 12 Centred popup with search. 13 Shortcuts for open, next, previous, clear and private mode.
- 14 Pin. 15 Delete and clear, with confirm and undo. 16 Image and text preview. 17 Copy as plain text.
- 18 Full keyboard control. 19 Light and dark themes. 20 Optional notifications. 21 First-run setup and start at login.

**Full app**
- 22 Complete history. 23 Tags, which also work as folders: filter by tag. 24 Edit text. 25 Export and import. 26 All settings.

**Paste**
- 27 Auto-paste into the last app, with the right shortcut in terminals. Needs your approval of the paste helper.

## Later versions (nothing is dropped)
- Snippets, text transforms, multi-paste, paste queue, Ctrl+1 to 9, emoji picker, quick actions.
- Type recognition and filters, most-used sorting, app names, secret detection with auto-delete, ignore text patterns, middle-click clipboard, accent colour.

## What changes from Clipboard Indicator
- **Freezes:** it runs inside GNOME Shell, so its slow work stops the whole desktop. In its code, a preview of one 10 MB text took about 0.4 s on your PC. Qlyro is a separate process, and heavy work never runs in its window.
- **Lost copies:** it ignores a copy made while the previous one is being saved. Qlyro queues it.
- **Saving:** it rewrites the whole history on every copy. Qlyro writes only the new item.
- **Bar text:** V1 shows an icon only, not the copied text in the bar.
- **Settings:** the many show or hide switches for single buttons are not carried over, to keep it simple.

## Tech stack
- **Language and UI:** Rust with GTK4 (`gtk4-rs`), native Wayland, own styling.
- **Recording:** `x11rb` through XWayland, event-driven, no polling. This is the only X11 part.
- **Storage and search:** SQLite (`rusqlite`, bundled) with its FTS5 index, plus our own typo matching.
- **Others:** `image` for thumbnails, `ksni` for the bar icon, `evdev` in the paste helper, `cargo-deb` for the `.deb`.
- **Shortcuts and login start:** GNOME custom shortcuts and a systemd user service.

## Structure
- `qlyro-core`: storage, search, limits and privacy rules. No UI code, so it is easy to test.
- `qlyro-recorder`: background service that saves copies and puts items back on the clipboard. Restarts after a crash.
- `qlyro`: popup, full window, settings and bar icon.
- `qlyro-paste`: sends only the paste shortcut. Built last, if approved.

## Stages
0. **Proof (passed in the hidden session on 2026-12-23, see `DECISIONS.md`).** Throwaway scripts in a hidden GNOME session, cut off from your real clipboard. If a check fails, I stop and show you.
   - Text, HTML, images, files and a 100 MB text are captured, including copies 100 ms apart. Password marks are visible.
   - The popup opens centred from a real GNOME shortcut and takes typing at once.
   - Clicking an item in the bar menu copies it, and it pastes into a Wayland app.
1. **Recording and search:** features 1 to 6 and 8 to 10. Done when nothing is lost or damaged if the recorder is killed mid-save.
2. **Bar icon and popup:** features 11 to 21. You approve the design before I build it.
3. **Full app:** features 7 and 22 to 26. Done when an exported history imports back exactly.
4. **Auto-paste:** feature 27. Done when it works in a text editor, terminal, browser, VS Code and LibreOffice.
5. **Release:** `.deb`, tests for install, upgrade and removal, then daily use on your PC.

**Targets with 100,000 items:** popup in 50 ms, exact search in 16 ms, typo matches in 50 ms, near-zero idle CPU, under 100 MB idle memory, no freeze on a 100 MB copy.

## Tracking
- `docs/TRACKER.md`: all 27 features with stage, status and the test that proves each one. Later features are listed below them.
- `docs/DECISIONS.md`: each choice and why. `docs/BENCHMARKS.md`: speed and memory after each stage.
- Stages 1 to 5 are each one Kronos work item: plan, checklist from the tracker, tests, review, report. You get a short summary after each.
- Tracking stays in this project, not in your company's Jira. I create the git repository after stage 0 and commit only when you ask.

## What I need from you
- After the hidden test: save your work, log in with the Wayland option, then resume this conversation. Logging out ends this session.
- Before stage 2: install `libgtk-4-dev` and approve the design.
- Before stage 4: decide on the admin-level paste helper. Without it, Qlyro copies and you press Ctrl+V.

## Known limits
- Ignoring apps will miss some apps on Wayland, because GNOME does not tell normal apps which one is active.
- If an app closes before handing over its data, there is nothing to save.
- Kronos checks take a few minutes each and spend Claude usage.
