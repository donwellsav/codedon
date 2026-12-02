/**
 * Contract-shaped `/v1/receipts` fixtures for the Playwright bridge (phase B2).
 *
 * Three surfaces are captured: the list (`ide-receipts`), the verified detail
 * (`ide-receipt-detail`) and the contradicted/fail detail (`ide-receipt-fail`). The numbers are
 * chosen to exercise the honesty rules: a verified receipt that is **not** accepted until a
 * re-check is current, a contradicted receipt with both sides of a conflict, and a partial receipt
 * with actionable not-run rows.
 */

import type {
  ReceiptAttachmentsResponse,
  ReceiptCollectResponse,
  ReceiptDocumentView,
  ReceiptExportResponse,
  ReceiptKeysResponse,
  ReceiptListResponse,
  ReceiptRecheckResponse,
  ReceiptVerifyResponse,
} from "../src/lib/receipts/types";

const WORKSPACE = {
  id: "ws_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
  name: "proj",
  root: "C:/work/proj",
  engine: "rust",
};
const COMMIT = "d4e5f60718293a4b5c6d7e8f9012345678abcdef";

const coverage = (passed: number, required: number, notRun: number) => ({
  required: Array.from(
    { length: required },
    (_, index) => ["test", "build", "clippy", "fmt", "audit"][index] ?? `check${index}`,
  ),
  run: Array.from(
    { length: required - notRun },
    (_, index) => ["test", "build"][index] ?? `check${index}`,
  ),
  passed: Array.from({ length: passed }, (_, index) => ["test", "build"][index] ?? `check${index}`),
  failed: [] as string[],
  errored: [] as string[],
  not_run:
    notRun > 0
      ? [
          {
            check_id: "clippy",
            why: "the required check did not run",
            what_would_verify: "run `clippy` and bind the evidence to this artefact",
            estimate_s: 12,
          },
        ]
      : [],
  grade: passed === required ? "full" : "partial",
  ratio: required === 0 ? 0 : passed / required,
});

function baseView(id: string, overrides: Record<string, unknown>): Record<string, unknown> {
  return {
    schema: "codedon.dev/receipt/2",
    schema_version: "2.0.0",
    id,
    created_at: "2026-12-02T11:41:42.000Z",
    tool: { name: "codedon", version: "0.1.0" },
    workspace: WORKSPACE,
    subject: {
      commit: COMMIT,
      tree: "e".repeat(40),
      base_commit: "f".repeat(40),
      dirty: false,
      artifact_sha256: "a".repeat(64),
      materials: [{ path: "src/lib.rs", sha256: "1".repeat(64) }],
    },
    task: { id: "task-1", intent: "fix the header split", scope: ["src/lib.rs"] },
    claim: {
      outcome: "the header split is fixed and a regression test exists",
      kind: "behaviour",
      truth_condition: "the pinned suite passes against the artefact",
      does: ["split the header from the body"],
      does_not: ["change the public API"],
      required_checks: ["test", "build", "clippy"],
    },
    checks: [
      {
        id: "test",
        argv: ["cargo", "test", "--locked"],
        required: true,
        why: "the claimed behaviour is only verified by the pinned suite",
        what_would_verify: "run the pinned test suite against this artefact",
        estimate_s: 40,
      },
      {
        id: "clippy",
        argv: ["cargo", "clippy", "--locked"],
        required: true,
        why: "the change must not introduce lint errors",
        what_would_verify: "run clippy against this artefact",
        estimate_s: 12,
      },
    ],
    evidence: [
      {
        id: "ev_test",
        check_id: "test",
        kind: "test",
        status: "passed",
        tier: "T2",
        tool: "cargo test --locked",
        argv: ["cargo", "test", "--locked"],
        exit_code: 0,
        duration_ms: 4123,
        stdout_sha256: "b".repeat(64),
        captured_at: "2026-12-02T11:40:42.000Z",
        required: true,
        output_truncated: false,
        artifact_sha256: "a".repeat(64),
        producer: { role: "verifier", id: "codedon" },
      },
      {
        id: "ev_build",
        check_id: "build",
        kind: "build",
        status: "passed",
        tier: "T2",
        tool: "cargo check --locked",
        argv: ["cargo", "check", "--locked"],
        exit_code: 0,
        duration_ms: 2100,
        stdout_sha256: "c".repeat(64),
        captured_at: "2026-12-02T11:40:52.000Z",
        required: true,
        output_truncated: false,
        artifact_sha256: "a".repeat(64),
        producer: { role: "verifier", id: "codedon" },
      },
    ],
    baseline: {
      base_commit: "f".repeat(40),
      captured_at: "2026-12-02T11:40:00.000Z",
      captured_by: "codedon",
      suite_sha256: "5".repeat(64),
      suite_skip_markers: ["#[ignore"],
      suite_files: ["tests/header.rs"],
      artifact_sha256: "a".repeat(64),
    },
    provenance: {
      agent: { id: "claude-code-acp@0.16.2", session: "sess-1" },
      model: { provider: "anthropic", id: "claude-sonnet-4-5", config_sha256: "9".repeat(64) },
      approvals: [
        {
          action: "fs_edit: write @ src/lib.rs",
          approver: "local OS user (not an authenticated identity)",
          policy_sha256: "8".repeat(64),
          nonce: "nonce-1",
          at: "2026-12-02T11:40:50.000Z",
        },
      ],
    },
    sealed: { sealed_at: "2026-12-02T11:41:42.000Z", sealed_by: "codedon" },
    limits: { max_age_s: 3600, min_agreeing_runs: 3 },
    signing: { profile: "unsigned", status: "unsigned" },
    limitations: ["the receipt was created from one agent turn's T4 evidence"],
    links: { commit: COMMIT },
    ...overrides,
  };
}

