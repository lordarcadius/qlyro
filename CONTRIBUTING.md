# Contributing to Qlyro

Thank you for your help. Bug reports, tests on other PCs, better texts and code are all welcome.

Everyone here follows the [code of conduct](CODE_OF_CONDUCT.md). Report a security problem [privately](SECURITY.md), not in an issue.

## Before you start

- **A bug:** [open an issue](https://github.com/lordarcadius/qlyro/issues/new/choose) with the steps that show it.
- **A new feature:** open an issue first and wait for an answer, so that no work is wasted. [docs/PLAN.md](docs/PLAN.md) says what Qlyro is meant to do, and what is planned for later.
- **A small fix:** send the pull request right away.

Qlyro has one maintainer, [@lordarcadius](https://github.com/lordarcadius), who decides what goes in and makes the releases. The reasons are written down in [docs/DECISIONS.md](docs/DECISIONS.md). If you think that one of them is wrong, open an issue and say why.

## Set up

You need Ubuntu 22.04 on an Intel or AMD PC.

```bash
git clone https://github.com/lordarcadius/qlyro.git
cd qlyro
./scripts/setup.sh
```

It lists what is missing, asks once, and installs only that. `./scripts/setup.sh --check` only lists. The version of Rust comes from `rust-toolchain.toml`.

## Build and run

| Command | What you get |
|---|---|
| `./scripts/build.sh` | The programs in `target/debug`, quick to build |
| `./scripts/build.sh release` | The fast programs in `target/release` |
| `./scripts/build.sh package` | The `.deb` in `target/debian`. With `--install`, it is also installed on your PC. |
| `./scripts/build.sh all` | All three |
| `./scripts/run.sh` | The debug build on an X11 desktop of its own, in a window |

`run.sh` keeps its own clipboard, history and settings, and deletes them at the end. Press `Ctrl+Shift` to send all keys to its window, such as `Super+V`, and again to get them back. It shows only X11. For Wayland, use the checks below.

> [!WARNING]
> Never start `qlyro-paste` by hand. Its keys go to your real screen, also from a hidden desktop.

## Check

```bash
./scripts/check.sh
```

This runs the format, the lint and all tests, and takes a few minutes the first time. GitHub runs the same on each pull request.

Some changes need more. These checks use real apps, keys and mouse on a hidden desktop, so your own screen, clipboard and history stay as they are:

| You changed | Run | Time |
|---|---|---|
| The recorder | `./scripts/check.sh recorder` | 2 minutes |
| The popup or the bar icon | `./scripts/check.sh popup` | 2 minutes |
| The window or the settings | `./scripts/check.sh window` | 4 minutes |
| Pasting | `./scripts/check.sh paste` | 2 minutes |
| The start at login | `./scripts/check.sh login` | 1 minute |
| The package | `./scripts/check.sh package` | 5 minutes |
| Updates | `./scripts/check.sh updates` | 7 minutes |
| Pasting on Wayland | `./scripts/check.sh package-paste` | 30 minutes |

- Add `x11` or `wayland` to the first four to run only one of them.
- The last three run in a virtual machine. Their first run takes about ten minutes more and needs 9 GB in `target/vm`.
- `setup.sh` lists the apps and tools that they need.
- Speed with 100,000 items: `cargo bench -p qlyro-core --bench history`. Write the results in [docs/BENCHMARKS.md](docs/BENCHMARKS.md).
- The pictures in the README: `python3 tools/session/screenshots.py`, after `./scripts/build.sh`.

If you cannot run one of them, say so in the pull request. It is run for you before the merge.

## Rules for the code

- Every feature works on X11 and on Wayland. Test both.
- The app's main thread never reads the history or decodes a picture. A `Worker` does.
- The recorder's clipboard thread never reads or writes the disk. A stall of 20 ms can lose a copy.
- A password or a private copy never goes to the disk or to a log, not even as a fingerprint.
- `qlyro-paste` runs with admin rights for a moment, so it stays as small as it is.
- Choose the simplest solution, and add a library only if there is no good way without it.
- A comment only gives a reason that the code cannot show. One line is enough.
- Texts in the app are short and in plain English.
- A choice with a reason goes into [docs/DECISIONS.md](docs/DECISIONS.md), and the status of a feature into [docs/TRACKER.md](docs/TRACKER.md).

[AGENTS.md](AGENTS.md) has the same rules for coding agents. You are responsible for what an agent writes for you.

## Pull requests

1. Fork the repository, and make a branch from `main`.
2. Keep to one change, with a test that fails without it.
3. Write commit messages like the ones in the history: one short line that says what changes, such as `Keep the row in view after a copy`.
4. Fill in the form of the pull request. Say what you tested and what you did not.

By sending a change you agree that it is released under the project's license, [GPL-3.0-or-later](LICENSE). You keep your copyright. There is no other agreement to sign.

## How a release is made

Only the maintainer does this.

1. Change the version in `Cargo.toml`, and run `./scripts/build.sh` to update `Cargo.lock`.
2. Add a part for the version to `CHANGELOG.md`, with one short line for each change. The app shows these lines to people before they update.
3. Push `main`. GitHub checks and builds it, publishes the release, and puts it into the signed `apt` source.

A version that is out already is never published again.
