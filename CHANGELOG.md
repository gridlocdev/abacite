# Changelog

## Unreleased

### Improvements

- **A much smaller desktop app that uses less memory.** The Mac app is about 5 MB instead of 258 MB and takes less than half the memory, because it uses the system's web view instead of bringing its own browser. Your sessions, settings and window position carry over. On a Mac it needs macOS 15.4 or later.
- **Sessions go to iCloud Drive by default on a Mac.** On first start the desktop app offers **Use iCloud Drive/Abacite**, a folder at the top of iCloud Drive, when iCloud Drive is on. Windows, Linux and a Mac without iCloud Drive still offer Documents/Abacite. Export Session… starts in the same place. A folder you already chose stays as it is.
- **⌘↩ runs a window's main button.** In any window, **⌘↩** (Ctrl+Enter on Windows and Linux) does what its main button does, such as **Done** in Settings, **Rename**, **Restore** or **Allow**, wherever the focus is.

### Bugs fixed

- **Safari: keypad keys and memory keys go where the cursor is.** A click on a key could put its text at the wrong place in the line.
- **Safari and Firefox: undo keeps the keyboard in the session list.** Undoing a deleted line could leave the keyboard nowhere.
- **Safari: a window opened right after the app starts keeps the keyboard.**

## 1.1.0

Abacite 1.1.0 lets Firefox and Safari open a session folder.

### What's new

- **Open a session folder in Firefox and Safari.** **Open Session Folder…** now works in browsers without Chrome's folder access. The folder opens read-only: you can read its sessions, keep calculating and export a session with **Export Session…**. New lines stay in the tab and aren't saved to the folder, and the browser asks before you close a tab that has some. You pick the folder again on each visit. To save to a folder on disk, use Chrome, Edge or the desktop app.
- **The command menu says why a command is off.** A disabled command in **⌘K** shows the reason under its name. In a read-only folder, that covers **New Session**, **Rename Session…**, **Delete Session** and **Open Trash…**.

## 1.0.0

The first release of Abacite, a calculator that gets decimals right. You type the whole calculation, see the result as you type, and every calculation stays in a session you can come back to. It runs on macOS, Windows and Linux, in the browser and on the command line.

### What's new

- **Exact decimals.** `0.1 + 0.2` is `0.3`. Every calculation is done in decimal to 34 significant digits, with no floating-point noise, and functions like `sqrt`, `ln` and `sin` are checked against reference values.
- **Type the whole calculation.** The display shows the result as you type, closes any parentheses still open, and says what's wrong with a line that can't be worked out, with the place underlined. A line that starts with an operator continues from `ans`, and `name = expression` keeps a value for later lines.
- **Basic and Scientific keypads.** **⌘1** and **⌘2** switch between them. Scientific adds powers, roots, logarithms, trigonometry in degrees or radians, factorials, π, e, a random number, **2nd** for the inverses, and the memory keys **mc**, **m+**, **m−** and **mr**. Every key types into the same line as the keyboard.
- **A session you keep.** Every calculation goes in the session. **↑** brings a line back, a click inserts its result, and right-click copies or deletes it. **Clear Session** and every other change to it can be undone.
- **Sessions are plain text files.** Each session is a `.txt` file in a folder you choose, Documents/Abacite by default, named for when you started it and saved as you go. Rename, export and delete them, with a trash to bring deleted ones back. If another app changes the file while you work, Abacite asks which version to keep, and unsaved work is restored after a crash.
- **Unit conversion.** `5 km to mi`, `100 F to C` or `1 GiB -> MB`, with exact factors for length, mass, volume, temperature, time, area, speed and data.
- **Classic entry.** **⌘E** makes the keypad work like a pocket calculator, if you prefer pressing keys one result at a time.
- **Every command from the keyboard.** **⌘K** runs any command by name, and **⌘/** lists every shortcut.
- **A Mac-like window.** On macOS the window has no title bar and a translucent background. The panel button in the status bar shows or hides the session, and the window grows and shrinks to fit it.
- **Light and dark.** Follows the system, or pick one in **Settings** (**⌘,**).
- **Word of new versions.** At most once a day, when it starts, the desktop app checks GitHub for a newer release and says so in the status bar. Nothing downloads or installs on its own.
- **The `abacite` command line.** `abacite "2 * (3 + 4)"` prints `14` with the same engine. It also reads lines from stdin or a prompt, and `abacite session <file>` works out a session file and can write the results back.

### Download

- **macOS:** `Abacite-1.0.0-mac-arm64.dmg` for Apple silicon or `Abacite-1.0.0-mac-x64.dmg` for Intel. Drag Abacite to Applications. The build isn't notarized by Apple, so the first time macOS won't open it: choose **Open Anyway** in System Settings → Privacy & Security.
- **Windows:** the installer, `Abacite-1.0.0-win-x64.exe`.
- **Linux:** `Abacite-1.0.0-linux-x86_64.AppImage`. Make it executable and run it: `chmod +x Abacite-1.0.0-linux-x86_64.AppImage && ./Abacite-1.0.0-linux-x86_64.AppImage`.

See [Getting started](https://github.com/gridlocdev/abacite/blob/main/docs/getting-started.md) for running it in the browser, from source and on the command line.

**Full Changelog**: https://github.com/gridlocdev/abacite/commits/v1.0.0