const verifiedVerdict = {
  state: "verified",
  coverage: coverage(3, 3, 0),
  independence: {
    grade: "independent",
    oracle: "floor:T2",
    producers: [{ role: "verifier", id: "codedon" }],
    distinct_sessions: 0,
    oracle_editable_by_producer: false,
    best_tier: "T2",
  },
  freshness: {
    artifact_sha256: "a".repeat(64),
    evidence_artifact_sha256: "a".repeat(64),
    age_s: 60,
    max_age_s: 3600,
    stale: false,
  },
  contradictions: [],
  tally: { positive: 3, negative: 0, neither: 0, conflict: 0 },
  reasons: [
    {
      code: "ok",
      severity: "info",
      detail: "every required check ran and passed",
      evidence_ids: ["ev_test", "ev_build"],
    },
  ],
  unverified: [],
  admissibility: {
    evaluator_locked: true,
    suite_sha256: "5".repeat(64),
    declared_suite_sha256: "5".repeat(64),
    test_files_touched_by_producer: [],
    skips_added: false,
    flaky: [],
    inadmissible: [],
  },
  prose_used_as_evidence: false,
  computed_by: "codedon-receipt/2",
};

const partialVerdict = {
  ...verifiedVerdict,
  state: "partial",
  coverage: coverage(2, 3, 1),
  tally: { positive: 2, negative: 0, neither: 1, conflict: 0 },
  reasons: [
    {
      code: "coverage_incomplete",
      severity: "capping",
      detail: "coverage is partial (2 of 3 required checks passed)",
      evidence_ids: [],
    },
    {
      code: "not_run",
      severity: "capping",
      detail: "required checks did not run: clippy",
      evidence_ids: [],
    },
  ],
  unverified: [
    {
      check_id: "claim",
      why: "an independent check over every required check is still owed",
      what_would_verify: "run a verifier re-run (T2) over every required check",
      estimate_s: 12,
      owner: "rerun",
    },
  ],
};

const contradictedVerdict = {
  ...verifiedVerdict,
  state: "contradicted",
  coverage: {
    ...coverage(2, 3, 0),
    failed: ["build"],
    grade: "partial",
  },
  contradictions: [
    {
      check_id: "build",
      kind: "negative",
      evidence_ids: ["ev_build"],
      detail: "check `build` has admissible negative evidence",
    },
  ],
  tally: { positive: 2, negative: 1, neither: 0, conflict: 0 },
  reasons: [
    {
      code: "negative_evidence",
      severity: "blocking",
      detail: "check `build` has admissible negative evidence",
      evidence_ids: ["ev_build"],
    },
  ],
  unverified: [],
};

const failEvidence = [
  {
    id: "ev_build",
    check_id: "build",
    kind: "build",
    status: "failed",
    tier: "T2",
    tool: "cargo check --locked",
    argv: ["cargo", "check", "--locked"],
    exit_code: 101,
    duration_ms: 2400,
    stdout_sha256: "c".repeat(64),
    captured_at: "2026-12-02T11:40:52.000Z",
    required: true,
    output_truncated: false,
    artifact_sha256: "a".repeat(64),
    producer: { role: "verifier", id: "codedon" },
  },
];

const acceptanceBase = {
  state: "verified" as const,
  accepted: true,
  seal_matches: true,
  rechecked: true,
  recheck_current: true,
  blocked_by: [] as string[],
  detail: "the seal matches the derivation and the re-check is current",
};

