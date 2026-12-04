/**
 * The fallback model seam (durable journal + heuristic attention + Promote).
 *
 * These are the rules the dock relies on, tested without a DOM: the heuristic is always labelled,
 * it never overrides a certain exited/done status, a journal is always read-only history, and a
 * Reopen preserves the recorded argv/cwd/env verbatim.
 */
import { describe, expect, it } from "vitest";

import type {
  FallbackAttentionFact,
  FallbackJournalRow,
  TerminalFallbackState,
} from "../../api/transport";
import {
  attentionLine,
  attentionPattern,
  attentionReasonLabel,
  attentionStatus,
  fallbackAttention,
  fallbackRestoreRows,
  journalLabel,
  journalPolicyLine,
  journalStateWord,
  liveFallbackSessions,
  reopenLaunch,
  restorableJournals,
} from "../fallback";
import { statusWordWithSource, unfocusedNotice, type TerminalTabModel } from "../session";

const BLOCKED: FallbackAttentionFact = {
  heuristic: "codedon-fallback-attention/1",
  certainty: "heuristic",
  reason: "blocked-prompt",
  pattern: "Continue? [y/N]",
  atMs: 1_700_000_000_500,
};

function journal(overrides: Partial<FallbackJournalRow> = {}): FallbackJournalRow {
  return {
    sessionId: "term-01ARZ3NDEKTSV4RRFFQ69G5FAV",
    incarnationId: "inc-1",
    commandLine: "claude --resume",
    argv: ["C:/bin/claude.cmd", "--resume"],
    command: null,
    cwd: "C:/work/proj",
    env: { CODEDON_MARKER: "value" },
    workspace: "ws-1",
    cols: 120,
    rows: 30,
    startedAtMs: 1_700_000_000_000,
    endedAtMs: 1_700_000_010_000,
    exitCode: 7,
    state: "exited",
    successorSessionId: null,
    journalBytes: 2048,
    journalTruncated: false,
    attention: null,
    processGone: true,
    readOnly: true,
    journalDir: "C:/data/terminal/fallback/term-01ARZ3NDEKTSV4RRFFQ69G5FAV",
    ...overrides,
  };
}

function state(overrides: Partial<TerminalFallbackState> = {}): TerminalFallbackState {
  return {
    instanceId: "app-1",
    journalRoot: "C:/Users/dev/AppData/Local/dev.codedon.desktop/terminal",
    journalMaxBytes: 1024 * 1024,
    fsyncIntervalMs: 250,
    journalLimit: 64,
    journalError: null,
    attentionHeuristic: "codedon-fallback-attention/1",
    attentionQuietMs: 400,
    sessions: [
      {
        sessionId: "term-live",
        isAlive: true,
        state: "running",
        pid: 42,
        commandLine: "claude",
        cwd: "C:/work/proj",
        command: null,
        argv: ["claude"],
        env: null,
        workspace: null,
        exitCode: null,
        attention: BLOCKED,
        journalDir: "C:/data/terminal/fallback/term-live",
        journalBytes: 128,
        journalTotalBytes: 128,
        journalTruncated: false,
      },
    ],
    restorable: [journal()],
    ...overrides,
  };
}

function tab(overrides: Partial<TerminalTabModel> = {}): TerminalTabModel {
  return {
    tabId: "a1",
    sessionId: "term-live",
    label: "Claude Code",
    kind: "agent",
    status: "attention",
    statusSource: "heuristic",
    ...overrides,
  };
}

