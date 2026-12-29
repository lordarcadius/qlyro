<p align="center">
  <img src="crates/qlyro/data/share/icons/hicolor/scalable/apps/app.qlyro.svg" width="88" height="88" alt="">
</p>

<h1 align="center">Qlyro</h1>

<p align="center">A fast clipboard manager for Ubuntu 22.04, on X11 and Wayland.</p>

<p align="center">
  <a href="https://github.com/lordarcadius/qlyro/releases/latest"><img src="https://img.shields.io/github/v/release/lordarcadius/qlyro?label=release" alt="Newest release"></a>
  <a href="https://github.com/lordarcadius/qlyro/actions/workflows/release.yml"><img src="https://img.shields.io/github/actions/workflow/status/lordarcadius/qlyro/release.yml?branch=main&label=checks" alt="Checks"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue" alt="License: GPL-3.0-or-later"></a>
</p>

Qlyro keeps everything you copy and finds it again: texts, pictures, links and files, with their formatting. Press `Super+V`, type a few letters, and press Enter. It finds the item also after a typing mistake.

It is an app of its own, written in Rust with GTK 4, and not a GNOME extension. So its work never runs inside your desktop.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/popup-dark.png">
  <img src="docs/images/popup-light.png" width="640" alt="The popup of Qlyro with a search field, one pinned item and the newest copies">
</picture>