const recheckCurrent = {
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

export const RECEIPT_VERIFIED_ID = "rcpt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6";
export const RECEIPT_PARTIAL_ID = "rcpt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f7";
export const RECEIPT_FAIL_ID = "rcpt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f8";

export const RECEIPT_LIST: ReceiptListResponse = {
  receipts: [
    {
      id: RECEIPT_VERIFIED_ID,
      verdict: "verified",
      schema: "codedon.dev/receipt/2",
      pre_v2: false,
      intent: "fix the header split",
      claim: "the header split is fixed and a regression test exists",
      claim_kind: "behaviour",
      created_at: "2026-12-02T11:41:42.000Z",
      sealed_at: "2026-12-02T11:41:42.000Z",
      workspace_id: WORKSPACE.id,
      workspace_name: WORKSPACE.name,
      commit: COMMIT,
      evidence_count: 3,
      coverage: { required: 3, run: 3, passed: 3, failed: 0, not_run: 0, grade: "full" },
      signing: {
        profile: "minisign",
        signed: true,
        key_id: "0123456789abcdef",
        state: "valid",
        trusted: true,
      },
      attachment: {
        attached: true,
        ref_name: "refs/notes/receipts",
        commit_oid: COMMIT,
        note_line_sha256: "e".repeat(64),
        attached_at: "2026-12-02T11:50:00.000Z",
        state: "attached",
      },
      recheck: { state: "current", checked_at: "2026-12-02T12:00:00.000Z", drifted_paths: 0 },
      matches_stored: true,
      accepted: true,
    },
    {
      id: RECEIPT_PARTIAL_ID,
      verdict: "partial",
      schema: "codedon.dev/receipt/2",
      pre_v2: false,
      intent: "add the header split",
      claim: "the header split is safe for empty headers",
      claim_kind: "behaviour",
      created_at: "2026-12-02T10:41:42.000Z",
      sealed_at: "2026-12-02T10:41:42.000Z",
      workspace_id: WORKSPACE.id,
      workspace_name: WORKSPACE.name,
      commit: COMMIT,
      evidence_count: 2,
      coverage: { required: 3, run: 2, passed: 2, failed: 0, not_run: 1, grade: "partial" },
      signing: { profile: "unsigned", signed: false, state: "unsigned" },
      attachment: { attached: false, ref_name: "refs/notes/receipts", state: "none" },
      matches_stored: true,
      accepted: false,
    },
    {
      id: RECEIPT_FAIL_ID,
      verdict: "contradicted",
      schema: "codedon.dev/receipt/2",
      pre_v2: false,
      intent: "refactor the header writer",
      claim: "the refactor keeps the build green",
      claim_kind: "build",
      created_at: "2026-12-02T09:41:42.000Z",
      sealed_at: "2026-12-02T09:41:42.000Z",
      workspace_id: WORKSPACE.id,
      workspace_name: WORKSPACE.name,
      commit: COMMIT,
      evidence_count: 2,
      coverage: { required: 3, run: 3, passed: 2, failed: 1, not_run: 0, grade: "partial" },
      signing: { profile: "unsigned", signed: false, state: "unsigned" },
      attachment: { attached: false, ref_name: "refs/notes/receipts", state: "none" },
      matches_stored: true,
      accepted: false,
    },
  ],
  unreadable: 1,
  counts: {
    all: 3,
    verified: 1,
    partial: 1,
    unverified: 0,
    contradicted: 1,
    unassessable: 0,
    draft: 0,
  },
};

function document(
  view: Record<string, unknown>,
  derived: Record<string, unknown>,
  acceptance: Record<string, unknown>,
  extra: Partial<ReceiptDocumentView> = {},
): ReceiptDocumentView {
  return {
    document: view,
    view,
    derived,
    schema: "codedon.dev/receipt/2",
    pre_v2: false,
    stored_verdict_digest: "a".repeat(64),
    derived_verdict_digest: "a".repeat(64),
    matches_stored: true,
    acceptance: acceptance as unknown as ReceiptDocumentView["acceptance"],
    signing: {
      profile: "minisign",
      signed: true,
      key_id: "0123456789abcdef",
      state: "valid",
      trusted: true,
    },
    attachments: [
      {
        attached: true,
        ref_name: "refs/notes/receipts",
        commit_oid: COMMIT,
        note_line_sha256: "e".repeat(64),
        attached_at: "2026-12-02T11:50:00.000Z",
        state: "attached",
      },
    ],
    limitations: ["the receipt was created from one agent turn's T4 evidence"],
    ...extra,
  };
}

export const RECEIPT_VERIFIED_DETAIL = document(
  baseView(RECEIPT_VERIFIED_ID, {}),
  verifiedVerdict,
  acceptanceBase,
);

export const RECEIPT_PARTIAL_DETAIL = document(
  baseView(RECEIPT_PARTIAL_ID, {
    claim: {
      outcome: "the header split is safe for empty headers",
      kind: "behaviour",
      truth_condition: "the pinned suite passes against the artefact",
      required_checks: ["test", "build", "clippy"],
    },
    evidence: (baseView(RECEIPT_VERIFIED_ID, {}).evidence as unknown[]).slice(0, 2),
  }),
  partialVerdict,
  {
    ...acceptanceBase,
    state: "partial",
    accepted: false,
    recheck_current: false,
    rechecked: false,
    blocked_by: ["coverage_incomplete"],
    detail: "coverage is partial; one required check did not run",
  },
);

export const RECEIPT_FAIL_DETAIL = document(
  baseView(RECEIPT_FAIL_ID, {
    claim: {
      outcome: "the refactor keeps the build green",
      kind: "build",
      truth_condition: "the pinned build passes",
      required_checks: ["test", "build", "clippy"],
    },
    evidence: failEvidence,
  }),
  contradictedVerdict,
  {
    ...acceptanceBase,
    state: "contradicted",
    accepted: false,
    seal_matches: true,
    rechecked: false,
    recheck_current: false,
    blocked_by: ["negative_evidence", "verifier_unavailable"],
    detail: "the evidence contradicts the claim; the gate is NOT accepted",
  },
  {
    signing: { profile: "unsigned", signed: false, state: "unsigned" },
    attachments: [],
  },
);

export const RECEIPT_VERIFY: ReceiptVerifyResponse = {
  state: "partial",
  matches_stored: true,
  stored_verdict_digest: "a".repeat(64),
  derived_verdict_digest: "a".repeat(64),
  signing: { profile: "unsigned", signed: false, state: "unsigned" },
  recheck: recheckCurrent,
  acceptance: {
    ...acceptanceBase,
    state: "partial",
    accepted: false,
    blocked_by: ["coverage_incomplete"],
  },
  reasons: ["coverage_incomplete", "not_run"],
};

export const RECEIPT_RECHECK: ReceiptRecheckResponse = {
  recheck: recheckCurrent,
  receipt: RECEIPT_VERIFIED_DETAIL,
};

export const RECEIPT_EXPORT: ReceiptExportResponse = {
  statement: {
    _type: "https://in-toto.io/Statement/v1",
    subject: [{ name: `receipt/${RECEIPT_VERIFIED_ID}`, digest: { sha256: "a".repeat(64) } }],
  },
  dsse: { payloadType: "application/vnd.in-toto+json", payload: "eyJfdHlwZSI6", signatures: [] },
  svr: {
    _type: "https://in-toto.io/Statement/v1",
    predicateType: "https://in-toto.io/attestation/svr/v0.2",
  },
  predicate_type: "https://codedon.dev/attestation/task-receipt/v2",
  signed: false,
  limitation:
    "this export is unsigned; an unsigned export is valid and honest, and a signature would prove authorship, never the verdict",
};

export const RECEIPT_ATTACHMENTS: ReceiptAttachmentsResponse = {
  attachments: [
    {
      receipt_id: RECEIPT_VERIFIED_ID,
      receipt_sha256: "c".repeat(64),
      verdict: "verified",
      claim_kind: "behaviour",
      created_at: "2026-12-02T11:41:42.000Z",
      commit: COMMIT,
      key_id: "0123456789abcdef",
      note_line_sha256: "e".repeat(64),
      attached_at: "2026-12-02T11:50:00.000Z",
      inline: true,
    },
  ],
  repo_root: "C:/work/proj",
  ref_name: "refs/notes/receipts",
  notes_head_signature: "unverifiable",
  limitation: "the durable proof is the receipt's own minisign signature, not the notes commit",
};

export const RECEIPT_KEYS: ReceiptKeysResponse = {
  keys: [
    {
      key_id: "0123456789abcdef",
      public_key: "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3",
      label: "local receipt key",
      trusted: true,
      created_at: "2026-12-02T11:00:00.000Z",
    },
  ],
};

export const RECEIPT_COLLECT: ReceiptCollectResponse = {
  receipt: RECEIPT_PARTIAL_DETAIL,
  checks: [
    {
      check_id: "clippy",
      argv: ["cargo", "clippy", "--locked"],
      status: "passed",
      exit_code: 0,
      duration_ms: 1200,
      stdout_sha256: "f".repeat(64),
      output_truncated: false,
      captured_at: "2026-12-02T12:01:00.000Z",
    },
  ],
  state: "partial",
  sealed_at: "2026-12-02T12:01:01.000Z",
};
