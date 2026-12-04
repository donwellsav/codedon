import { describe, expect, it } from "vitest";

import {
  BANNED_RECEIPT_WORDS,
  acceptedWord,
  attachmentLabel,
  contradictionSides,
  coverageLine,
  coverageShort,
  estimateLabel,
  exportFormats,
  filterChips,
  hasBannedWording,
  isDraft,
  notVerifiedRows,
  notesHeadLabel,
  reasonActionClasses,
  recheckDrifted,
  recheckLabel,
  signingLabel,
  statusOf,
  threeFacts,
  toneOf,
  workflowCitationLine,
  workflowCitations,
} from "../view";
import type { DerivedVerdictView, ReceiptDocumentView, ReceiptSummary } from "../types";

const counts = {
  all: 12,
  verified: 3,
  partial: 5,
  unverified: 2,
  contradicted: 1,
  unassessable: 1,
  draft: 0,
};

function summary(overrides: Partial<ReceiptSummary> = {}): ReceiptSummary {
  return {
    id: "rcpt_1",
    verdict: "partial",
    schema: "codedon.dev/receipt/2",
    pre_v2: false,
    intent: "fix the header split",
    claim: "the header split is fixed",
    claim_kind: "behaviour",
    created_at: "2026-12-02T11:41:42.000Z",
    sealed_at: "2026-12-02T11:41:42.000Z",
    workspace_id: "ws_1",
    workspace_name: "proj",
    commit: "d".repeat(40),
    evidence_count: 2,
    coverage: { required: 5, run: 4, passed: 3, failed: 1, not_run: 1, grade: "partial" },
    signing: { profile: "unsigned", signed: false, state: "unsigned" },
    attachment: { attached: false, ref_name: "refs/notes/receipts", state: "none" },
    matches_stored: true,
    accepted: false,
    ...overrides,
  };
}

function verdict(overrides: Partial<DerivedVerdictView> = {}): DerivedVerdictView {
  return {
    state: "partial",
    coverage: {
      required: ["test", "build", "clippy"],
      run: ["test", "build"],
      passed: ["test"],
      failed: ["build"],
      errored: [],
      not_run: [
        {
          check_id: "clippy",
          why: "the required check did not run",
          what_would_verify: "run `clippy` and bind the evidence to this artefact",
          estimate_s: 12,
        },
      ],
      grade: "partial",
      ratio: 0.33,
    },
    independence: {
      grade: "independent",
      producers: [{ role: "verifier", id: "codedon" }],
      distinct_sessions: 0,
      oracle_editable_by_producer: false,
      best_tier: "T2",
    },
    freshness: { age_s: 60, max_age_s: 3600, stale: false },
    contradictions: [
      {
        check_id: "build",
        kind: "negative",
        evidence_ids: ["ev_build"],
        detail: "check `build` has admissible negative evidence",
      },
    ],
    tally: { positive: 1, negative: 1, neither: 1, conflict: 0 },
    reasons: [
      {
        code: "independence_floor",
        severity: "capping",
        detail: "the `behaviour` claim needs a T2 oracle",
      },
      { code: "ok", severity: "info", detail: "info is not a row" },
    ],
    unverified: [
      {
        check_id: "claim",
        why: "the strongest evidence is below the T2 floor",
        what_would_verify: "run a verifier re-run (T2) over every required check",
        estimate_s: 300,
        owner: "rerun",
      },
    ],
    admissibility: {
      evaluator_locked: true,
      test_files_touched_by_producer: [],
      skips_added: false,
      flaky: [],
      inadmissible: [],
    },
    prose_used_as_evidence: false,
    computed_by: "codedon-receipt/2",
    ...overrides,
  };
}

