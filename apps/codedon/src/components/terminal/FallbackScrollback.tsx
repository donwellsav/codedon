/**
 * The read-only fallback scrollback pane.
 *
 * A fallback PTY's journal is persisted so the output survives an app restart — but the **process**
 * does not. This pane renders that journal as plain text with an explicit "process is gone" banner,
 * and offers Reopen, which starts a **fresh** session with the journal's argv/cwd/env. It never
 * attaches, never accepts input, and never pretends to be a live terminal.
 */
import { Button } from "react-aria-components";

import type { FallbackJournalRow } from "../../lib/api/transport";
import { journalStateWord } from "../../lib/terminal/fallback";

export interface FallbackScrollbackProps {
  journal: FallbackJournalRow;
  /** The shell's sanitized plain-text tail (terminal control sequences already stripped). */
  text: string;
  /** The shell's honest note for this journal. */
  note: string;
  /** True when the journal's head was dropped at the shell's bound. */
  truncated: boolean;
  label: string;
  onReopen: () => void;
}

/** One read-only restored fallback session. */
export function FallbackScrollback(props: FallbackScrollbackProps): React.JSX.Element {
  const { journal, text, note, truncated, label, onReopen } = props;
  return (
    <div
      className="cd-terminal-scrollback"
      role="group"
      aria-label={`${label} — read-only journal`}
    >
      <div className="cd-terminal-scrollback-banner" role="status">
        <p>
          <strong>The process is gone.</strong> This is the persisted journal of a fallback
          terminal, shown as <strong>read-only scrollback</strong>. Nothing was reattached and
          nothing here is live.
        </p>
        <p className="cd-muted">
          {note} · {journalStateWord(journal.state)}
          {journal.endedAtMs === null || journal.endedAtMs === undefined
            ? ""
            : ` · ended ${new Date(journal.endedAtMs).toISOString()}`}
          {truncated ? " · the journal head was dropped at the 1 MiB bound" : ""}
        </p>
        <Button
          className="cd-button"
          onPress={onReopen}
          aria-label={`Reopen ${label} as a fresh session with the same argv, cwd and environment`}
        >
          Reopen
        </Button>
      </div>
      <pre className="cd-terminal-scrollback-text" aria-label="Read-only journal scrollback">
        {text.length === 0 ? "(the journal kept no output)" : text}
      </pre>
    </div>
  );
}
