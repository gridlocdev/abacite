// Runs in the page before its own scripts: gives it `abaciteNative` (apps/web/src/app/native.ts), the only way
// it reaches the desktop app. `__HOST__` is replaced by the version, the window style and the settings to import.
(() => {
  const host = __HOST__;
  const call = (name, args) => globalThis.__TAURI_INTERNALS__.invoke(name, args);
  const tell = (name, args) => void call(name, args).catch((e) => console.warn(`${name} failed:`, e));
  const commands = [];
  const fullScreen = [];

  // What the Electron versions kept in their own storage, once; anything this version saved already wins.
  for (const [key, value] of Object.entries(host.imported))
    if (localStorage.getItem(key) === null) localStorage.setItem(key, value);

  // Called by the Rust side.
  Object.defineProperty(globalThis, '__abaciteHost', {
    value: Object.freeze({
      command: (id) => commands.forEach((fn) => fn(id)),
      fullScreen: (on) => fullScreen.forEach((fn) => fn(on)),
      // The window is about to close: the page keeps a snapshot of unsaved work, as when a tab goes away.
      closing: () => dispatchEvent(new PageTransitionEvent('pagehide')),
    }),
  });

  Object.defineProperty(globalThis, 'abaciteNative', {
    value: Object.freeze({
      version: host.version,
      chrome: host.chrome,
      onFullScreen: (fn) => void fullScreen.push(fn),
      setMenu: (items) => tell('set_menu', { items }),
      onCommand: (fn) => void commands.push(fn),
      resizeWindow: (from, to) => tell('resize_window', { from, to }),
      folderInfo: () => call('folder_info'),
      useDefaultFolder: () => call('use_default_folder'),
      chooseFolder: () => call('choose_folder'),
      folder: (op, args) => call('folder', { op, args }),
      exportSession: (name, text) => call('export_session', { name, text }),
      latestRelease: () => call('latest_release'),
    }),
  });

  // The web view's own right-click menu (spelling, Cut, Copy, Paste) belongs on text. The page opens its menus
  // itself; anywhere else the web view would offer to reload the page.
  addEventListener('contextmenu', (e) => {
    const field = e.target instanceof Element && e.target.closest('input, textarea, [contenteditable]');
    if (!field && !getSelection()?.toString().trim()) e.preventDefault();
  });

  // WebKit checks a link to a new window against the rule that the page never leaves the app, and drops it.
  // `window.open` skips that check and reaches the app, which opens the link in the browser.
  addEventListener('click', (e) => {
    const link = e.target instanceof Element && e.target.closest('a[target="_blank"]');
    if (!link || e.defaultPrevented) return;
    e.preventDefault();
    open(link.href);
  });

  // With no title bar, the top row drags the window and a double-click on it zooms the window. Styles mark
  // other places that drag (`--app-region: drag`) and the controls in them that don't (`no-drag`).
  if (host.chrome === 'unified')
    addEventListener('mousedown', (e) => {
      if (e.button !== 0 || e.defaultPrevented || !(e.target instanceof Element)) return;
      const region = getComputedStyle(e.target).getPropertyValue('--app-region').trim();
      const top = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--ab-titlebar'));
      if (region === 'no-drag' || (region !== 'drag' && !(e.clientY < top))) return;
      e.preventDefault();
      tell(e.detail === 2 ? 'title_bar_double_click' : 'drag_window');
    });
})();
