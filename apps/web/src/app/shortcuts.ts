/** What the Keyboard Shortcuts window lists (PRD §10): every command with a key, plus keys that aren't commands. */
import {
  COMMAND_GROUPS,
  formatShortcut,
  pressedShortcut,
  type CommandCatalog,
  type CommandGroup,
  type ShortcutEvent,
} from '@abacite/ui';

export interface ShortcutLine {
  readonly title: string;
  /** Each way to press it; a way is one or more keys pressed in turn. */
  readonly keys: readonly (readonly string[])[];
}

export interface ShortcutGroup {
  readonly title: string;
  readonly lines: readonly ShortcutLine[];
}

const GROUP_TITLES: Record<CommandGroup, string> = {
  File: 'App',
  Edit: 'Calculating',
  View: 'View',
  Help: 'Help',
};

/** Keys handled outside the catalog: the line's own typing, lists and dialogs. */
function extras(mac: boolean): Partial<Record<CommandGroup, ShortcutLine[]>> {
  return {
    Edit: [{ title: 'Paste, cleaning grouping commas from numbers', keys: [[mac ? '⌘V' : 'Ctrl+V']] }],
    Help: [
      {
        title: 'Next / previous command in the command menu',
        keys: mac ? [['↓'], ['↑'], ['⇥'], ['⇧⇥']] : [['Down'], ['Up'], ['Tab'], ['Shift+Tab']],
      },
      { title: "Run a window's main button (Done, Rename…)", keys: [[mac ? '⌘↩' : 'Ctrl+Enter']] },
      { title: 'Close a window or menu', keys: [['Esc']] },
    ],
  };
}

export function shortcutGroups(catalog: CommandCatalog, mac: boolean): ShortcutGroup[] {
  const more = extras(mac);
  return COMMAND_GROUPS.map((group) => {
    const lines: ShortcutLine[] = catalog.all
      .filter((c) => c.group === group && c.sequences.length > 0)
      .map((c) => ({
        title: c.title.replace(/…$/, ''),
        keys: c.sequences.map((_, i) => catalog.keys({ ...c, sequences: [c.sequences[i]!] }, mac)),
      }));
    return { title: GROUP_TITLES[group], lines: [...lines, ...(more[group] ?? [])] };
  }).filter((g) => g.lines.length > 0);
}

/** What "Press a shortcut" shows for one key press: the keys as pressed, and the command they run, if any. */
export interface PressedKey {
  readonly keys: string;
  /** The command's title as the list shows it, or null when the key runs no command. */
  readonly title: string | null;
}

export function describePress(catalog: CommandCatalog, e: ShortcutEvent, mac: boolean): PressedKey {
  const command = catalog.commandFor(e, mac);
  return {
    keys: formatShortcut(pressedShortcut(e, mac), mac),
    title: command ? command.title.replace(/…$/, '') : null,
  };
}
