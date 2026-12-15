// Drives the desktop app for the checks. The app is a native program around the system's web view, which
// Playwright can't attach to, so a debug build answers requests on its stdin (apps/desktop/src-tauri/src/checks.rs).
import { spawn, type ChildProcess } from 'node:child_process';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

const BINARY = fileURLToPath(
  new URL(
    `../apps/desktop/src-tauri/target/debug/abacite${process.platform === 'win32' ? '.exe' : ''}`,
    import.meta.url,
  ),
);

/** What a headless run would have shown (`HeadlessLog` in main.rs). */
export interface HeadlessLog {
  readonly opened_links: readonly string[];
  readonly dialogs: readonly string[];
}

export interface WindowInfo {
  readonly visible: boolean;
  /** How far down the middle of the traffic lights is (macOS only). */
  readonly lights: number | null;
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}

interface Waiting {
  resolve(value: unknown): void;
  reject(error: Error): void;
}

export class DesktopApp {
  readonly process: ChildProcess;
  stderr = '';
  readonly exited: Promise<number | null>;
  readonly #waiting = new Map<number, Waiting>();
  #next = 1;

  constructor(env: NodeJS.ProcessEnv, args: readonly string[] = []) {
    this.process = spawn(BINARY, args, { env, stdio: ['pipe', 'pipe', 'pipe'] });
    this.process.stderr!.on('data', (chunk: Buffer) => (this.stderr += chunk.toString()));
    createInterface({ input: this.process.stdout! }).on('line', (line) => {
      const reply = JSON.parse(line) as { id: number; value?: unknown; error?: string };
      const waiting = this.#waiting.get(reply.id);
      this.#waiting.delete(reply.id);
      if (reply.error !== undefined) waiting?.reject(new Error(reply.error));
      else waiting?.resolve(reply.value);
    });
    this.exited = new Promise((resolve) => {
      this.process.once('exit', (code) => {
        for (const w of this.#waiting.values())
          w.reject(new Error(`The app quit (${code}).\n${this.stderr}`));
        this.#waiting.clear();
        resolve(code);
      });
    });
  }

  request(op: string, arg = ''): Promise<unknown> {
    const id = this.#next++;
    return new Promise((resolve, reject) => {
      this.#waiting.set(id, { resolve, reject });
      this.process.stdin!.write(`${JSON.stringify({ id, op, arg })}\n`);
    });
  }

  /** Runs `fn` in the page with `arg`, waiting for a promise it returns. */
  async evaluate<A, R>(fn: (arg: A) => R | Promise<R>, arg?: A): Promise<R> {
    const slot = `check${this.#next}`;
    await this.request(
      'eval',
      `globalThis.${slot} = null; Promise.resolve().then(() => (${fn.toString()})(${JSON.stringify(arg) ?? ''}))
        .then((value) => ({ value }), (e) => ({ error: String(e) })).then((r) => { globalThis.${slot} = r; }); true`,
    );
    for (;;) {
      const done = (await this.request('eval', `globalThis.${slot}`)) as { value: R; error?: string } | null;
      if (done?.error !== undefined) throw new Error(done.error);
      if (done) return done.value;
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
  }

  /** Clicks the middle of an element with the mouse (macOS only), as a link to a new window needs. */
  async click(selector: string): Promise<void> {
    const middle = await this.evaluate((s) => {
      const box = document.querySelector(s)!.getBoundingClientRect();
      return `${box.x + box.width / 2},${box.y + box.height / 2}`;
    }, selector);
    await this.request('mouse', middle);
  }

  /** Types into the focused field, as the keyboard does. */
  type = (text: string) =>
    this.evaluate((t) => {
      for (const key of t) {
        const target = document.activeElement ?? document.body;
        const down = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true });
        if (target.dispatchEvent(down)) document.execCommand('insertText', false, key);
      }
    }, text);

  /** Presses one key, with ⌘ (Ctrl elsewhere) when `mod` is set. */
  press = (key: string, mod = false) =>
    this.evaluate(
      (k) => {
        const held = k.mac ? { metaKey: k.mod } : { ctrlKey: k.mod };
        const init = { key: k.key, code: k.code, bubbles: true, cancelable: true, ...held };
        (document.activeElement ?? document.body).dispatchEvent(new KeyboardEvent('keydown', init));
      },
      {
        key,
        code: key.length === 1 ? `Key${key.toUpperCase()}` : key,
        mod,
        mac: process.platform === 'darwin',
      },
    );

  window = () => this.request('window') as Promise<WindowInfo>;
  log = () => this.request('log') as Promise<HeadlessLog>;
  checked = (command: string) => this.request('checked', command) as Promise<boolean>;
  clickMenu = (command: string) => this.request('click', command);

  /** Closes the window as the user does, which quits the app. */
  async close(): Promise<void> {
    if (this.process.exitCode === null) {
      this.request('close').catch(() => {});
      await this.exited;
    }
  }

  /** Quits as the Dock does: the app ends without its window closing first (macOS only). */
  async terminate(): Promise<void> {
    this.request('terminate').catch(() => {});
    await this.exited;
  }
}
