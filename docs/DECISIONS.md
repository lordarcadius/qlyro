# Decisions

Each settled choice and the reason for it. Dates are when it was decided.

## 2026-12-29: Qlyro is open source
- **The license is GPL-3.0-or-later.** Anyone may use, change and pass on Qlyro, and a changed version that is passed on must stay free too. All libraries in it allow that. `deny.toml` checks this on each pull request that changes them.
- **The package brings the licenses of its libraries,** because most of them ask for it. `tools/release/notices.py` collects them for each package, so the list cannot get old.
- **Problems with security or conduct are reported on GitHub only,** with its private report. No email address is in the project or in the package.
- **One maintainer decides,** so there is no text about how a group decides. `CONTRIBUTING.md` says it in one line.
- **People and GitHub run the same scripts.** A pull request runs `check.yml`, and a release runs the same file first. It starts on a bare Ubuntu 22.04 with `setup.sh`, so a missing tool shows there.
- **A pull request gets no secrets and only reading rights.** Actions are pinned to a commit, because a tag can be moved.
- **`setup.sh` downloads cargo-deb as a finished program and checks its SHA-256.** Nobody has to build it first.
- **`run.sh` shows X11 only.** The installed paste helper would press its keys on the real screen from a Wayland session. The hidden checks cover Wayland.
- **0.1.4 is the first public release.** 0.1.0 to 0.1.3 were for tests. Only 0.1.3 was ever online, for a few hours. Its release, its tag and its place in the apt repository are gone, but the git history of `lordarcadius/apt` still holds its file.
- **The text of the first release is longer than its part in `CHANGELOG.md`,** because it also says what Qlyro is. It was written on GitHub after the release. Later releases take their text from `CHANGELOG.md` as before.

## 2026-12-29: A small package from a fast build
- **The release build makes most code small, and only storage and search fast.** The package went from 3.7 to 2.9 MB, a clean build takes 56 instead of 62 seconds, and a search is about as fast as before. With everything small, a search took up to 46% longer. See `BENCHMARKS.md`.
- **Reading a picture is a little slower with it.** A preview of a large picture takes 7 to 42 ms longer. That happens on a `Worker`, so nothing waits for it. The old speed needs the picture libraries and the app itself at level 3, and a package of 3.3 MB.
- **After 20 popups on X11 the app holds 64 to 66 MB instead of 60 MB.** After the start, and on Wayland, it holds the same as before. The target is 100 MB.
- **The compiler works on 16 parts of each library at once.** One part with full link-time optimization gives 0.2 MB less, but its last steps run on one core, and the build takes 40 seconds longer.
- **cargo-deb compresses the package with `xz` as it is.** A higher level did not make it smaller, and `zstd` made it larger.
- **No build uses a cache.** A clean build needs none to be fast, and a cache can hide a missing file.
- **A panic still unwinds,** so an error in one thread ends only that thread.

## 2026-12-29: Downloads come from downloads.vipuljha.com
- **`/` lists the projects, `/qlyro/` is Qlyro's page for people, and `/apt/qlyro/` holds the files for apt.** So other projects can use the addresses too. All of it stays on GitHub Pages.
- **The domain belongs to the repository `lordarcadius.github.io`,** the start page of the account. GitHub then puts the pages of each other repository in a folder of that domain, so a new project needs no DNS record.
- **The apt files are in a repository of their own, `lordarcadius/apt`,** with a folder for each project. The release pipeline pushes them there with a key that can write to that repository only, the secret `APT_KEY`. Each release adds about 3 MB to it, and GitHub advises to stay below 1 GB.
- **GitHub Pages is switched off for Qlyro's repository,** because its site would take the address `/qlyro/`.
- **An upgrade from 0.1.3 sets up the source again,** because 0.1.3 brings the address `lordarcadius.github.io/qlyro`. Nothing is there any more, so `apt update` reports an error for 0.1.3, and 0.1.4 must be installed over it by hand once.
- **Each project's page reads the releases from GitHub when it is opened.** So a new version appears by itself. A new project is one line in the list and one small file, which gives it an address and a title of its own.
- **The page keeps every version, the apt repository only the last five.** The address of the apt repository, opened in a browser, leads to Qlyro's page.
- **GitHub gives such a list 60 times an hour to one internet address.** When that is used up, the page says so and links to the releases on GitHub.
- **The pages have a look of their own, not Qlyro's,** because they are for all projects.