function detail(overrides: Partial<ReceiptDocumentView> = {}, derived?: DerivedVerdictView) {
  const base: ReceiptDocumentView = {
    document: { schema: "codedon.dev/receipt/2" },
    view: {
      id: "rcpt_1",
      evidence: [
        {
          id: "ev_build",
          status: "failed",
          tool: "cargo check",
          argv: ["cargo", "check"],
          producer: { role: "verifier", id: "codedon" },
        },
      ],
      evidence_count: 1,
    },
    derived: (derived ?? verdict()) as unknown as Record<string, unknown>,
    schema: "codedon.dev/receipt/2",
    pre_v2: false,
    stored_verdict_digest: "a".repeat(64),
    derived_verdict_digest: "a".repeat(64),
    matches_stored: true,
    acceptance: {
      state: "partial",
      accepted: false,
      seal_matches: true,
      rechecked: false,
      recheck_current: false,
      blocked_by: ["verifier_unavailable"],
      detail: "the workspace has not been re-checked since this receipt was sealed",
    },
    signing: { profile: "unsigned", signed: false, state: "unsigned" },
    attachments: [],
    limitations: ["created from one settled turn"],
  };
  return { ...base, ...overrides };
}

const recheck = {
  checked_at: "2026-12-02T12:00:00.000Z",
  root_available: true,
  artifact_match: true,
  suite_match: true,
  commit_state: "present" as const,
  signature: { profile: "unsigned", signed: false, state: "unsigned" as const },
  drift: { changed: [], added: [], removed: [] },
  current: true,
  reasons: [],
};

describe("receipt status", () => {
  it("maps only exact lowercase engine states", () => {
    expect(toneOf("verified")).toBe("verified");
    expect(toneOf("VERIFIED")).toBe("unknown");
    expect(toneOf("verified ")).toBe("unknown");
    expect(toneOf("invented")).toBe("unknown");
    expect(toneOf("contradicted")).toBe("contradicted");
  });

  it("is green only for a verified derived state and never for a draft", () => {
    const verified = statusOf(summary({ verdict: "verified", accepted: true, evidence_count: 3 }));
    expect(verified.tone).toBe("verified");
    expect(verified.accepted).toBe(true);
    expect(verified.word).toBe("Verified");
    expect(verified.icon).not.toBe("");

    const draft = statusOf(summary({ evidence_count: 0, sealed_at: undefined }));
    expect(draft.tone).toBe("draft");
    expect(draft.accepted).toBe(false);
    expect(isDraft(summary({ evidence_count: 0, sealed_at: undefined }))).toBe(true);
  });

  it("does not accept a verified state without the engine gate", () => {
    const row = statusOf(summary({ verdict: "verified", accepted: false }));
    expect(row.tone).toBe("verified");
    expect(row.accepted).toBe(false);
  });

  it("renders an unknown state muted and raw", () => {
    const row = statusOf(summary({ verdict: "verified-ish" as never }));
    expect(row.tone).toBe("unknown");
    expect(row.word).toBe("verified-ish");
  });

  it("shows the accepted word only through the gate", () => {
    expect(acceptedWord(detail())).toBeNull();
    expect(
      acceptedWord(
        detail({
          acceptance: {
            state: "verified",
            accepted: true,
            seal_matches: true,
            rechecked: true,
            recheck_current: true,
            blocked_by: [],
            detail: "current",
          },
        }),
      ),
    ).toBe("Verified");
  });
});

describe("coverage and estimates", () => {
  it("counts with denominators and never a percentage", () => {
    const text = coverageLine({
      required: 5,
      run: 4,
      passed: 3,
      failed: 0,
      not_run: 2,
      grade: "partial",
    });
    expect(text).toContain("3/5 required checks passed");
    expect(text).not.toContain("%");
    expect(
      coverageShort({ required: 5, run: 4, passed: 3, failed: 0, not_run: 2, grade: "partial" }),
    ).toBe("3/5 passed · not run 2");
  });

  it("renders honest estimate labels", () => {
    expect(estimateLabel(40)).toBe("~40 s");
    expect(estimateLabel(12)).toBe("~12 s");
    expect(estimateLabel(120)).toBe("~2 min");
    expect(estimateLabel(4000)).toBe("~1 h");
    expect(estimateLabel(3600)).toBe("~1 h");
    expect(estimateLabel(4000)).toBe("~1 h");
    expect(estimateLabel(undefined)).toBe("unknown");
  });
});