describe("the documented attention heuristic is always labelled", () => {
  it("labels every reason and quotes a bounded pattern", () => {
    expect(attentionReasonLabel("blocked-prompt")).toBe("blocked prompt");
    expect(attentionReasonLabel("nonzero-exit")).toBe("non-zero exit");
    expect(attentionReasonLabel("something-new")).toBe("something-new");
    expect(attentionLine(BLOCKED)).toBe(
      'needs you (heuristic): blocked prompt — "Continue? [y/N]"',
    );
    expect(attentionPattern({ ...BLOCKED, pattern: "x".repeat(200) })).toHaveLength(80);
  });

  it("paints a heuristic tab as `needs you (heuristic)`, never as a declared word", () => {
    expect(statusWordWithSource("attention", "heuristic")).toBe("needs you (heuristic)");
    expect(statusWordWithSource("attention", "declared")).toBe("needs you");
    expect(statusWordWithSource("waiting", "derived")).toBe("waiting");
    const notice = unfocusedNotice(tab(), "shell-tab");
    expect(notice?.line).toBe("Claude Code: needs you (heuristic)");
    // The dedupe key is the same shape as a declared raise: one notice per tab/status, no storm.
    expect(notice?.key).toBe("a1:attention");
  });

  it("raises a live tab to attention but never overrides a certain exited/done status", () => {
    expect(attentionStatus({ status: "starting", source: "derived" }, BLOCKED)).toEqual({
      status: "attention",
      source: "heuristic",
    });
    expect(attentionStatus({ status: "exited", source: "derived" }, BLOCKED)).toEqual({
      status: "exited",
      source: "derived",
    });
    expect(attentionStatus({ status: "done", source: "declared" }, BLOCKED)).toEqual({
      status: "done",
      source: "declared",
    });
    expect(attentionStatus({ status: "waiting", source: "derived" }, null)).toEqual({
      status: "waiting",
      source: "derived",
    });
  });

  it("reads the fact for exactly the session it belongs to", () => {
    expect(fallbackAttention(state(), "term-live")).toEqual(BLOCKED);
    expect(fallbackAttention(state(), "term-unknown")).toBeNull();
    expect(fallbackAttention(null, "term-live")).toBeNull();
  });
});

describe("fallback journals are read-only history, never a reattach", () => {
  it("offers every journal with processGone/readOnly true and its state word", () => {
    const rows = fallbackRestoreRows(state());
    expect(rows).toHaveLength(1);
    expect(rows[0]?.processGone).toBe(true);
    expect(rows[0]?.readOnly).toBe(true);
    expect(rows[0]?.label).toBe("C:/bin/claude.cmd · proj");
    expect(rows[0]?.detail).toContain("process is gone · read-only scrollback");
    expect(rows[0]?.detail).toContain("exited");
    expect(rows[0]?.detail).toContain("exit 7");
  });

  it("carries a recorded heuristic flag into the history row, labelled", () => {
    const rows = fallbackRestoreRows(state({ restorable: [journal({ attention: BLOCKED })] }));
    expect(rows[0]?.detail).toContain("needs you (heuristic)");
  });

  it("reports a dropped journal head and a running record honestly", () => {
    expect(journalStateWord("running")).toContain("process gone");
    expect(journalStateWord("promoted")).toBe("relaunched in daemon");
    expect(journalStateWord("closed")).toBe("closed");
    const rows = fallbackRestoreRows(
      state({ restorable: [journal({ journalTruncated: true, state: "killed" })] }),
    );
    expect(rows[0]?.detail).toContain("journal head dropped at the 1 MiB bound");
    expect(rows[0]?.detail).toContain("killed");
  });

  it("Reopen preserves the recorded argv/cwd/env verbatim (or the legacy command)", () => {
    expect(reopenLaunch(journal())).toEqual({
      argv: ["C:/bin/claude.cmd", "--resume"],
      cwd: "C:/work/proj",
      env: { CODEDON_MARKER: "value" },
    });
    expect(reopenLaunch(journal({ argv: null, command: "pwsh -NoLogo", env: null }))).toEqual({
      command: "pwsh -NoLogo",
      cwd: "C:/work/proj",
    });
    // A shell row with no argv and no command has no invented launch.
    expect(reopenLaunch(journal({ argv: null, command: null, cwd: null, env: null }))).toEqual({});
  });

  it("labels journals without a folder or command as `terminal`, never a guess", () => {
    expect(
      journalLabel(journal({ argv: null, command: null, commandLine: "bash", cwd: null })),
    ).toBe("bash");
    expect(journalLabel(journal({ argv: null, command: null, commandLine: "", cwd: null }))).toBe(
      "terminal",
    );
  });
});

describe("the fallback state helpers", () => {
  it("lists only live fallback sessions and the journal policy", () => {
    expect(liveFallbackSessions(state()).map((session) => session.sessionId)).toEqual([
      "term-live",
    ]);
    expect(liveFallbackSessions(null)).toEqual([]);
    expect(restorableJournals(state())).toHaveLength(1);
    expect(restorableJournals(null)).toEqual([]);
    expect(journalPolicyLine(state())).toBe(
      "fallback journal: C:/Users/dev/AppData/Local/dev.codedon.desktop/terminal · last 1 MiB per session · fsync ≤ 250 ms",
    );
    expect(journalPolicyLine(state({ journalError: "permission denied" }))).toBe(
      "fallback journal: unavailable (permission denied)",
    );
  });
});