- [Features](#features)
- [Install](#install)
- [Use](#use)
- [Privacy](#privacy)
- [Compared with Clipboard Indicator](#compared-with-clipboard-indicator)
- [Known limits](#known-limits)
- [Build and develop](#build-and-develop)
- [Help and contributing](#help-and-contributing)
- [License](#license)

## Features

**Saving copies**
- Texts, formatted texts, pictures, links and files, each in its original formats.
- Quick copies too: 50 copies made 20 ms apart are all saved in the tests.
- A repeated copy moves to the top and does not appear twice.
- Limits that you choose: the number of items, the space on the disk and the size of one copy. The history can also clear by itself every hour, day or week, or after a restart.
- It keeps 10,000 items at first. The tests run with 100,000.

**Finding them**
- Search as you type, also with typing mistakes, or with exact letter case or regular expressions.
- Pins for what you need often, and tags to sort the rest.
- A preview of pictures and long texts.

**Using them**
- A popup in the middle of the screen, opened with a shortcut or from the icon in the top bar.
- Copy an item again with its formatting or as plain text.
- Paste into the app that you came from. This is off at first.
- Edit a text, undo a removal, and export or import the whole history.
- Shortcuts for the previous and the next item, for clearing the history and for private mode. You can change all of them.

**Fitting in**
- Light and dark theme, which can follow the desktop.
- Everything works with the keyboard alone.
- Updates come with `apt`, together with those of your other apps, or from a button in the settings.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/window-dark.png">
  <img src="docs/images/window-light.png" width="820" alt="The window of Qlyro with tags on the left, the items in the middle and a picture on the right">
</picture>

### Speed

Measured with 100,000 items on a Ryzen 7 5700G. [docs/BENCHMARKS.md](docs/BENCHMARKS.md) has all results.

| | X11 | Wayland |
|---|---|---|
| Open the popup | 44 to 46 ms | 33 to 35 ms |
| Memory of the app after the start | 50 MB | 34 MB |
| Memory of the app after 20 popups | 64 to 66 MB | 39 MB |
| Memory of the recorder | 4 MB | 4 MB |

A search for a word takes 0.3 to 5.2 ms, and one with a mistyped word 0.8 ms. Slower are two letters, exact letter case and regular expressions with 15 to 17 ms, and a search inside a tag with 50,000 items with 21 to 35 ms.

## Install

Qlyro is made for and tested on **Ubuntu 22.04 with its GNOME desktop, on 64-bit PCs with an Intel or AMD processor**. Other systems are not supported yet.

1. Download the newest `.deb` file from the [download page](https://downloads.vipuljha.com/qlyro/) or from the [releases](https://github.com/lordarcadius/qlyro/releases/latest).
2. Install it. If your browser saved it in `Downloads`:

   ```bash
   sudo apt install ~/Downloads/qlyro_*_amd64.deb
   ```

   `apt` can print a note that the download is performed "unsandboxed as root". It means that `apt`'s own user cannot read your home folder. The installation is complete.
3. Open **Qlyro** from your apps. A short setup asks for the shortcut and whether it starts when you log in.

**Updates:** the package adds Qlyro's signed `apt` source. New versions come with `sudo apt update && sudo apt upgrade`, or with the button under Settings, Updates.

**Remove it:**

```bash
sudo apt remove qlyro
```

This takes back the shortcuts and the start at login. Your history stays in `~/.local/share/qlyro`. Delete that folder if you do not want to keep it.

## Use

| Shortcut | What it does |
|---|---|
| `Super+V` | Open the popup |
| `Ctrl+F11` and `Ctrl+F12` | Put the previous or the next item on the clipboard |
| `Ctrl+F10` | Clear the history. Pinned and tagged items stay. |
| `Ctrl+F8` | Private mode: new copies are not saved while it is on |

GNOME uses `Super+V` for its notifications. They stay on `Super+M`.

| In the popup | What it does |
|---|---|
| Type | Search |
| `Enter` | Copy the item |
| `Shift+Enter` | Copy it as plain text |
| `Space` | Preview, while the search is empty |
| `Ctrl+P` | Pin or unpin |
| `Delete` | Remove |
| `Ctrl+Z` | Undo |

A click on the icon in the top bar opens the popup too, and a right click opens the settings. In the window, `Ctrl+F` goes to the search, `Ctrl+E` edits a text and `Ctrl+T` sets the tags.

## Privacy

- **Everything stays on your PC.** Qlyro has no account and sends no data about you. Only checks for updates go to the internet.
- **Passwords from password managers are skipped,** if the password manager marks them as private.
- **You can leave out apps** under Settings, Privacy, and switch on private mode for a while.
- **The history is not encrypted.** Its folder can only be read by your own account, and by administrators.

## Compared with Clipboard Indicator

Qlyro follows the flow of [Clipboard Indicator](https://github.com/Tudmotu/gnome-shell-extension-clipboard-indicator), a GNOME extension that many people use. Ubuntu 22.04 gets version 47 of it. Newer versions need a newer GNOME. This table comes from the code of both, read in December 2026.

| | Qlyro | Version 47, for GNOME 42 to 44 | Newest version, for GNOME 47 to 51 |
|---|---|---|---|
| Runs | in programs of its own | inside GNOME Shell | inside GNOME Shell |
| Saves | texts, pictures and files, in all their formats | plain text | text, HTML or a picture, in one format |
| Items at first | 10,000 | 15 | 15 |
| Most items | your choice | 200 | 10,000 |
| Search | after typing mistakes, letter case, regular expressions | plain | letter case, regular expressions |
| Skips passwords that a password manager marks | yes | no | no |
| Leaves out apps | yes | no | yes |
| Pins | yes | yes | yes |
| Tags, editing, export and import | yes | no | yes |
| Pastes the chosen item | yes | no | yes |
| Private mode | yes | yes | yes |
| Shows the copied text in the top bar | no, only an icon | yes | yes |
| Opens at the mouse pointer | no | no | yes |
| Languages | English | 22 | 26 |
| Needs a background program | yes | no | no |

**Choose the extension** if you have a newer GNOME, want its menu in your language, or want no other program running.

**Choose Qlyro** on Ubuntu 22.04 if you copy files and pictures, want a long history, or want its work kept out of your desktop. The newest extension also skips a copy that is made while it still reads the previous one, and its own README warns of a short freeze with large pictures.

## Known limits

- On Wayland, leaving out an app needs GNOME's accessibility service. Some apps, such as Chrome and VS Code, do not report to it, so they cannot be left out there.
- On X11, an app made with GTK 4 cannot pass on a copy larger than 16 MB on Ubuntu 22.04. A normal paste fails too, with or without Qlyro.
- If an app closes before it hands over what you copied, there is nothing to save.
- On Wayland, pasting works through a small helper with admin rights. [SECURITY.md](SECURITY.md#the-paste-helper) says what it can do.

## Build and develop

You need Ubuntu 22.04. The scripts do the rest:

```bash
git clone https://github.com/lordarcadius/qlyro.git
cd qlyro
./scripts/setup.sh     # lists what is missing, asks once, and installs it
./scripts/build.sh     # builds the programs into target/debug
./scripts/run.sh       # opens them on a desktop of their own, in a window
./scripts/check.sh     # format, lint and tests, as on GitHub
```

| Command | What it does |
|---|---|
| `./scripts/setup.sh --check` | Lists the tools with their versions, and changes nothing |
| `./scripts/build.sh release` | Builds the fast programs into `target/release` |
| `./scripts/build.sh package` | Makes the `.deb` in `target/debian` |
| `./scripts/build.sh package --install` | Also installs it on your PC |
| `./scripts/check.sh popup` | Uses the popup with real keys, on a hidden X11 and Wayland desktop |

`run.sh` has its own clipboard and history, so the Qlyro that you use every day notices nothing.

| Folder | What is in it |
|---|---|
| `crates/qlyro-core` | Storage, search, limits and settings |
| `crates/qlyro-recorder` | The background program that saves copies |
| `crates/qlyro-windows` | Finds open apps, and pastes on X11 |
| `crates/qlyro-paste` | The paste helper for Wayland |
| `crates/qlyro` | The app: icon, popup, window and settings |
| `scripts` | Setup, build, run and check |
| `tools` | Checks with real apps, and the release tools |
| `docs` | The [plan](docs/PLAN.md), each [decision](docs/DECISIONS.md) with its reason, the [status](docs/TRACKER.md) and the [speed](docs/BENCHMARKS.md) |

[CONTRIBUTING.md](CONTRIBUTING.md) explains all checks, the rules for the code and how a release is made.

## Help and contributing

- **A question or an idea to talk about:** [Discussions](https://github.com/lordarcadius/qlyro/discussions)
- **A bug or a wish:** [open an issue](https://github.com/lordarcadius/qlyro/issues/new/choose)
- **A security problem:** [report it privately](https://github.com/lordarcadius/qlyro/security/advisories/new), as [SECURITY.md](SECURITY.md) describes
- **Code, tests or texts:** read [CONTRIBUTING.md](CONTRIBUTING.md) first. Everyone follows the [code of conduct](CODE_OF_CONDUCT.md).

[CHANGELOG.md](CHANGELOG.md) lists what is new in each version.

## License

Copyright (C) 2026 Vipul Jha

Qlyro is free software under the [GNU General Public License](LICENSE), version 3 or any later version. It comes without any warranty. The package also contains the licenses of the libraries that it is built with, in `/usr/share/doc/qlyro/THIRD_PARTY_NOTICES`.