describe("the Not-verified panel", () => {
  it("builds unverified, not-run, contradiction and reason rows", () => {
    const rows = notVerifiedRows(detail());
    expect(rows.some((row) => row.kind === "unverified")).toBe(true);
    expect(rows.some((row) => row.kind === "not_run" && row.checkId === "clippy")).toBe(true);
    expect(rows.some((row) => row.kind === "contradiction" && row.checkId === "build")).toBe(true);
    expect(rows.some((row) => row.kind === "reason" && row.checkId === "independence_floor")).toBe(
      true,
    );
    expect(rows.some((row) => row.checkId === "ok")).toBe(false);
  });

  it("sorts rows by cost-to-verify with unknown last", () => {
    const rows = notVerifiedRows(detail());
    const estimates = rows.map((row) => row.estimate);
    const known = estimates.filter((estimate) => estimate !== "unknown");
    const sorted = [...known].sort((left, right) => {
      const value = (text: string) => {
        const match = /~(\d+)\s*(s|min|h)/.exec(text);
        if (!match) return Number.MAX_SAFE_INTEGER;
        const number = Number(match[1]);
        return match[2] === "h" ? number * 3600 : match[2] === "min" ? number * 60 : number;
      };
      return value(left) - value(right);
    });
    expect(known).toEqual(sorted);
    expect(estimates.at(-1)).toBe("unknown");
  });

  it("carries why, what would verify it and an owner where the engine gave one", () => {
    const rows = notVerifiedRows(detail());
    const actionable = rows.find((row) => row.kind === "unverified");
    expect(actionable?.why).toBeTruthy();
    expect(actionable?.whatWouldVerify).toBeTruthy();
    expect(actionable?.owner).toBe("re-run");
  });

  it("shows both sides of a contradiction with producer and argv", () => {
    const sides = contradictionSides(detail());
    expect(sides).toHaveLength(1);
    expect(sides[0].checkId).toBe("build");
    expect(sides[0].evidence[0].producer).toBe("codedon");
    expect(sides[0].evidence[0].argv).toEqual(["cargo", "check"]);
  });

  it("aggregates reasons into at most three action classes", () => {
    const classes = reasonActionClasses([
      { code: "independence_floor" },
      { code: "self_attested_only" },
      { code: "stale_evidence" },
      { code: "not_run" },
      { code: "negative_evidence" },
      { code: "suite_hash_changed" },
    ]);
    expect(classes.length).toBeLessThanOrEqual(3);
    expect(classes.length).toBe(3);
    expect(classes.reduce((total, entry) => total + entry.codes.length, 0)).toBeLessThanOrEqual(6);
    expect(classes.reduce((total, entry) => total + entry.codes.length, 0)).toBeGreaterThan(0);
  });
});

describe("signing, attachment and re-check", () => {
  it("never uses the word verified for a signature", () => {
    expect(signingLabel({ profile: "unsigned", signed: false, state: "unsigned" })).toBe(
      "unsigned",
    );
    expect(
      signingLabel({
        profile: "minisign",
        signed: true,
        state: "valid",
        trusted: true,
        key_id: "abc",
      }),
    ).toBe("signature valid · key trusted");
    expect(
      signingLabel({ profile: "minisign", signed: true, state: "valid", trusted: false }),
    ).toContain("not trusted");
    expect(signingLabel({ profile: "minisign", signed: true, state: "invalid" })).not.toContain(
      "verified",
    );
  });

  it("labels attachments including stale and orphaned copies", () => {
    expect(
      attachmentLabel({ attached: false, ref_name: "refs/notes/receipts", state: "none" }),
    ).toBe("not attached");
    expect(
      attachmentLabel({
        attached: true,
        ref_name: "refs/notes/receipts",
        state: "attached",
        commit_oid: "d".repeat(40),
      }),
    ).toBe(`attached to ${"d".repeat(8)}`);
    expect(
      attachmentLabel({ attached: true, ref_name: "refs/notes/receipts", state: "stale" }),
    ).toContain("re-attach");
  });

  it("explains the notes-head signature honestly", () => {
    expect(notesHeadLabel("unsigned")).toContain("unsigned");
    expect(notesHeadLabel("unverifiable")).toContain("allowed-signers");
    expect(notesHeadLabel("valid")).toContain("signed");
  });

  it("reports the third fact separately and blocks verified on drift", () => {
    expect(recheckLabel(undefined)).toContain("not re-checked");
    expect(recheckLabel(recheck)).toContain("workspace unchanged");
    const drifted = {
      ...recheck,
      current: false,
      artifact_match: false,
      drift: { changed: ["src/lib.rs"], added: [], removed: [] },
    };
    expect(recheckDrifted(drifted)).toBe(true);
    expect(recheckLabel(drifted)).toContain("1 drifted path");
    const unavailable = { ...recheck, root_available: false, current: false };
    expect(recheckLabel(unavailable)).toContain("could not be re-read");
  });

  it("keeps the three facts as separate rows", () => {
    const facts = threeFacts(
      detail({
        acceptance: {
          state: "verified",
          accepted: true,
          seal_matches: true,
          rechecked: true,
          recheck_current: true,
          blocked_by: [],
          detail: "current",
        },
      }),
    );
    expect(facts.map((fact) => fact.label)).toEqual([
      "Recorded seal",
      "Re-derived verdict",
      "Re-checked world",
    ]);
    expect(facts.every((fact) => fact.ok)).toBe(true);
  });
});

