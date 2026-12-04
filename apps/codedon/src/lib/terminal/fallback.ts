/**
 * The in-process fallback's model seam (durable journal + heuristic attention + Promote).
 *
 * The shell commands in `lib/api/transport.ts` return the facts; this module is the **pure** rule set
 * the dock and the Vitest suite share. Three honesty rules are encoded here rather than in the
 * component:
 *
 * 1. A heuristic attention fact is a **guess**, so a tab it marks is `attention` with
 *    `source: "heuristic"` and the UI paints `needs you (heuristic)`. It never overrides a certain
 *    state: an exited/done session keeps its real status.
 * 2. A journal read from disk is **read-only history**. Every restore row carries
 *    `processGone: true` and `readOnly: true`; Reopen starts a fresh session from the recorded
 *    argv/cwd/env — it never claims a reattach.
 * 3. Promote is a **new session**: the shell creates the daemon session first and kills the fallback
 *    only after confirmation; this module only shapes the launch facts the UI preserves.
 */
import type {
  FallbackAttentionFact,
  FallbackJournalRow,
  FallbackPromotion,
  FallbackRestore,
  FallbackSessionState,
  TerminalFallbackState,
} from "../api/transport";
import type { DerivedStatus, TerminalStatus, TerminalStatusSource } from "./session";

/** The reason words the shell's documented heuristic emits (see `attention.rs`). */
const REASON_LABELS: Record<string, string> = {
  "blocked-prompt": "blocked prompt",
  question: "question",
  bell: "bell",
  "osc-notification": "OSC notification",
  "nonzero-exit": "non-zero exit",
};

/** A human label for one heuristic reason, falling back to the raw word (never invented). */
export function attentionReasonLabel(reason: string): string {
  return REASON_LABELS[reason] ?? reason;
}

/** The bounded pattern a fact quoted (never the whole output); a long one is cut for display. */
export function attentionPattern(fact: FallbackAttentionFact): string {
  // eslint-disable-next-line no-control-regex -- control characters are exactly what is stripped
  const pattern = fact.pattern.replace(/[\u0000-\u001f]/g, " ").trim();
  return pattern.length > 80 ? `${pattern.slice(0, 79)}…` : pattern;
}

/** `needs you (heuristic): blocked prompt — "Continue? [y/N]"` (the label is never omitted). */
export function attentionLine(fact: FallbackAttentionFact): string {
  const pattern = attentionPattern(fact);
  const reason = attentionReasonLabel(fact.reason);
  return pattern.length > 0
    ? `needs you (heuristic): ${reason} — "${pattern}"`
    : `needs you (heuristic): ${reason}`;
}

/** The fact the shell reports for one fallback session, if any. */
export function fallbackAttention(
  state: TerminalFallbackState | null,
  sessionId: string,
): FallbackAttentionFact | null {
  if (state === null) return null;
  const session = state.sessions.find((candidate) => candidate.sessionId === sessionId);
  return session?.attention ?? null;
}

/**
 * Merge a heuristic fact into a derived status.
 *
 * The fact can turn a live/starting/waiting tab into `attention`/`heuristic`. It can **not** turn an
 * exited or done status into attention: a process that ended is a certain fact, and the tab must keep
 * saying `exited`/`done` (the fallback history reports the heuristic exit reason separately).
 */
export function attentionStatus(
  derived: DerivedStatus,
  fact: FallbackAttentionFact | null,
): DerivedStatus {
  if (fact === null) return derived;
  if (derived.status === "exited" || derived.status === "done") return derived;
  return { status: "attention", source: "heuristic" };
}

/** The live fallback sessions the mixed (daemon + fallback) banner lists. */
export function liveFallbackSessions(state: TerminalFallbackState | null): FallbackSessionState[] {
  if (state === null) return [];
  return state.sessions.filter((session) => session.isAlive);
}

/** How many fallback journals are offered for read-only restore. */
export function restorableJournals(state: TerminalFallbackState | null): FallbackJournalRow[] {
  return state?.restorable ?? [];
}

