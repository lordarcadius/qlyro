# Security

A clipboard history can hold private things, so reports about security are very welcome.

## Report a problem

**Please do not open a public issue.** Use the [private report on GitHub](https://github.com/lordarcadius/qlyro/security/advisories/new). Only you and the maintainer can read it.

Say what a person or a program can do with the problem, how to repeat it, and which version of Qlyro you use. Never attach your own clipboard history.

One person maintains Qlyro, so an answer can take some days. When a fix is out, the report is published with your name, if you agree.

## Supported versions

Only the [newest version](https://github.com/lordarcadius/qlyro/releases/latest) gets fixes.

## What to look at

### The paste helper

`/usr/libexec/qlyro-paste` is the only part with admin rights (setuid root). It is needed on Wayland, where no app may press keys in another one.

- It makes a virtual keyboard that has only Ctrl, Shift and V, and gives the admin rights up before it reads anything.
- It knows two commands, `Ctrl+V` and `Ctrl+Shift+V`, and obeys only the person who sits at the screen.
- **What this means:** any program that you run can use it to press the paste shortcut, also in a terminal. It cannot press other keys. On X11, every program can press every key without it.

### The history

- It is in `~/.local/share/qlyro`, which only your own account and administrators can read. It is not encrypted.
- Copies that a password manager marks as private are never written to the disk or to a log. The same goes for ignored apps and private mode.
- The app talks to the recorder through the socket `recorder.sock` in the same folder.

### Files from others

- Everything that another app puts on the clipboard, such as pictures, HTML and lists of files.
- A history that somebody imports from a file.

### Updates

- Updates come from an `apt` source that is signed with the key in the package, and `apt` refuses other signatures. The fingerprint is `124E D692 0A72 7851 5A38  66D9 79B6 CE1E 4678 08C8`.

A program that already runs as your own account can read your clipboard and your files with or without Qlyro. That is not a problem in Qlyro.
