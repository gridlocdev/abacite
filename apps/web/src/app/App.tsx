import type { ReadonlySignal } from '@preact/signals';
import type { CommandCatalog } from '@abacite/ui';
import { Icon } from '@abacite/ui';
import type { AppController } from './controller.ts';
import { Dialogs } from './Dialogs.tsx';
import { ErrorText } from './ErrorText.tsx';
import { ExpressionLine } from './ExpressionLine.tsx';
import { classicPending } from './classic.ts';
import { Keypad } from './Keypad.tsx';
import type { Release } from './native.ts';
import { SessionDialogs } from './SessionDialogs.tsx';
import { inBrowserStorage, inReadOnlyFolder, type SessionFolders } from './sessionFolders.ts';
import { SessionPanel } from './SessionPanel.tsx';

/** The display (PRD §9.1): the angle unit, then the result, right-aligned, shrinking to fit. */
function Display({ app }: { readonly app: AppController }) {
  const shown = app.shown.value;
  const angle = app.settings.value.angle;
  const long = shown.kind === 'error' ? 0 : shown.text.length;
  const classic = app.classicEntry();
  return (
    <section class="ab-display" aria-label="Display">
      <div class="ab-display-flags">
        <span title={angle === 'deg' ? 'Angles are in degrees' : 'Angles are in radians'}>
          {angle === 'deg' ? 'DEG' : 'RAD'}
        </span>
        {app.memorySet() && <span title="Memory is set">M</span>}
        {app.second.value && <span>2nd</span>}
        {classic && <span title="Classic entry (⌘E)">CLASSIC</span>}
      </div>
      {classic && (
        <div class="ab-display-pending" data-testid="pending">
          {classicPending(app.classic.value)}
        </div>
      )}
      <output
        class={`ab-value ab-value-${shown.kind}`}
        data-testid="display"
        style={long ? { '--ab-chars': String(Math.max(long, 10)) } : undefined}
      >
        {shown.kind === 'error' ? <ErrorText message={shown.text} /> : shown.text}
      </output>
    </section>
  );
}

/**
 * The status bar: the latest notice with its action, a failed save until a save works, and in the browser's
 * own storage or a read-only folder the storage note (PRD §8.2, §8.3), and the live region for screen readers (PRD §14).
 */
function StatusBar({
  app,
  catalog,
  folders,
  release,
}: {
  readonly app: AppController;
  readonly catalog: CommandCatalog;
  readonly folders?: SessionFolders;
  readonly release?: Release | null;
}) {
  const notice = app.notice.value;
  const current = folders?.current.value ?? null;
  const failed = current?.state.value === 'failed' ? current.name.value : null;
  return (
    <footer class="ab-status">
      <div
        data-testid="notice"
        class={`ab-notice${notice?.tone === 'error' || (!notice && failed) ? ' ab-notice-error' : ''}`}
      >
        {!notice && failed !== null && current && (
          <>
            <span>Couldn’t save {failed}.</span>
            <button
              type="button"
              class="ab-link-button"
              onPointerDown={(e) => e.preventDefault()}
              onClick={() => void current.save()}
            >
              Try Again
            </button>
          </>
        )}
        {!notice && failed === null && release && (
          <>
            <span>Abacite {release.version} is available.</span>
            <a class="ab-link-button" href={release.url} target="_blank" rel="noopener noreferrer">
              Download
            </a>
          </>
        )}
        {!notice && failed === null && !release && inBrowserStorage(current) && (
          <span class="ab-storage-note">Stored in this browser</span>
        )}
        {!notice && failed === null && !release && current && inReadOnlyFolder(current) && (
          <span class="ab-storage-note">{current.folder.label} is read-only: new lines aren’t saved</span>
        )}
        {notice && (
          <>
            <span>{notice.text}</span>
            {notice.action && (
              <button
                type="button"
                class="ab-link-button"
                onPointerDown={(e) => e.preventDefault()}
                onClick={() => {
                  const run = notice.action!.run;
                  app.dismissNotice();
                  run();
                }}
              >
                {notice.action.label}
              </button>
            )}
          </>
        )}
      </div>
      <SessionToggle app={app} catalog={catalog} />
      <button
        type="button"
        class="ab-icon-button ab-small"
        aria-label="Settings"
        title={labelWithKeys(catalog, 'app.settings', 'Settings')}
        onClick={() => app.open('settings')}
      >
        <Icon name="settings" />
      </button>
      <div class="ab-live" role="status" aria-live="polite" aria-atomic="true">
        {app.announcement.value}
      </div>
    </footer>
  );
}

/** A button's tooltip: its label, then the shortcut of the command it runs, as in "Settings (⌘,)". */
function labelWithKeys(catalog: CommandCatalog, id: string, label: string): string {
  const command = catalog.get(id);
  const keys = command ? catalog.keys(command).join('') : '';
  return keys ? `${label} (${keys})` : label;
}

/** Shows or hides the session pane with the mouse; the same command as ⌘T (PRD §9.1). */
function SessionToggle({ app, catalog }: { readonly app: AppController; readonly catalog: CommandCatalog }) {
  const shown = app.settings.value.showSession;
  const label = shown ? 'Hide Session' : 'Show Session';
  return (
    <button
      type="button"
      class="ab-icon-button ab-small"
      aria-label="Session panel"
      aria-pressed={shown}
      title={labelWithKeys(catalog, 'view.session', label)}
      onPointerDown={(e) => e.preventDefault()}
      onClick={() => catalog.run('view.session')}
    >
      <Icon name={shown ? 'panel-right-close' : 'panel-right-open'} />
    </button>
  );
}

export function App(props: {
  readonly app: AppController;
  readonly catalog: CommandCatalog;
  /** The session folders; without them (tests) the session lives in memory only. */
  readonly folders?: SessionFolders;
  /** A newer release, from the desktop app's update check (PRD §12). */
  readonly release?: ReadonlySignal<Release | null>;
}) {
  const { app, catalog, folders, release } = props;
  const { mode, showSession } = app.settings.value;
  const current = folders?.current.value ?? null;
  // Nothing to type into until a session is open: keys would change a session about to be replaced.
  const ready = !folders || current !== null;
  return (
    <div class={`ab-app ab-mode-${mode}${showSession ? ' ab-with-session' : ''}`}>
      <div class="ab-body">
        {ready && (
          <>
            <main class="ab-calc">
              <div class="ab-screen">
                <Display app={app} />
                {!app.classicEntry() && <ExpressionLine app={app} />}
              </div>
              <Keypad app={app} />
            </main>
            {showSession && <SessionPanel app={app} name={current?.name.value ?? null} />}
          </>
        )}
      </div>
      <StatusBar
        app={app}
        catalog={catalog}
        release={release?.value ?? null}
        {...(folders ? { folders } : {})}
      />
      <Dialogs app={app} catalog={catalog} />
      {folders && <SessionDialogs app={app} folders={folders} />}
    </div>
  );
}
