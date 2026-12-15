// Desktop checks: the built app starts headless (no window, Dock icon or system dialog) on a throwaway profile
// and calculates. `just e2e-desktop` builds it first. The throwaway profile matters: the app must never read the
// owner's settings or window state. What the page itself does is covered by the `webkit` and `web` projects.
import { chmodSync, cpSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { DesktopApp } from './desktopApp.ts';
import { expect, test } from './fixtures.ts';

const OLD_PROFILE = fileURLToPath(new URL('./fixtures/electron-profile', import.meta.url));

test.describe('Desktop and browser', () => {
  let temp: string;
  let app: DesktopApp;

  /** Starts the app headless on the test's own profile. */
  function launch(extra: NodeJS.ProcessEnv = {}): DesktopApp {
    app = new DesktopApp({
      ...process.env,
      ABACITE_HEADLESS: '1',
      ABACITE_USER_DATA: path.join(temp, 'profile'),
      ...extra,
    });
    return app;
  }

  const text = (selector: string) =>
    app.evaluate((s) => document.querySelector(s)?.textContent ?? null, selector);
  const exists = (selector: string) => app.evaluate((s) => document.querySelector(s) !== null, selector);
  const expectDisplay = (value: string) => expect.poll(() => text('[data-testid="display"]')).toBe(value);
  const lineHasFocus = () =>
    app.evaluate(() => document.activeElement?.hasAttribute('data-ab-line') ?? false);

  /**
   * A first start on a fresh profile asks where to keep sessions: take Documents/Abacite (inside the profile). A
   * check's run never offers the real iCloud Drive.
   */
  async function firstStart(): Promise<void> {
    const useDefault = () =>
      app.evaluate(() => {
        const buttons = [...document.querySelectorAll('button')];
        const button = buttons.find((b) => b.textContent === 'Use Documents/Abacite');
        button?.click();
        return button !== undefined;
      });
    await expect.poll(useDefault, { message: 'the question about the folder' }).toBe(true);
    await expect.poll(lineHasFocus).toBe(true);
  }

  test.beforeEach(() => {
    // realpath: macOS's temp folder is behind a symlink, and the app may report the real path.
    temp = realpathSync(mkdtempSync(path.join(tmpdir(), 'abacite-e2e-')));
  });

  test.afterEach(async () => {
    if (app.process.exitCode === null) app.process.kill();
    await app.exited;
    rmSync(temp, { recursive: true, force: true });
  });

  test('the desktop app starts headless, calculates, and keeps its session and settings', async () => {
    launch();
    await firstStart();
    if (process.platform === 'darwin') {
      // No title bar: the traffic lights sit in the middle of the page's 44 px top row.
      expect(await exists('html.ab-unified')).toBe(true);
      expect(Math.abs((await app.window()).lights! - 22)).toBeLessThanOrEqual(1);
    }
    // The page's clipboard and file versions need a secure page.
    expect(await app.evaluate(() => isSecureContext && 'clipboard' in navigator && 'subtle' in crypto)).toBe(
      true,
    );
    await app.type('2*(3+4)');
    await expectDisplay('14');
    await app.press('Enter');
    // The one session, named for when it was made (`2026-11-19 at 2.05 PM.txt`).
    const folder = path.join(temp, 'profile', 'Documents', 'Abacite');
    const saved = () => {
      const names = readdirSync(folder).filter((n) => n.endsWith('.txt'));
      expect(names).toEqual([expect.stringMatching(/^\d{4}-\d{2}-\d{2} at \d{1,2}\.\d{2} [AP]M\.txt$/)]);
      return readFileSync(path.join(folder, names[0]!), 'utf8');
    };
    await expect.poll(saved, { message: 'the session is saved' }).toBe('2*(3+4)  # = 14\n');

    await app.clickMenu('view.scientific');
    await expect.poll(() => exists('[aria-label="Scientific keys"]')).toBe(true);
    // Choosing the mode that is already on: the system unticks the item, and the page puts the tick back.
    await app.clickMenu('view.scientific');
    await expect.poll(() => app.checked('view.scientific')).toBe(true);

    // Showing the session adds the panel's width to the window, and hiding it gives that width back.
    const width = async () => (await app.window()).width;
    const before = await width();
    await app.clickMenu('view.session');
    await expect.poll(width, { message: 'the window grows by the session' }).toBe(before + 260);
    await app.clickMenu('view.session');
    await expect.poll(width, { message: 'the window is its old size again' }).toBe(before);
    expect((await app.window()).visible, 'no window shows on the screen').toBe(false);
    await app.close();
    expect(app.process.exitCode).toBe(0);
    expect(app.stderr).toBe('');

    launch();
    await expect.poll(() => exists('[aria-label="Scientific keys"]'), 'the keypad is remembered').toBe(true);
    await expectDisplay('14');
    // ⌘N (Ctrl+N) belongs to the app here, not to a browser: it starts an empty session.
    await app.clickMenu('file.new');
    await expectDisplay('0');
  });

  for (const [how, quit] of [
    ['its window closes', () => app.close()],
    ...(process.platform === 'darwin' ? [['it is quit from the Dock', () => app.terminate()] as const] : []),
  ] as const) {
    test(`a line that could not be saved is offered again after ${how}`, async () => {
      launch();
      await firstStart();
      await app.type('1+1');
      await app.press('Enter');
      const folder = path.join(temp, 'profile', 'Documents', 'Abacite');
      await expect.poll(() => readdirSync(folder).filter((n) => n.endsWith('.txt')).length).toBe(1);
      const file = path.join(
        folder,
        readdirSync(folder).find((n) => n.endsWith('.txt'))!,
      );
      await expect.poll(() => readFileSync(file, 'utf8')).toBe('1+1  # = 2\n');
      // The save's lock file goes last; in a folder that refuses changes it would stay and block the next save.
      await expect.poll(() => readdirSync(folder)).toEqual([path.basename(file)]);
      chmodSync(folder, 0o500);
      try {
        // The app is still trying to save when it quits, so nothing but quitting keeps the line.
        await app.type('12*12');
        const kept = await app.evaluate(() => {
          const init = { key: 'Enter', code: 'Enter', bubbles: true, cancelable: true };
          document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', init));
          return Object.values(localStorage).some((value) => value.includes('12*12'));
        });
        expect(kept, 'no snapshot before quitting').toBe(false);
        await quit();
      } finally {
        chmodSync(folder, 0o700);
      }
      expect(readFileSync(file, 'utf8')).toBe('1+1  # = 2\n');
      launch();
      const restore = () =>
        app.evaluate(() => {
          const button = [...document.querySelectorAll('button')].find((b) => b.textContent === 'Restore');
          button?.click();
          return button !== undefined;
        });
      await expect.poll(restore, { message: 'the recovery dialog' }).toBe(true);
      await expect.poll(() => readFileSync(file, 'utf8')).toBe('1+1  # = 2\n12*12  # = 144\n');
    });
  }

  test('--headless alone runs on a throwaway profile and shows no native UI', async () => {
    const { ABACITE_HEADLESS: _headless, ABACITE_USER_DATA: _userData, ...inherited } = process.env;
    // The app's temporary folder goes in one of the test's own, which the test removes afterwards.
    app = new DesktopApp({ ...inherited, TMPDIR: temp, TEMP: temp, TMP: temp }, ['--headless']);
    await firstStart();
    expect(readdirSync(temp)).toEqual([expect.stringMatching(/^abacite-headless-/)]);
    // The save dialog is recorded, not shown.
    await app.clickMenu('file.export');
    await expect.poll(async () => (await app.log()).dialogs).toEqual(['Export Session']);
    expect((await app.window()).visible).toBe(false);
  });

  test('a newer release shows in the status bar, and Download opens its page', async () => {
    const page = 'https://github.com/gridlocdev/abacite/releases/tag/v99.0.0';
    launch({ ABACITE_TEST_RELEASE: JSON.stringify({ tag_name: 'v99.0.0', html_url: page }) });
    await firstStart();
    await expect.poll(() => text('[data-testid="notice"]')).toContain('Abacite 99.0.0 is available.');
    await app.click('[data-testid="notice"] a');
    await expect.poll(async () => (await app.log()).opened_links).toEqual([page]);
    // Nor can the page leave the app.
    await app.evaluate(() => void (location.href = 'https://example.com/'));
    expect(await exists('[data-ab-line]')).toBe(true);
  });

  test('the first start takes over the settings of the Electron versions, once', async () => {
    cpSync(OLD_PROFILE, path.join(temp, 'profile'), { recursive: true });
    launch();
    await firstStart();
    expect(await exists('[aria-label="Scientific keys"]'), 'the old app was in Scientific').toBe(true);
    await app.clickMenu('view.basic');
    await expect.poll(() => exists('[aria-label="Scientific keys"]')).toBe(false);
    await app.close();
    launch();
    await expect.poll(lineHasFocus).toBe(true);
    expect(await exists('[aria-label="Scientific keys"]'), 'a later choice stays').toBe(false);
  });

  // Only the Mac’s web view can be asked to end its process.
  if (process.platform === 'darwin')
    test('the page comes back when its process ends', async () => {
      launch();
      await firstStart();
      await app.request('eval', 'globalThis.before = true');
      await app.request('crash');
      // A page that is gone doesn't answer, so each question has a time limit.
      const back = () =>
        Promise.race([
          app.request('eval', "!('before' in globalThis) && document.querySelector('button') !== null"),
          new Promise((resolve) => setTimeout(() => resolve('no answer'), 300)),
        ]);
      await expect.poll(back).toBe(true);
    });

  test('a check that dies leaves no app behind', async () => {
    launch();
    await firstStart();
    app.process.stdin!.end();
    expect(await app.exited).toBe(0);
  });
});
