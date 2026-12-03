/**
 * Terminal layout persistence and the restore plan (phase B8.2).
 *
 * What is persisted is deliberately small and bounded: the tab identity facts (kind, label, cwd,
 * launch argv, the agent/app preset) and a **raw output tail** for plain shells and TUI apps. The
 * rules are the old `desktop.json` record's, restated honestly:
 *
 * - at most **256 KiB per tab** and **1 MiB across all tabs** (an equal share above four tabs);
 * - the tail is trimmed to a line start, never mid-line, and never splits a UTF-16 surrogate pair;
 * - **agent tabs are never persisted** (the transcript belongs to the agent) and an **alternate
 *   screen** session's buffer is skipped (its bytes are not the shell's history);
 * - a record replayed after the daemon lost its sessions says **the processes are gone** — a
 *   restored tail is history above a fresh prompt, not a live process.
 *
 * The record is stored by the shell (webview storage here; the file format is versioned so a
 * desktop-file store can replace the adapter without touching the rules).
 */

import type { TerminalKind } from "./session";

/** The maximum raw tail kept for one tab. */
export const TAIL_LIMIT_PER_TAB = 256 * 1024;
/** The maximum raw tail kept across every tab. */
export const TAIL_LIMIT_TOTAL = 1024 * 1024;
/** The persisted record version. */
export const LAYOUT_VERSION = 1;

/** The wording a restore prompt uses when the daemon no longer holds the session. */
export const PROCESSES_GONE_BANNER =
  "The processes are gone: the terminal daemon no longer holds these sessions. A restored tail is the earlier output above a fresh prompt.";

/** The honesty note for an alternate-screen buffer that was not persisted. */
export const ALT_SCREEN_SKIP_NOTE =
  "An alternate-screen program's buffer is not persisted: raw bytes would not replay as the screen it drew.";

/** The honesty note for an agent tab. */
export const AGENT_SKIP_NOTE =
  "An agent tab's scrollback is never persisted: the transcript belongs to the agent.";

/** One persisted tab's identity and bounded tail. */
export interface PersistedTermTab {
  tabId: string;
  sessionId: string;
  label: string;
  kind: TerminalKind;
  preset?: string | undefined;
  cwd?: string | undefined;
  command?: string | undefined;
  /** The verbatim argv the tab was launched with (`exec-argv-v1`), preserved for a relaunch. */
  argv?: string[] | undefined;
  /** The raw output tail (empty when the tab was skipped). */
  tail: string;
  /** Why the tail is empty, when it was skipped. */
  tailSkip?: "agent-tab" | "alt-screen" | "no-output" | undefined;
  /** The saved scrollback viewport offset (display-only). */
  scrollOffset?: number | undefined;
}

/** The persisted layout document. */
export interface PersistedLayout {
  version: typeof LAYOUT_VERSION;
  tabs: PersistedTermTab[];
  activeTabId?: string | undefined;
  updatedAt: string;
}

/** What the shell knows about one open tab when it saves. */
export interface LayoutTabInput {
  tabId: string;
  sessionId: string;
  label: string;
  kind: TerminalKind;
  preset?: string | undefined;
  cwd?: string | undefined;
  command?: string | undefined;
  /** The verbatim argv the tab launches (preserved into the restore record). */
  argv?: string[] | undefined;
  /** The captured raw output (agent tabs' input is ignored by the rules). */
  rawTail: string;
  /** Whether the session has used the alternate screen. */
  altScreenSeen: boolean;
  scrollOffset?: number | undefined;
}

/**
 * Cut a raw tail to a byte budget at a line boundary. Cutting at a line start keeps the replay
 * readable and avoids starting mid-escape-sequence where convenient; when no line break exists the
 * cut still happens (bounded beats pretty) at a UTF-16 boundary so no surrogate pair is split.
 */
export function cutTail(raw: string, limitChars: number): string {
  if (raw.length <= limitChars) return raw;
  let start = raw.length - limitChars;
  const newline = raw.indexOf("\n", start);
  if (newline !== -1 && newline < raw.length - 1) {
    start = newline + 1;
  }
  // Do not start on a low surrogate (a cut mid-pair would render one replacement character).
  const code = raw.charCodeAt(start);
  if (code >= 0xdc00 && code <= 0xdfff) start += 1;
  return raw.slice(start);
}

/** The per-tab budget: 256 KiB per tab, shared equally above four tabs (total 1 MiB). */
export function tailBudget(tabCount: number): number {
  if (tabCount <= 0) return TAIL_LIMIT_PER_TAB;
  const share = Math.floor(TAIL_LIMIT_TOTAL / Math.max(1, tabCount));
  return Math.min(TAIL_LIMIT_PER_TAB, share);
}

