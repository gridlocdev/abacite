/**
 * Which session folder is open (PRD §8.2), and switching between them: the desktop app's folder on disk, or in
 * the browser a folder the user picked or the browser's own storage. Each folder gets its own OpenSession. Where
 * the browser has no `showDirectoryPicker` (Firefox, Safari), a folder picked with the file input opens read-only.
 */
import { signal } from '@preact/signals';
import {
  BROWSER_LABEL,
  FileListFolder,
  NativeFolder,
  SessionLibrary,
  after,
  allowFolder,
  browserFolder,
  canPickFolder,
  canPickFolderFiles,
  forgetPickedFolder,
  pickFolder,
  pickFolderFiles,
  pickedFolder,
  type Folder,
  type SessionKeep,
} from '@abacite/ui';
import type { AppController } from './controller.ts';
import type { AbaciteNative } from './native.ts';
import { OpenSession, type OpenSessionOptions } from './openSession.ts';

/** A folder ready to open; `key` names it in the app's storage (last session, snapshots). */
export interface OpenedFolder {
  readonly folder: Folder;
  readonly key: string;
}

/** The question the folder dialog asks before any folder is open. */
export type FolderSetup =
  /** Desktop, first start: no folder chosen yet. */
  | { readonly kind: 'first' }
  /** Desktop: the remembered folder isn't there (an unplugged drive). */
  | { readonly kind: 'missing'; readonly folder: string }
  /** Browser: the remembered folder needs the user's permission again. */
  | { readonly kind: 'allow'; readonly name: string }
  /** Opening the folder failed. */
  | { readonly kind: 'failed'; readonly message: string };

/** What differs between the desktop app and the browser. */
export interface FolderPlatform {
  /** The folder to open at start, or the question to ask first. */
  first(): Promise<OpenedFolder | FolderSetup>;
  /** True when the user can pick a folder of their own. */
  readonly canChoose: boolean;
  /** Where the user can't pick a folder, why, and where they can: Open Session Folder… shows it. */
  readonly whyCantChoose: string | null;
  /**
   * True when the session stays open while the user picks: the file input's pick may never settle (a browser
   * without its `cancel` event), so it must not leave the app without a session.
   */
  readonly openWhilePicking: boolean;
  /** Asks the user for a folder; null when they cancel. */
  choose(): Promise<OpenedFolder | null>;
  /** The folder dialog's first answer: iCloud Drive/Abacite (or Documents/Abacite), or the browser's own storage. */
  readonly defaultTitle: string;
  /** `remember`: the browser forgets a folder it picked, so the next visit starts in its own storage too. */
  useDefault(remember: boolean): Promise<OpenedFolder>;
  /** Offer the default folder as a command too (browser, which can switch back from a picked folder). */
  readonly offersDefault: boolean;
  /** Saves a copy of a session where the user says; false when they cancel. */
  exportSession(name: string, text: string): Promise<boolean>;
  /** Asks again for the remembered folder (browser); null when the user says no. */
  allow(): Promise<OpenedFolder | null>;
}

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

export class SessionFolders {
  /** The open folder's open session; null until a folder is open, and while another is being picked. */
  readonly current = signal<OpenSession | null>(null);
  readonly setup = signal<FolderSetup | null>(null);
  readonly platform: FolderPlatform;
  readonly #app: AppController;
  readonly #keep: SessionKeep;
  readonly #options: Partial<OpenSessionOptions>;

  constructor(
    app: AppController,
    platform: FolderPlatform,
    keep: SessionKeep,
    options: Partial<OpenSessionOptions> = {},
  ) {
    this.#app = app;
    this.platform = platform;
    this.#keep = keep;
    this.#options = options;
  }

  /** Opens the folder of the last visit, or asks which one to use. */
  async start(): Promise<void> {
    let first: OpenedFolder | FolderSetup;
    try {
      first = await this.platform.first();
    } catch (e) {
      first = { kind: 'failed', message: message(e) };
    }
    if ('key' in first) await this.#use(first);
    else this.#ask(first);
  }

