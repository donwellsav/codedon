/**
 * The inline selection toolbar: four quick actions that prepare an agent draft, plus Dismiss.
 *
 * It is a fixed-position toolbar anchored above the selection's start. The Editor owns the
 * selection state; this component is presentational and never sends a prompt itself.
 */
import type { JSX } from "react";

import { quickAskLabel, type QuickAskAction } from "../../lib/agent/quickAsk";

/** The toolbar's actions, in reading order. */
export const SELECTION_ACTIONS: readonly QuickAskAction[] = ["ask", "explain", "fix", "test"];

export interface SelectionToolbarProps {
  /** Viewport rectangle of the selection start. */
  rect: { left: number; top: number };
  /** One-based line range, for the accessible label and hint. */
  fromLine: number;
  toLine: number;
  /** Disable actions while the context hash is being computed. */
  busy: boolean;
  /** Run one action. */
  onAction: (action: QuickAskAction) => void;
  /** Close the toolbar without acting. */
  onDismiss: () => void;
}

/** A compact, keyboard-operable toolbar anchored above a selection. */
export function SelectionToolbar({
  rect,
  fromLine,
  toLine,
  busy,
  onAction,
  onDismiss,
}: SelectionToolbarProps): JSX.Element {
  const range = fromLine === toLine ? `line ${fromLine}` : `lines ${fromLine}–${toLine}`;
  // Keep the toolbar on screen even when the selection starts at the right edge.
  const left = Math.max(8, Math.min(rect.left, window.innerWidth - 360));
  const top = Math.max(8, rect.top - 44);
  return (
    <div
      className="cd-selection-toolbar"
      role="toolbar"
      aria-label={`Selection actions for ${range}`}
      style={{ left, top }}
      data-testid="selection-toolbar"
    >
      <span className="cd-selection-toolbar-range" aria-hidden="true">
        {range}
      </span>
      {SELECTION_ACTIONS.map((action) => (
        <button
          key={action}
          type="button"
          className="cd-button cd-selection-toolbar-action"
          disabled={busy}
          onClick={() => onAction(action)}
        >
          {quickAskLabel(action)}
        </button>
      ))}
      <button
        type="button"
        className="cd-icon-button"
        aria-label="Dismiss selection actions"
        title="Dismiss (Esc)"
        onClick={onDismiss}
      >
        ×
      </button>
    </div>
  );
}