/**
 * Build the persisted layout from the open tabs.
 *
 * Agent tabs and alternate-screen sessions keep their identity (kind/label/cwd/argv) but not their
 * tail, and say why; this is exactly what the restore prompt shows. `now` is injected so the test
 * does not depend on the clock.
 */
export function captureLayout(
  tabs: readonly LayoutTabInput[],
  now: Date = new Date(),
  activeTabId?: string | undefined,
): PersistedLayout {
  const budget = tailBudget(tabs.length);
  const persisted: PersistedTermTab[] = tabs.map((tab) => {
    const identity = {
      tabId: tab.tabId,
      sessionId: tab.sessionId,
      label: tab.label,
      kind: tab.kind,
      ...(tab.preset === undefined ? {} : { preset: tab.preset }),
      ...(tab.cwd === undefined ? {} : { cwd: tab.cwd }),
      ...(tab.command === undefined ? {} : { command: tab.command }),
      ...(tab.argv === undefined ? {} : { argv: [...tab.argv] }),
    };
    if (tab.kind === "agent") {
      return { ...identity, tail: "", tailSkip: "agent-tab" as const };
    }
    if (tab.altScreenSeen) {
      return { ...identity, tail: "", tailSkip: "alt-screen" as const };
    }
    if (tab.rawTail.length === 0) {
      return { ...identity, tail: "", tailSkip: "no-output" as const };
    }
    return {
      ...identity,
      tail: cutTail(tab.rawTail, budget),
      ...(tab.scrollOffset === undefined ? {} : { scrollOffset: tab.scrollOffset }),
    };
  });
  return {
    version: LAYOUT_VERSION,
    tabs: persisted,
    ...(activeTabId === undefined ? {} : { activeTabId }),
    updatedAt: now.toISOString(),
  };
}

/** Parse a persisted record; a malformed or unknown-version record is `null` (never guessed). */
export function parseLayout(text: string | null | undefined): PersistedLayout | null {
  if (text === null || text === undefined || text === "") return null;
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return null;
  }
  if (typeof value !== "object" || value === null) return null;
  const record = value as Partial<PersistedLayout>;
  if (record.version !== LAYOUT_VERSION || !Array.isArray(record.tabs)) return null;
  const tabs: PersistedTermTab[] = [];
  for (const row of record.tabs) {
    if (typeof row !== "object" || row === null) return null;
    const tab = row as Partial<PersistedTermTab>;
    if (
      typeof tab.tabId !== "string" ||
      typeof tab.sessionId !== "string" ||
      typeof tab.label !== "string" ||
      (tab.kind !== "shell" && tab.kind !== "agent" && tab.kind !== "app") ||
      typeof tab.tail !== "string" ||
      tab.tail.length > TAIL_LIMIT_PER_TAB
    ) {
      return null;
    }
    tabs.push({
      tabId: tab.tabId,
      sessionId: tab.sessionId,
      label: tab.label,
      kind: tab.kind,
      ...(typeof tab.preset === "string" ? { preset: tab.preset } : {}),
      ...(typeof tab.cwd === "string" ? { cwd: tab.cwd } : {}),
      ...(typeof tab.command === "string" ? { command: tab.command } : {}),
      ...(Array.isArray(tab.argv) &&
      tab.argv.length <= 64 &&
      tab.argv.every((value) => typeof value === "string" && value.length <= 4096)
        ? { argv: tab.argv as string[] }
        : {}),
      tail: tab.tail,
      ...(tab.tailSkip === "agent-tab" ||
      tab.tailSkip === "alt-screen" ||
      tab.tailSkip === "no-output"
        ? { tailSkip: tab.tailSkip }
        : {}),
      ...(typeof tab.scrollOffset === "number" ? { scrollOffset: tab.scrollOffset } : {}),
    });
  }
  return {
    version: LAYOUT_VERSION,
    tabs,
    ...(typeof record.activeTabId === "string" ? { activeTabId: record.activeTabId } : {}),
    updatedAt: typeof record.updatedAt === "string" ? record.updatedAt : "",
  };
}

/** Serialize the layout for storage (compact; the tail dominates the size). */
export function serializeLayout(layout: PersistedLayout): string {
  return JSON.stringify(layout);
}

/** What the restore prompt offers for one persisted tab. */
export type RestoreAction = "reattach" | "reopen" | "resume" | "relaunch" | "skip";