  /** ⌘O: asks for another folder and opens it, after the open session's last save. */
  async choose(): Promise<void> {
    const old = this.current.value;
    const setup = this.setup.value;
    // Nothing is saved or checked while the picker is open: on desktop, the folder changes as it closes. The file
    // input's pick keeps the session open, and opens the input before anything else, while the click still counts.
    if (old && !this.platform.openWhilePicking) {
      await old.flush();
      old.snapshot();
      this.current.value = null;
    }
    let picked: OpenedFolder | null = null;
    try {
      picked = await this.platform.choose();
    } catch (e) {
      this.#app.say(`Couldn’t open the folder: ${message(e)}`, { tone: 'error' });
    }
    if (picked) {
      await this.#use(picked, old);
      if (picked.folder.readOnly && this.current.value?.folder === picked.folder)
        this.#app.say(
          `Opened ${picked.folder.label} read-only. New lines aren’t saved; Export Session keeps a copy.`,
        );
    } else if (old) this.current.value = old;
    else this.#ask(setup ?? { kind: 'first' });
  }

  /** The folder dialog's first answer. */
  async useDefault(remember = true): Promise<void> {
    try {
      await this.#use(await this.platform.useDefault(remember), this.current.value);
    } catch (e) {
      this.#ask({ kind: 'failed', message: message(e) });
    }
  }

  /** Browser: allows the remembered folder again; a no keeps the question up. */
  async allow(): Promise<void> {
    const folder = await this.platform.allow();
    if (folder) await this.#use(folder);
  }

  /** Export Session…: the open session as `<name>.txt`. */
  async exportSession(): Promise<void> {
    const current = this.current.value;
    const name = current?.name.value;
    if (!current || name == null) return;
    if (await this.platform.exportSession(name, current.text())) this.#app.say(`Exported ${name}.`);
  }

  /** The folder dialog was closed without an answer: the default folder for now, so the app can start. */
  dismissSetup(): void {
    void this.useDefault(false);
  }

  #ask(setup: FolderSetup): void {
    this.setup.value = setup;
    this.#app.open('folder');
  }

  async #use(opened: OpenedFolder, old: OpenSession | null = null): Promise<void> {
    if (old) {
      await old.flush();
      old.stop();
    }
    this.setup.value = null;
    if (this.#app.dialog.peek() === 'folder') this.#app.close();
    const current = new OpenSession({
      ...this.#options,
      app: this.#app,
      folder: opened.folder,
      key: opened.key,
      keep: this.#keep,
    });
    try {
      await current.start();
    } catch (e) {
      current.stop();
      this.current.value = null;
      this.#ask({ kind: 'failed', message: message(e) });
      return;
    }
    this.current.value = current;
  }
}

const baseName = (path: string) => path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;

/** The desktop app's folders, through the bridge. */
export function desktopPlatform(native: AbaciteNative): FolderPlatform {
  const opened = (path: string): OpenedFolder => ({
    folder: new NativeFolder((op, args) => native.folder(op, args), baseName(path)),
    key: path,
  });
  // Documents until the main process says whether iCloud Drive is there; `first` runs before the question shows.
  let defaultTitle = 'Use Documents/Abacite';
  return {
    async first() {
      const info = await native.folderInfo();
      defaultTitle = `Use ${info.defaultLabel}`;
      if (info.folder === null) return { kind: 'first' };
      return info.missing ? { kind: 'missing', folder: info.folder } : opened(info.folder);
    },
    canChoose: true,
    whyCantChoose: null,
    openWhilePicking: false,
    async choose() {
      const path = await native.chooseFolder();
      return path === null ? null : opened(path);
    },
    get defaultTitle() {
      return defaultTitle;
    },
    async useDefault() {
      return opened(await native.useDefaultFolder());
    },
    offersDefault: false,
    exportSession: (name, text) => native.exportSession(name, text),
    allow: () => Promise.resolve(null),
  };
}