## 2026-12-28: Releases and updates
- **A new version in `Cargo.toml` is a release.** Each push to `main` runs the checks. If the version is not out yet, GitHub makes the tag, the release with the text from `CHANGELOG.md`, and the package. Without a text for the version it stops before that.
- **The pipeline looks at what is missing, not at what changed.** So a run that failed half-way can be started again. A version that is out is never replaced.
- **The package is built in Ubuntu 22.04,** the oldest system that Qlyro supports, because a package needs the libraries of the system that it is built on. GitHub's own 22.04 machine ends in April 2027, so it runs in a container.
- **The apt repository is on GitHub Pages.** It needs no server and no account besides GitHub. It keeps the last five versions, and is made anew from the releases each time.
- **The repository has a signing key of its own,** with the name Qlyro and no email address. The package brings the public part, and it counts for this source only. The private part is a secret of GitHub Actions, which only the signing step gets. Before anything goes online, the signature is checked with the public part.
- **The key has no end date.** Otherwise each installed Qlyro would stop to update on that day.
- **The package sets up the source at the first installation, and at an upgrade from a version before 0.1.4.** Later upgrades leave it alone, so a source that you switch off stays off. A removal takes it away.
- **The app asks PackageKit, Ubuntu's own update service, and has no code for the internet or for admin rights.** Ubuntu shows its own password dialog, and refuses a package without a valid signature. An update goes on when the app that asked for it restarts in the middle of it.
- **The app looks when the system has read its sources, which Ubuntu does once a day,** a minute after its start, and when you open Settings. Only the button "Check for updates" goes to the internet.
- **One notification for each new version,** and none while you look at Settings. After that only a dot next to Settings tells about it. An update that waits comes first in Settings, and the group is the last one otherwise.
- **After an update with the button, Qlyro says once that the new version is installed,** because its window closes on the way.
- **A broken source of another app does not count as a failure of Qlyro's update.** PackageKit reports the whole check as failed then, but names the address.
- **Known limits:**
  - 0.1.2 and older know no source, so a newer version must be installed by hand once.
  - Without PackageKit, updates come through `apt` only, and Settings says that the service does not answer.

## 2026-12-28: An item that is copied from Qlyro moves to the top
- **This goes for each copy from the popup and the main window,** also as plain text and with auto-paste. The list is called Recent, and a repeated copy in an app moves to the top too. The limits also no longer remove an item first that is in use.
- **A switch in Settings turns it off:** "Move an item to the top when I copy it". It is on by default, also for a history from before.
- **Pinned items keep their order in the popup.** In the window's list of all items they move up like the others, because that list goes by time.
- **The shortcuts for the next and the previous item never change the order.** They go through the list step by step, and would only swap the same two items if each step moved one.
- **Editing the item on the clipboard and undo do not move it either.** Only a copy that you choose does.
- **The item moves after the copy, and neither the popup nor a paste waits for it.** It takes less than 1 ms for a short text, and 0.13 s for the most text that the search covers, 256 KB. Anything copied in the meantime stays above it.
- **The window's list stays at the top when it is there.** A new first row was hidden just above the view before, also after a new copy or an undo.

## 2026-12-28: One click on the bar icon opens the popup
- **The bar icon has no menu any more.** The click should open the same popup as the shortcut, not a small menu. A second click closes the popup. A right click opens Settings, which only the menu had before.
- **The icon is an old-style tray icon,** a small X11 window that the bar takes in. GNOME answers a click on the newer kind with a menu, and tells the app only about a double click. The old kind gets each click itself, and needs no GNOME extension of ours.
- **On Wayland it goes through XWayland,** which the recorder needs anyway.
- **The icon is always light grey, like the others in Ubuntu's bar.** GNOME names a colour for such icons, but with Ubuntu's theme it is dark grey, which cannot be seen on the bar. The bar is dark in all of Ubuntu's themes, the light ones too.
- **A thin dark edge around the icon shows it on a light bar,** which a theme from elsewhere can bring. The app cannot ask for the bar's real colour, and GNOME's answer is wrong with Ubuntu's own theme. With the edge it does not have to know. On Ubuntu's bar the edge cannot be seen.
- **The bar's background shows through the icon,** also under the mouse. The private icon shows while private mode is on.
- **The icon comes back by itself.** GNOME takes the bar's icons away at each screen lock, and a bar can start after the app. The app waits for the next bar and never leaves the icon's window on the desktop.
- **It also comes back after a crash of XWayland.** GNOME starts XWayland again at once. The app tries to connect every 2 seconds until it can, and writes one line to the log for each loss.
- **The package no longer installs the three small one-colour icons.** Only the menu and the old bar icon took them from the system.
- **Look at the bar in the virtual machine too.** Hidden sessions use GNOME's own theme and not Ubuntu's, so they did not show the dark grey icon.
- **Known limit:** after a crash of XWayland, GNOME leaves an empty gap where the old icon was, and puts the new one beside it. The gap goes away at the next screen lock.

