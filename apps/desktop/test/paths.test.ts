import { mkdirSync, mkdtempSync, readdirSync, rmSync, utimesSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { describe, expect, it } from 'vitest';
import {
  allowPermission,
  appFile,
  appRequestFile,
  dataPaths,
  defaultParent,
  HEADLESS_PREFIX,
  isAppUrl,
  isHeadless,
  removeStaleHeadlessProfiles,
} from '../src/index.ts';

describe('defaultParent (PRD §8.2)', () => {
  const icloud = path.join('/Users/x', 'Library', 'Mobile Documents', 'com~apple~CloudDocs');
  const base = { home: '/Users/x', documents: '/Users/x/Documents', overridden: false };
  const has = (folder: string) => folder === icloud;

  it('uses the root of iCloud Drive on a Mac that has it', () => {
    expect(defaultParent({ ...base, platform: 'darwin', exists: has })).toEqual({
      folder: icloud,
      label: 'iCloud Drive',
    });
  });

  it('uses Documents on a Mac with iCloud Drive off', () => {
    expect(defaultParent({ ...base, platform: 'darwin', exists: () => false })).toEqual({
      folder: '/Users/x/Documents',
      label: 'Documents',
    });
  });

  it('uses Documents on Linux and Windows', () => {
    for (const platform of ['linux', 'win32'] as const)
      expect(defaultParent({ ...base, platform, exists: () => true }).label).toBe('Documents');
  });

  it('never uses the real iCloud Drive when a check moved the app files', () => {
    const documents = '/tmp/check/Documents';
    expect(
      defaultParent({ ...base, documents, overridden: true, platform: 'darwin', exists: () => true }),
    ).toEqual({ folder: documents, label: 'Documents' });
  });
});

describe('dataPaths', () => {
  it('moves the app files only when a check asks', () => {
    expect(dataPaths({})).toEqual({ userData: null, temporary: false });
    expect(dataPaths({ ABACITE_USER_DATA: '/tmp/check' })).toEqual({
      userData: path.resolve('/tmp/check'),
      temporary: false,
    });
  });

  it('gives a headless run a throwaway profile unless a check names one', () => {
    const temp = () => '/tmp/abacite-headless-1';
    expect(dataPaths({}, true, temp)).toEqual({ userData: '/tmp/abacite-headless-1', temporary: true });
    expect(dataPaths({ ABACITE_USER_DATA: '/tmp/check' }, true, temp).temporary).toBe(false);
  });
});

describe('isHeadless', () => {
  it('takes the flag or the variable', () => {
    expect(isHeadless(['electron', 'out/main.js', '--headless'], {})).toBe(true);
    expect(isHeadless(['electron', 'out/main.js'], { ABACITE_HEADLESS: '1' })).toBe(true);
    expect(isHeadless(['electron', 'out/main.js'], {})).toBe(false);
  });
});

describe('app:// files', () => {
  const root = path.resolve('/app/web');

  it('serves only inside the web build', () => {
    expect(appFile(root, '/')).toBe(path.join(root, 'index.html'));
    expect(appFile(root, '/assets/index.js')).toBe(path.join(root, 'assets/index.js'));
    expect(appFile(root, '/../main.js')).toBeNull();
    expect(appFile(root, '/%2e%2e/main.js')).toBeNull();
    expect(appFile(root, '/%E0%A4%A')).toBeNull();
  });

  it('serves only the abacite host', () => {
    expect(appRequestFile(root, 'app://abacite/index.html')).toBe(path.join(root, 'index.html'));
    expect(appRequestFile(root, 'app://other/index.html')).toBeNull();
    expect(appRequestFile(root, 'app://abacite.evil/index.html')).toBeNull();
    expect(appRequestFile(root, 'not a url')).toBeNull();
  });

  it('gives our page only the clipboard, and other pages nothing', () => {
    expect(allowPermission('clipboard-sanitized-write', 'app://abacite/index.html')).toBe(true);
    expect(allowPermission('clipboard-sanitized-write', 'app://abacite')).toBe(true);
    expect(allowPermission('clipboard-sanitized-write', 'https://example.com/')).toBe(false);
    expect(allowPermission('media', 'app://abacite/index.html')).toBe(false);
    expect(allowPermission('notifications', undefined)).toBe(false);
  });

  it('trusts only our own page', () => {
    expect(isAppUrl('app://abacite/index.html')).toBe(true);
    expect(isAppUrl('app://abacite.evil/index.html')).toBe(false);
    expect(isAppUrl('https://example.com/')).toBe(false);
    expect(isAppUrl(undefined)).toBe(false);
  });
});

describe('removeStaleHeadlessProfiles', () => {
  it('removes old, unlocked headless profiles and nothing else', () => {
    const root = mkdtempSync(path.join(tmpdir(), 'abacite-sweep-'));
    try {
      const make = (name: string, ageMs: number, lock = false) => {
        const folder = path.join(root, name);
        mkdirSync(folder);
        writeFileSync(path.join(folder, 'Preferences'), '{}');
        if (lock) writeFileSync(path.join(folder, 'SingletonLock'), '');
        const when = (Date.now() - ageMs) / 1000;
        utimesSync(folder, when, when);
      };
      make(`${HEADLESS_PREFIX}old`, 3_600_000);
      make(`${HEADLESS_PREFIX}running`, 3_600_000, true);
      make(`${HEADLESS_PREFIX}starting`, 1_000);
      make('someone-else', 3_600_000);
      expect(removeStaleHeadlessProfiles(root).map((f) => path.basename(f))).toEqual([
        `${HEADLESS_PREFIX}old`,
      ]);
      expect(readdirSync(root).sort()).toEqual([
        `${HEADLESS_PREFIX}running`,
        `${HEADLESS_PREFIX}starting`,
        'someone-else',
      ]);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });

  it('does nothing when the folder can’t be read', () => {
    expect(removeStaleHeadlessProfiles(path.join(tmpdir(), 'abacite-no-such-folder'))).toEqual([]);
  });
});