/** The daemon's facts for one session, as the restore match sees them. */
export interface RestoreSessionFacts {
  sessionId: string;
  isAlive: boolean;
  exitCode?: number | undefined;
  cwd?: string | undefined;
  commandLine: string;
}

/** One row of the "Restore terminals?" prompt. */
export interface RestoreRow {
  tabId: string;
  sessionId: string;
  label: string;
  kind: TerminalKind;
  action: RestoreAction;
  /** The one sentence explaining the action, in the prompt's own words. */
  reason: string;
  /** The verbatim argv the tab was launched with, when the record carried one. */
  argv?: string[] | undefined;
  /** True when the daemon still holds the session (live → Reattach, exited → Open last output). */
  daemonKnown: boolean;
  live: boolean;
  /** The raw tail to replay above a fresh prompt (empty when nothing is replayed). */
  tail: string;
  /** Why the tail is empty, when it is. */
  tailSkip?: PersistedTermTab["tailSkip"] | undefined;
}

/**
 * Match the persisted layout against the daemon's sessions and produce the prompt rows.
 *
 * The match rule is the documented one: by the stored daemon session id first (exact, survives a
 * changed cwd/argv). A matched live session is a **reattach** (no relaunch); a matched exited one
 * reopens with its last output and exit code; an unmatched plain shell reopens fresh with the
 * replayed tail; an unmatched agent offers Resume only when the CLI documents it, otherwise
 * Relaunch; an unmatched app relaunches. Nothing is ever started automatically, so the prompt can
 * always be dismissed with **Not now**.
 */
export function restorePlan(
  layout: PersistedLayout,
  daemonSessions: readonly RestoreSessionFacts[] = [],
): RestoreRow[] {
  const claimed = new Set<string>();
  const rows: RestoreRow[] = [];
  for (const tab of layout.tabs) {
    const match = daemonSessions.find(
      (session) => session.sessionId === tab.sessionId && !claimed.has(session.sessionId),
    );
    if (match !== undefined) {
      claimed.add(match.sessionId);
    }
    const base = {
      tabId: tab.tabId,
      sessionId: tab.sessionId,
      label: tab.label,
      kind: tab.kind,
      tail: tab.tail,
      ...(tab.argv === undefined ? {} : { argv: [...tab.argv] }),
      ...(tab.tailSkip === undefined ? {} : { tailSkip: tab.tailSkip }),
    };
    if (match !== undefined && match.isAlive) {
      rows.push({
        ...base,
        action: "reattach",
        reason: "still running — reattach",
        daemonKnown: true,
        live: true,
      });
      continue;
    }
    if (match !== undefined) {
      rows.push({
        ...base,
        action: "reopen",
        reason: `exited while the app was away (exit code ${match.exitCode ?? "unknown"}); reopen with its last output`,
        daemonKnown: true,
        live: false,
      });
      continue;
    }
    if (tab.kind === "agent") {
      const resume = resumeOffered(tab.preset);
      rows.push({
        ...base,
        action: resume ? "resume" : "relaunch",
        reason: resume
          ? "the CLI documents a resume path; the transcript belongs to the agent"
          : "this CLI documents no resume flag; Relaunch starts a fresh session",
        daemonKnown: false,
        live: false,
      });
      continue;
    }
    if (tab.kind === "app") {
      rows.push({
        ...base,
        action: "relaunch",
        reason:
          tab.tailSkip === "alt-screen"
            ? "relaunch; the alternate-screen buffer was not persisted"
            : "relaunch; the saved output tail replays above a fresh prompt",
        daemonKnown: false,
        live: false,
      });
      continue;
    }
    rows.push({
      ...base,
      action: "reopen",
      reason:
        tab.tail.length > 0
          ? "reopen with the saved output tail above a fresh prompt"
          : "reopen a fresh shell (no output was saved)",
      daemonKnown: false,
      live: false,
    });
  }
  return rows;
}

/** The resume rule shared with the launcher (kept here so restore never invents a flag). */
function resumeOffered(preset: string | undefined): boolean {
  return preset === "claude" || preset === "codex" || preset === "opencode";
}

/** The announcement after a restore choice: what was restored and what was not. */
export function restoreSummary(rows: readonly RestoreRow[]): string {
  const restored = rows.filter((row) => row.action !== "skip").length;
  const skipped = rows.length - restored;
  const gone = rows.some((row) => !row.daemonKnown && row.action !== "skip");
  const parts = [`Restored ${restored} terminal${restored === 1 ? "" : "s"}`];
  if (skipped > 0) parts.push(`${skipped} skipped`);
  if (gone) parts.push(PROCESSES_GONE_BANNER);
  return `${parts.join(" · ")}.`;
}