## 2026-12-28: Pasting into terminals on X11
- **The app waits 100 ms after a terminal gets the keyboard back, and then looks again.** GNOME Terminal missed 6 of 25 pastes that came right after the popup closed. With the wait, 50 of 50 arrived. If you press a key or go to another app in that time, the paste waits or goes to that app, as before.
- **It has to do with the keyboard, not with the clipboard.** With the terminal in front all the time, 25 of 25 pastes arrived right after a copy. Why GNOME Terminal misses the keys is not known.

## 2026-12-24: Stage 5, the package
- **The package starts nothing.** The first start from the icon shows the setup, which adds the shortcuts and the start at login for that person.
- **An upgrade restarts what runs, always as a service.** Opened from its icon, the app runs outside its service, so systemd alone would miss it and the old program would stay.
- **A removal takes back all that the setup changed, but not the history.** The app does that itself with `qlyro undo-setup`, which the package runs as each logged-in person. It lets the setup show again after a new installation.
- **The app remembers which keys it took from GNOME's notifications,** and gives back only those.
- **The package is tested in a virtual machine with a real Ubuntu 22.04 desktop,** with real logins on X11 and Wayland. It needs no admin rights, and nothing of it touches the PC that it runs on. Hidden sessions cannot test this, because the package's scripts need a real systemd and admin rights.
- **Known limits:**
  - A person who is logged out during a removal keeps Qlyro's shortcuts and links to its services, because their settings cannot be reached. Nothing breaks, but the shortcuts do nothing.
  - If somebody deletes the history folder by hand, the note about the taken keys goes with it. A removal then leaves the notifications on `Super+M` only.

## 2026-12-24: Auto-paste on Wayland
- **A small helper with admin rights presses the keys.** Wayland lets no app press keys in another one, and GNOME's own remote control interface is not meant for apps.
- **The helper, `qlyro-paste`, can do only this one thing.**
  - Its virtual keyboard has three keys: Ctrl, Shift and V. The kernel drops every other one.
  - It gives the admin rights up as soon as it has the keyboard, before it reads anything. Other programs cannot take the keyboard from it.
  - It knows two commands, `Ctrl+V` and `Ctrl+Shift+V`, and works only for the person who sits at the screen.
- **What this means for safety:** any program that you run can use the helper to press the paste shortcut, also in a terminal. It cannot choose another key. This is less than X11 allows to every program.
- **It runs only on Wayland and only while the setting is on.** It ends with the app. A new keyboard takes GNOME a moment to notice, so starting it for each paste would be slow.
- **It holds the keys for 150 ms.** GNOME looks at Ctrl only when it handles the `v`. Without a pause it typed a `v` in 40 of 40 tries. On a PC with twice as much work as processors it did so in 18 of 60 with 50 ms, 1 of 45 with 100 ms and 0 of 200 with 150 ms. A longer hold could catch the next letter that the person types.
- **The recorder answers "copied" only after GNOME asked for the formats of the item.** Before that, Wayland apps still get the copy before it. Without this, 4 of 270 pastes from the bar menu into GNOME Terminal were lost.
- **The popup stays until Shift, Ctrl, Alt and Super are up,** because a Wayland app sees held keys only while it has the keyboard. After a second the popup closes and the item is only copied.
- **It waits for the app behind the popup, at most 0.3 seconds.** The accessibility service or XWayland names the app. One that is not named gets `Ctrl+V` after that time.
- **Only the installed app starts it.** Its keys go to the real screen even if a test runs in a hidden session. So pasting on Wayland is tested in the virtual machine.
- **Known limits:**
  - If `v` is at another place than usual, such as on Dvorak, the item is only copied. The helper has no other letter.
  - A terminal that does not name itself gets `Ctrl+V`.
  - AltGr is not seen on Wayland. If it is held while an item is chosen, the paste can fail.

