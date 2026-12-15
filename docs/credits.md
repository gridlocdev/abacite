# Credits

Abacite's own code, its decimal engine and its app icon are covered by its [MIT license](../LICENSE). It is built on these projects:

- [Preact](https://preactjs.com) and [Preact Signals](https://github.com/preactjs/signals): the user interface. MIT license.
- [Tauri](https://tauri.app): the desktop app, with its dialog, opener and single-instance plugins. MIT or Apache 2.0 license.
- [rusty-leveldb](https://github.com/dermesser/leveldb-rs) (MIT), [ureq](https://github.com/algesten/ureq) (MIT or Apache 2.0), [sha2](https://github.com/RustCrypto/hashes) (MIT or Apache 2.0) and [objc2](https://github.com/madsmtm/objc2) (MIT): the desktop app's settings import, update check, file versions and macOS window.
- [Lucide](https://lucide.dev): the shapes of the icons in the status bar and session panel (settings, panel, chevron and close icons). ISC license.

The build and test tools (Vite, TypeScript, Vitest, Playwright, ESLint, Prettier, the Tauri CLI) are listed in the `package.json` files and aren't part of the app.