/** One restore-offer row: the journal's identity plus the honest "process is gone" detail. */
export interface FallbackRestoreRow {
  sessionId: string;
  label: string;
  detail: string;
  /** Always true: the process that wrote the journal is gone. */
  processGone: true;
  /** Always true: the offer is scrollback, not a reattach. */
  readOnly: true;
  /** The heuristic attention the journal recorded, when one was recorded (labelled heuristic). */
  attention: FallbackAttentionFact | null;
}

/** The label for a journal row (the recorded command line, else the kind, never invented). */
export function journalLabel(row: FallbackJournalRow): string {
  const command = row.argv?.[0] ?? row.commandLine.trim().split(/\s+/)[0] ?? "";
  const folder =
    row.cwd
      ?.replace(/[\\/]+$/, "")
      .split(/[\\/]/)
      .pop() ?? "";
  if (command !== "" && folder !== "") return `${command} · ${folder}`;
  if (command !== "") return command;
  return "terminal";
}

/** The state word a journal row paints (`exited`, `closed`, `promoted`, …), never a live claim. */
export function journalStateWord(state: string): string {
  switch (state) {
    case "running":
      return "process gone (journal was running)";
    case "exited":
      return "exited";
    case "closed":
      return "closed";
    case "killed":
      return "killed";
    case "promoted":
      return "relaunched in daemon";
    case "app-exit":
      return "ended with the app";
    case "failed":
      return "failed to start";
    default:
      return state;
  }
}

/** Build the read-only restore offer from the shell's state. */
export function fallbackRestoreRows(state: TerminalFallbackState | null): FallbackRestoreRow[] {
  return restorableJournals(state).map((row) => {
    const attention = row.attention ?? null;
    const details = [
      "process is gone · read-only scrollback",
      journalStateWord(row.state),
      row.exitCode === null || row.exitCode === undefined ? null : `exit ${row.exitCode}`,
      row.journalTruncated ? "journal head dropped at the 1 MiB bound" : null,
      attention === null ? null : attentionLine(attention),
    ].filter((part): part is string => part !== null);
    return {
      sessionId: row.sessionId,
      label: journalLabel(row),
      detail: details.join(" · "),
      processGone: true,
      readOnly: true,
      attention,
    };
  });
}

/**
 * The launch a Reopen must preserve: the journal's argv/cwd/env (or the legacy shell command form).
 * Nothing is re-split or re-quoted here — the array is the request.
 */
export function reopenLaunch(row: FallbackJournalRow): {
  argv?: string[];
  command?: string;
  cwd?: string;
  env?: Record<string, string>;
} {
  return {
    ...(row.argv !== null && row.argv !== undefined && row.argv.length > 0
      ? { argv: [...row.argv] }
      : row.command !== null && row.command !== undefined && row.command.length > 0
        ? { command: row.command }
        : {}),
    ...(row.cwd === null || row.cwd === undefined ? {} : { cwd: row.cwd }),
    ...(row.env === null || row.env === undefined ? {} : { env: { ...row.env } }),
  };
}

/** The honest one-line journal policy the fallback banner prints (the bounds are the shell's). */
export function journalPolicyLine(state: TerminalFallbackState | null): string {
  if (state === null) return "fallback journal: connecting…";
  const megabytes = Math.round(state.journalMaxBytes / (1024 * 1024));
  const root = state.journalRoot;
  if (state.journalError !== null && state.journalError !== undefined) {
    return `fallback journal: unavailable (${state.journalError})`;
  }
  return `fallback journal: ${root} · last ${megabytes} MiB per session · fsync ≤ ${state.fsyncIntervalMs} ms`;
}

/** The one-line summary of a successful Promote (the shell's line is the fact; this is the label). */
export function promotionLine(promotion: FallbackPromotion): string {
  return promotion.line;
}

/**
 * The read-only scrollback text a restore returned: the shell already stripped terminal control
 * sequences, so it is written as plain text (never as terminal data). The text is bounded by the
 * shell's journal bound; this helper only keeps a display-safe prefix decision explicit.
 */
export function restoreText(restore: FallbackRestore): string {
  return restore.text;
}

/** The status word + source a tab paints for its current state (the label is never dropped). */
export function statusSourceLabel(source: TerminalStatusSource): string {
  return source;
}

/** True when a status is the documented heuristic (so the UI must label it). */
export function isHeuristic(status: TerminalStatus, source: TerminalStatusSource): boolean {
  return status === "attention" && source === "heuristic";
}