## 2026-12-24: LibreOffice's private format is not saved
- **LibreOffice adds a format with its process number to each copy.** If the clipboard has it, LibreOffice pastes its own last copy, whatever the content is. So an older copy brought back into the same LibreOffice pasted the newest one, on X11 and Wayland. Without this format it pastes the right one, with its formatting.

## 2026-12-24: Stage 4, auto-paste on X11
- **Pasting is a setting that is off at first,** like "Paste on select" in Clipboard Indicator. It counts for the popup. The Copy button of the window never pastes, because the window stays in front.
- **The app presses the keys itself, through XTEST,** which X11 allows to every program. No admin rights are needed.
- **It pastes only when a real app has the keyboard.** For a moment after the popup closes, the X server gives the keyboard to the background. Keys sent then were lost in 5 of 110 pastes. With that moment left out, 200 of 200 arrived.
- **It waits until Shift, Ctrl, Alt, AltGr and Super are up,** because a held key would make another shortcut out of ours. If that or an app takes longer than a second, the item is only copied.
- **Terminals get `Ctrl+Shift+V`,** by a list of the known ones. All others get `Ctrl+V`.
- **The key for `v` comes from the keyboard layout in use.** If that has none, such as a Russian one, the key of another layout is pressed, as apps expect.
- **Known limits:**
  - A terminal inside another app, such as the one in VS Code, gets `Ctrl+V`.
  - Of the terminals on the list, only GNOME Terminal was tested, because the others are not installed here.

## 2026-12-24: Stage 3, full app
- **Tagged items are kept like pinned ones.** They do not count for the limits, and no kind of clear removes them until the tag goes.
- **Opening the app shows the window, and the shortcut and the bar show the popup.** The desktop file starts `qlyro` without a word after it.
- **The window's list holds no object for each item.** It knows only how many rows there are, and reads the items that come into view. The window appears as fast with 100,000 items as with 6, and its first item 0.1 to 0.2 seconds later.
- **An item that loses its pin or last tag stays at its place, or goes to the top if the limits have no room there.** So a full history does not remove it at the next copy. Clipboard Indicator moves it to the top too.
- **Deleting a tag tells first how many old items no longer fit into the limits,** because they are removed with it.
- **An edited item becomes plain text.** Its formats no longer fit to the new text. It keeps its place, pin and tags. If it is on the clipboard, the new text goes there.
- **An export is a small database file with a fingerprint of its content.** Damage to the content is noticed before the import changes something. Damage in unused space of the file is not, and does no harm. It holds no settings and no removed items, and only its owner can read the file.
- **An import skips what is there already,** and adds in batches of 200 items or 16 MB, so the recorder can save copies meanwhile.
- **Undo stays possible for its 10 seconds, whatever else happens.** Another message, such as "Copied", hides it only for a moment.
- **A limit or an import never removes items without a question.** An import over the limits offers to raise them, with a quarter of room above, so that the next copy does not remove the oldest item.
- **An ignored app is known by its program, not by its window.** On X11 the owner of the clipboard names its process. On Wayland the active window counts, through the accessibility service and XWayland.
- **A copy is judged on a thread of its own.** Asking other programs can take long, and the clipboard thread never waits.
- **Without a free file watcher, the app looks for changes once a second.** All programs of a person share 128 of them, and 69 were in use on the development PC in normal work.
- **The text cursor of the window's text is never hidden.** GTK 4.6 can abort the whole app when it is hidden while it blinks.
- **On Wayland the open window appears anew when a right click on the bar icon asks for it.** GNOME raises an existing window only for a click that it knows about.
- **Known limits:**
  - On Wayland, apps that neither the accessibility service nor XWayland names cannot be ignored. Chrome and VS Code are such apps when they run as Wayland apps. On X11 every app can be ignored.
  - If the accessibility service does not answer, copies from ignored Wayland apps are saved. The settings page says so.
  - Tools such as `xclip` hand their copy to another process. On X11 the active app counts for them.
  - An ignored app that closes at once after its copy is not saved. Neither is any other app that does so within about 2 ms.
  - Keys that GNOME or another shortcut has already never reach the page for shortcuts, so they cannot be chosen there.
  - A text of more than 100,000 characters, or with a line of more than 4,000, cannot be edited in the window.

