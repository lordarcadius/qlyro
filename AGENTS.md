# Qlyro

A clipboard manager for Ubuntu 22.04 (GNOME 42), on X11 and Wayland, written in Rust. It is a standalone app with no GNOME extension. Read `docs/PLAN.md` for scope and stages, and `docs/DECISIONS.md` for choices already made and why.

## Structure
- `crates/qlyro-core`: storage, search, limits and settings. No UI and no clipboard code.
- `crates/qlyro-recorder`: background program that records copies and puts them back. `recorder.rs` talks to the clipboard, `history.rs` decides what happens to a copy, `saver.rs` runs those decisions and all disk work on a second thread.
- `crates/qlyro-windows`: finds the program behind a copy and the open apps, on X11 and Wayland, and pastes into an app on X11.
- `crates/qlyro-paste`: presses the paste shortcut on Wayland, and nothing else. The package installs it with admin rights, which it gives up at once. Keep it this small.
- `crates/qlyro`: the app with the bar icon, popup, main window, notifications and setup (GTK 4). `app.rs` connects the parts. All database and picture work runs on the threads of `worker.rs`. `data/share` holds the files that the package installs.
- `crates/qlyro/data/package`: what the package does for each logged-in person at an install, upgrade and removal.
- `scripts`: setup, build, run and check, for people and for GitHub. The versions of Rust and cargo-deb are only in `rust-toolchain.toml` and `setup.sh`.
- `tools/session`: runs both programs in hidden GNOME sessions, with real apps, keys and mouse.
- `tools/package`: tests the package in a virtual machine with a real Ubuntu desktop.
- `tools/release`: takes a release's text from `CHANGELOG.md`, and makes the signed apt repository. `notices.py` lists the licenses of the libraries for the package. `.github/workflows/release.yml` runs them after `check.yml`, and pushes the apt repository to `lordarcadius/apt`. The download page is in `lordarcadius/lordarcadius.github.io`.

## Commands
`setup.sh`, `build.sh` and `check.sh` print their use when they get a word that they do not know.
- Set up a PC: `./scripts/setup.sh`. With `--check` it only lists what is missing.
- Build: `./scripts/build.sh debug`, `release` or `package`. The `.deb` is in `target/debian`. Installing it needs `package --install`.
- Try the app on a desktop of its own, in a window: `./scripts/run.sh`
- Checks of a pull request (format, lint, tests, scripts): `./scripts/check.sh`
- Real apps on both sessions, about two minutes: `./scripts/check.sh recorder`. Add `x11` or `wayland` to run one, also for `popup` and `window`.
- App on both sessions, about two minutes: `./scripts/check.sh popup`. The path of a large history, made with `cargo bench -p qlyro-core --bench history -- /path/100k.db`, times the popup with it instead (needs `./scripts/build.sh release`).
- Main window on both sessions, about four minutes: `./scripts/check.sh window`. `app_check.py` holds what it shares with the popup check, and `controls.py` reads the window through the accessibility service.
- Pasting into real apps, about two minutes: `./scripts/check.sh paste`. It needs gedit, GNOME Terminal, Chrome, VS Code and LibreOffice.
- Start at login and restart after a crash: `./scripts/check.sh login`
- Install, upgrade and removal in a virtual machine, about five minutes: `./scripts/check.sh package`. The first run takes about ten minutes more and 9 GB in `target/vm`.
- Updates with `apt` and with the app's button, in the virtual machine, about seven minutes: `./scripts/check.sh updates`
- Pasting on Wayland, in the virtual machine, about half an hour: `./scripts/check.sh package-paste`. The first run adds Chrome, VS Code and LibreOffice to a second disk.
- Speed with 100,000 items, about a minute: `cargo bench -p qlyro-core --bench history`
- Pictures of the README: `python3 tools/session/screenshots.py`, after `./scripts/build.sh`
- Release: change the version in `Cargo.toml`, run `./scripts/build.sh` for `Cargo.lock`, add a part for it to `CHANGELOG.md`, and push `main`. GitHub does the rest.

## Rules
- Every feature must work on X11 and Wayland. Test both.
- The app's main thread never reads the history or decodes a picture. Use a `Worker`.
- The recorder's clipboard thread never reads or writes the disk. A stall of 20 ms can lose a copy.
- A password or private copy is never written to disk or to a log, not even as a fingerprint.
- Write to the database only inside immediate transactions, which `Store` sets up. Others fail when two programs write at once.
- Never use a clipboard format's name as a file name.
- The private signing key is only in the secret `SIGNING_KEY` of GitHub Actions and in the person's backup. Never write it to the repository or a log.
- Never run `qlyro-paste` on this PC. Its keys go to the real screen, also from a hidden session.
- Never run test programs against the real desktop. Use `Xvfb`, `tools/session` or `tools/package`.
- Record speed results in `docs/BENCHMARKS.md`, choices in `docs/DECISIONS.md` and feature status in `docs/TRACKER.md`.
- Code comments: only for reasons the code cannot show, one line each, and never about its history.
- Commit messages: one short line that says what changes, like the ones in the history. `CONTRIBUTING.md` has the rest about pull requests.
