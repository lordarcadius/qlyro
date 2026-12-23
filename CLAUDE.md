# Qlyro

A clipboard manager for Ubuntu 22.04 (GNOME 42), on X11 and Wayland, written in Rust. It is a standalone app with no GNOME extension. Read `docs/PLAN.md` for scope and stages, and `docs/DECISIONS.md` for choices already made and why.

## Structure
- `crates/qlyro-core`: storage, search, limits and settings. No UI and no clipboard code.
- `crates/qlyro-recorder`: background program that records copies and puts them back. `recorder.rs` talks to the clipboard, `history.rs` decides what happens to a copy, `saver.rs` runs those decisions and all disk work on a second thread.
- `tools/session`: runs the recorder with real apps in hidden GNOME sessions.

## Commands
- Test: `cargo test` (needs `Xvfb`)
- Lint: `cargo clippy --all-targets -- -D warnings`
- Format: `cargo fmt --check`
- Speed with 100,000 items, about a minute: `cargo bench -p qlyro-core --bench history`
- Real apps on both sessions, about a minute: `cargo build && python3 tools/session/check_recorder.py`. Add `x11` or `wayland` to run one.

## Rules
- Every feature must work on X11 and Wayland. Test both.
- The recorder's clipboard thread never reads or writes the disk. A stall of 20 ms can lose a copy.
- A password or private copy is never written to disk or to a log, not even as a fingerprint.
- Write to the database only inside immediate transactions, which `Store` sets up. Others fail when two programs write at once.
- Never use a clipboard format's name as a file name.
- Never run test programs against the real desktop. Use `Xvfb` or `tools/session`.
- Record speed results in `docs/BENCHMARKS.md`, choices in `docs/DECISIONS.md` and feature status in `docs/TRACKER.md`.
- Code comments: only for reasons the code cannot show, one line each, and never about its history.