## 2026-12-24: Stage 2, bar icon and popup
- **Only the recorder puts items on the clipboard.** The app asks it over a socket. A Wayland app can write to the clipboard only while its window has the focus, and the popup closes at that moment.
- **Copying an old item leaves it at its place in the list.** Clipboard Indicator does the same by default. Replaced on 2026-12-28 by the move to the top, see above. The item on the clipboard is marked "now".
- **Pinned items do not count for the limits,** and no kind of clear removes them.
- **Removing is undoable for 10 seconds.** Removed items are hidden at once and deleted for good after that, or at the next start, so a crash never brings them back.
- **The popup closes 300 ms after it loses the focus, not at once.** On X11 any global shortcut takes the focus for as long as its keys are down.
- **A held shortcut counts once.** GNOME runs a custom shortcut again and again while its keys are held, which opened and closed the popup up to 17 times. So a second press within 0.8 seconds takes effect 0.1 seconds later. When the popup closed in another way, such as Enter or Esc, the next press acts at once.
- **The popup is laid out ahead of its first open.** Without that, the first open took about 20 ms longer on both sessions.
- **The app starts itself again with the CPU renderer.** It is set in the environment, which GTK reads before the app can change it.
- **Shortcuts are GNOME custom shortcuts.** Setup adds them next to the person's own and takes `Super V` from GNOME's notifications, which stay on `Super M`. Nothing changes before setup is finished.
- **The default keys are the ones of Clipboard Indicator,** apart from `Super V` for the popup. If that extension is on, setup says that both would react.
- **Pictures wait their turn on their own thread,** so a large one delays neither the list nor the search.
- **A text preview shows the first 100,000 characters,** and breaks lines after 4,000. Longer ones made the window wait.
- **Known limits:**
  - Words of three letters must be typed right: `txt` does not find `text`. Allowing a mistake in them would match far too much.
  - On Wayland the popup gets the keyboard about 20 ms after it appears. A key pressed before that is lost.

## 2026-12-23: Stage 1, recording and search
- **The clipboard thread never touches the disk.** Reading settings there stalled it for up to 70 ms while the disk was busy, and copies made 20 ms apart were lost. A second thread does all disk work.
- **Ask for `UTF8_STRING` before `text/plain`.** GTK 3 apps such as gedit change line endings to Windows style in `text/plain`.
- **Recognise GNOME's leftovers by content.** When an app closes, GNOME offers its text again without the password mark. Wayland gives no other sign. The recorder keeps a fingerprint of the last copy in memory. On disk it keeps only a yes or no: whether the last copy was one it must not save.
- **Compare a leftover without its line endings.** GTK 3 apps give GNOME Windows line endings, so the same text comes back different.
- **Private mode counts from the moment of the copy.** The settings keep the time of the last change, so a copy stays private even if private mode is turned off before the copy is read or saved. After a restart, a private copy or password that is still on the clipboard stays unsaved.
- **A copy that was cut short never replaces a full one.** When the same content is copied again and not read to the end, the item moves to the top and keeps its earlier formats.
- **Do not trust an answer that comes late.** When a new copy arrives before the last one was read, the answer can hold the new copy's content. If the new copy is a password, or never says what it is, the older one is dropped.
- **On X11, a copy that replaces another one is never taken for a leftover.** GNOME offers a leftover only after the clipboard became empty. The first copy after an empty clipboard is compared by content, as on Wayland.
- **Known limit on Wayland, and on X11 for the first copy after an empty clipboard:** an app that offers only plain text, or only one picture, looks the same as a leftover. GTK 3 apps, GTK 4 apps and Chrome offer more, so they are not affected. For such an app:
  - The same content again after a clear or a private copy is not saved.
  - The same text as the last formatted copy brings the formatting back.
  - The same text as an older formatted item moves that item to the top, but the item keeps its earlier formats. This is the one exception to "keeps the newest formats".
  - The first copy after a password or private copy that could not be read is not saved.