/** The key of the browser's own storage. */
export const BROWSER_KEY = 'browser';

/** How this browser can pick a folder; tests pass their own. */
export interface BrowserPickers {
  /** The File System Access API (`showDirectoryPicker`): a folder the app can write to and remember. */
  readonly folder: boolean;
  /** The `webkitdirectory` file input: a read-only snapshot of the folder's files; null without one. */
  readonly files: (() => Promise<File[] | null>) | null;
}

const browserPickers = (): BrowserPickers => ({
  folder: canPickFolder(),
  files: canPickFolderFiles() ? () => pickFolderFiles() : null,
});

/** Where no browser way to pick a folder exists. */
export const NO_FOLDER_IN_BROWSER =
  'This browser can’t open a folder. The Abacite desktop app keeps sessions in a folder on disk.';

/**
 * The browser's folders: one the user picked, or the browser's own storage. The picker is chosen by feature:
 * `showDirectoryPicker` first, then the file input, which gives a read-only folder.
 */
export function browserPlatform(pickers: BrowserPickers = browserPickers()): FolderPlatform {
  let remembered: FileSystemDirectoryHandle | null = null;
  const picked = (folder: Folder): OpenedFolder => ({ folder, key: `picked:${folder.label}` });
  const canChoose = pickers.folder || pickers.files !== null;
  return {
    async first() {
      const found = await pickedFolder();
      if (found?.state === 'ready') return picked(found.folder);
      if (found?.state === 'ask') {
        remembered = found.handle;
        return { kind: 'allow', name: found.handle.name };
      }
      return { folder: await browserFolder(), key: BROWSER_KEY };
    },
    canChoose,
    whyCantChoose: canChoose ? null : NO_FOLDER_IN_BROWSER,
    openWhilePicking: !pickers.folder,
    async choose() {
      if (pickers.folder) {
        const folder = await pickFolder();
        return folder ? picked(folder) : null;
      }
      const files = await pickers.files?.();
      if (!files) return null;
      const folder = new FileListFolder(files);
      // Checked before the open session closes, so a folder with nothing to open leaves it open.
      if (!(await new SessionLibrary(folder).names()).length)
        throw new Error(`${folder.label} has no sessions (.txt files).`);
      return { folder, key: `files:${folder.label}` };
    },
    defaultTitle: 'Keep Sessions in This Browser',
    offersDefault: canChoose,
    exportSession: (name, text) => {
      download(`${name}.txt`, text);
      return Promise.resolve(true);
    },
    async useDefault(remember) {
      if (remember) await forgetPickedFolder();
      return { folder: await browserFolder(), key: BROWSER_KEY };
    },
    async allow() {
      if (!remembered) return null;
      const folder = await allowFolder(remembered);
      return folder ? picked(folder) : null;
    },
  };
}

/** Downloads `text` as a file. */
function download(file: string, text: string): void {
  const url = URL.createObjectURL(new Blob([text], { type: 'text/plain;charset=utf-8' }));
  const a = document.createElement('a');
  a.href = url;
  a.download = file;
  a.click();
  // Some browsers read the file a little after the click.
  after(10_000, () => URL.revokeObjectURL(url));
}

/** True when the open folder can only be read (picked with the file input). */
export const inReadOnlyFolder = (current: OpenSession | null) => current?.readOnly === true;

/** Why the commands that write are disabled in a read-only folder. */
export const readOnlyReason = (current: OpenSession | null) =>
  `${current?.folder.label ?? 'This folder'} is read-only in this browser. The Abacite desktop app can change it.`;

/** True when the open folder is the browser's own storage. */
export const inBrowserStorage = (current: OpenSession | null) => current?.folder.label === BROWSER_LABEL;