describe("filters and copy rules", () => {
  it("builds the seven filter chips with real counts", () => {
    const chips = filterChips(counts);
    expect(chips).toHaveLength(7);
    expect(chips[0].label).toBe("All");
    expect(chips[0].count).toBe(12);
    expect(chips.find((chip) => chip.id === "partial")?.count).toBe(5);
    expect(chips.map((chip) => chip.label)).not.toContain("Confidence");
  });

  it("describes every export format with what it does not prove", () => {
    const formats = exportFormats();
    expect(formats.length).toBe(4);
    expect(formats.every((format) => format.doesNot.length > 0)).toBe(true);
    expect(formats.some((format) => format.name.includes("SVR"))).toBe(true);
    expect(formats.some((format) => format.name.includes("VSA"))).toBe(false);
  });

  it("bans confidence/probability wording", () => {
    for (const word of BANNED_RECEIPT_WORDS) {
      expect(hasBannedWording(`the receipt shows a ${word}`)).toBe(true);
    }
    expect(hasBannedWording("3/5 required checks passed")).toBe(false);
  });
});

describe("workflow step evidence citations", () => {
  const workflowRecord = {
    id: "ev_workflow_1_check",
    check_id: "check",
    kind: "test",
    status: "passed",
    tier: "T2",
    tool: "cargo test",
    argv: ["cargo", "test"],
    captured_at: "2026-12-03T12:00:00.000Z",
    required: true,
    output_truncated: false,
    producer: { role: "verifier", id: "codedon-workflow", session: "run-1" },
    detail: {
      source: "workflow",
      run: "run-1",
      workflow: "proof",
      step: "check",
      executor: "check",
      check_kind: "test",
      tier: "T2",
      tier_reason: "the codedon check runner re-ran a cargo suite",
      log_sha256: "b".repeat(64),
      result_sha256: "c".repeat(64),
      artifacts: [{ scope: "run", path: "summary.md", sha256: "d".repeat(64), bytes: 12 }],
    },
  };

  it("projects only the records whose stored detail names the workflow source", () => {
    const without = detail();
    expect(workflowCitations(without)).toEqual([]);
    const withWorkflow = detail({
      view: {
        id: "rcpt_1",
        evidence: [
          workflowRecord,
          {
            id: "ev_test",
            status: "passed",
            tool: "cargo test",
            producer: { role: "verifier", id: "codedon" },
          },
        ],
      },
    });
    const citations = workflowCitations(withWorkflow);
    expect(citations).toHaveLength(1);
    expect(citations[0]?.evidenceId).toBe("ev_workflow_1_check");
    expect(citations[0]?.step).toBe("check");
    expect(citations[0]?.tier).toBe("T2");
    expect(citations[0]?.executor).toBe("check");
    expect(citations[0]?.artifacts).toEqual([
      { path: "summary.md", sha256: "d".repeat(64), bytes: 12 },
    ]);
  });

  it("renders one bounded citation line with its digests", () => {
    const citations = workflowCitations(
      detail({ view: { id: "rcpt_1", evidence: [workflowRecord] } }),
    );
    const line = workflowCitationLine(citations[0]!);
    expect(line).toContain("check (check");
    expect(line).toContain("ev_workflow_1_check");
    expect(line).toContain("T2 passed");
    expect(line).toContain("bbbbbbbbbbbb…");
    expect(line).toContain("1 artifact digest(s)");
  });
});