- **After a copy over the size limit, only text cut at 4 MB counts as its leftover.** Any other copy is saved as usual.
- **GNOME also cuts pictures, at 210 MB.** The default limit is lower, so this matters only if the limit is raised above that. A larger picture would then be saved a second time, cut short, when its app closes.
- **GNOME keeps only the first 4 MB of a closed app's text,** and can cut it inside a character. The recorder recognises such a text by its first 1 MB and puts the whole copy back.
- **A put-back copy stays in memory while it is on the clipboard.** A 100 MB text needs about that much until something else is copied.
- **Cleared content stays cleared when its app closes.** It is saved again only when it is copied again.
- **The same content is one item.** Copying it again moves it to the top and keeps the newest formats. Files and the same path as text are different items.
- **Keep one format of a picture.** PNG when it is offered, and otherwise the one GNOME prefers, so that a leftover is always something the recorder has read. GIF and SVG are kept too, because PNG cannot replace them.
- **A leftover has one of two pairs of names.** GNOME offers text as `text/plain;charset=utf-8` and `UTF8_STRING`, or as `text/plain` and `STRING` when the app offered only an older text format. Measured on both sessions.
- **Leave out names that are not standard types,** such as `GTK_TEXT_BUFFER_CONTENTS`. They hold data that only works inside the app that made it.
- **"Clear after restart" means a computer restart.** It compares the system's boot id, so a recorder crash never clears the history.
- **The first 256 KB of an item is searchable.** Near-word search uses the first 32 KB. The whole item is always saved.
- **Near words allow 1 mistake in 4 to 7 letters, and 2 in longer words.** They come after exact results. A word that is in the history as typed is not corrected.
- **Default limits:** 10,000 items, 2 GB in total, 200 MB for one copy. Timed clear, clear after restart, trim and private mode are off.
- **If the recorder is killed while several copies wait to be saved,** only the newest can be picked up again. Everything already saved stays intact.

## 2026-12-23: X11 and Wayland, both from one app
Every feature works on both, and X11 was built first. Tested on Ubuntu 22.04, GNOME 42.9 and GTK 4.6.9 in hidden X11 and Wayland sessions. A real Wayland login is still to do.

- **One recorder for both sessions.** It uses X11 selection events: directly on X11, through XWayland on Wayland. Both caught 50 of 50 copies made 100 ms apart and 50 of 50 made 20 ms apart.
- **Use a separate X11 property for each transfer.** After a timeout, late data from the old transfer mixed into the next one.
- **Time out a stuck transfer and move on.** GTK 4.6.9 on X11 never sends a copy larger than 16 MB. Two ordinary apps could not pass 20 MB between them either.
- **Save each text once.** X11 apps offer the same text as `UTF8_STRING`, `STRING`, `TEXT` and `COMPOUND_TEXT` as well.
- **Put copies back after the source app closes.** On both sessions GNOME keeps only plain text. With all saved formats put back, a spreadsheet kept its colours and formula after Calc was closed.
- **Find the active app through the accessibility service on Wayland.** It names GTK 4 apps, gedit, LibreOffice and Terminal. It does not name Chrome and VS Code when they run as Wayland apps, which stage 3 found. Through XWayland they are named.
- **Paste with `Ctrl+V`, or `Ctrl+Shift+V` in terminals.**
- **Send and read whole messages between the shortcut command and the popup.** A message sent in pieces crashed the test popup.

## 2026-12-23: Stage 0 results
- **Use GTK's CPU renderer (`GSK_RENDERER=cairo`) for the popup.** With the default GPU renderer, GTK sometimes never sent the picture, so the popup stayed invisible (6 of 80 opens in one run). With the CPU renderer, every open worked: 260 on Wayland in the first test, then 100 on each session with clicks and typing in another app before each open.
- **Draw the popup inside a transparent, maximised window.** A Wayland app cannot place its own window. This gives a centred popup on both sessions.
- **Skip a copy when `x-kde-passwordManagerHint` is present, whatever its value.** The mark is visible through XWayland. Its value could not be tested, because the GTK 4 test app cannot send it.
- **Show recent items in the bar menu.** One click opens it and one click copies. It uses the tray support that Ubuntu ships. Replaced on 2026-12-28 by the popup, see above.
- **Never use a format name as a file name.** LibreOffice's names are too long and contain special characters.

## 2026-12-23: Scope and approach
- V1 follows the Clipboard Indicator flow as a standalone app. See `PLAN.md`.
- All work is committed on `main`, without separate branches.

