import type { ComponentChildren } from 'preact';
import { useId, useLayoutEffect, useRef, useState } from 'preact/hooks';
import { isComposingKey, isSubmitKey, isUndoKey } from '../commands/shortcut.ts';
import { trapTab } from './focusTrap.ts';

/**
 * The one modal dialog: labelled by its title, Escape and a click on the backdrop close it, ⌘Enter (Ctrl+Enter)
 * submits it from any field (or, with no onSubmit, clicks its primary button: Done, Restore, Allow…), Tab stays inside it, focus moves in when it opens and goes back where it was when it closes.
 */
export function Dialog(props: {
  readonly title: string;
  readonly onClose: () => void;
  readonly class?: string;
  readonly children: ComponentChildren;
  readonly actions?: ComponentChildren;
  readonly onSubmit?: () => void;
}) {
  const ref = useRef<HTMLFormElement>(null);
  const titleId = useId();
  // Taken while rendering: the body's own effects run first and may already have moved focus inside.
  const [previous] = useState(() => document.activeElement as HTMLElement | null);
  // Before the browser paints, so keys typed right after the dialog opens reach it.
  useLayoutEffect(() => {
    const root = ref.current;
    const first =
      root?.querySelector<HTMLElement>('[data-autofocus]') ??
      root?.querySelector<HTMLElement>('input, select, textarea, button');
    if (!root?.contains(document.activeElement)) first?.focus();
    return () => {
      if (previous?.isConnected && previous !== document.body) previous.focus();
    };
  }, []);
  return (
    <div
      class="ab-backdrop"
      onPointerDown={(e) => {
        if (e.target === e.currentTarget) props.onClose();
      }}
    >
      {/* Keys are handled on the whole box (focusable, so a click on empty space keeps focus in it). */}
      <div
        class={`ab-dialog ${props.class ?? ''}`}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        tabIndex={-1}
        onKeyDown={(e) => {
          if (isComposingKey(e)) return;
          if (e.key === 'Escape') {
            e.preventDefault();
            e.stopPropagation();
            props.onClose();
          } else if (isSubmitKey(e)) {
            e.preventDefault();
            e.stopPropagation();
            if (props.onSubmit) ref.current?.requestSubmit();
            else primaryButton(ref.current)?.click();
          } else if (isUndoKey(e) && !keepsOwnUndo(e.target)) {
            // The browser's own undo would take back typing in a field behind the dialog, and move the keyboard
            // there. A text field in the dialog keeps its undo.
            e.preventDefault();
            e.stopPropagation();
          } else if (ref.current) {
            trapTab(ref.current, e);
          }
        }}
      >
        <form
          ref={ref}
          autocomplete="off"
          onSubmit={(e) => {
            e.preventDefault();
            props.onSubmit?.();
          }}
        >
          <h2 id={titleId}>{props.title}</h2>
          <div class="ab-dialog-body" data-testid="dialog-body">
            {props.children}
          </div>
          {props.actions && <div class="ab-dialog-actions">{props.actions}</div>}
        </form>
      </div>
    </div>
  );
}

/** The dialog's primary action, as a click would run it; none when it is missing or disabled. */
function primaryButton(form: HTMLFormElement | null): HTMLButtonElement | null {
  const button = form?.querySelector<HTMLButtonElement>('.ab-dialog-actions .ab-button-primary');
  return button && !button.disabled ? button : null;
}

/** Input types that hold typed text, so ⌘Z in them undoes typing. A radio or checkbox has none. */
const TEXT_INPUTS = new Set(['text', 'search', 'email', 'url', 'tel', 'password', 'number']);

function keepsOwnUndo(target: EventTarget | null): boolean {
  if (target instanceof HTMLTextAreaElement) return true;
  if (target instanceof HTMLInputElement) return TEXT_INPUTS.has(target.type);
  return target instanceof HTMLElement && target.isContentEditable;
}
