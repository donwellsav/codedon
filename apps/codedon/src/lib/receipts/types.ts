/**
 * The `/v1/receipts` wire views (phase B2), mirrored from `codedon-api`'s receipt types.
 *
 * Same pattern as `lib/model/library.ts`: the receipt **document** stays opaque JSON (the Rust
 * crate owns receipt/1 and receipt/2); only the engine-computed summary/detail views are typed
 * here. Every verdict, count, signature state and re-check fact in these types is produced by the
 * engine, never by this client.
 */

import type { VerificationView } from "../agent/wire";

export const RECEIPT_SCHEMA_V1 = "codedon.dev/receipt/1";
export const RECEIPT_SCHEMA_V2 = "codedon.dev/receipt/2";

export type VerdictName = "verified" | "partial" | "unverified" | "contradicted" | "unassessable";

export interface ReceiptCoverageView {
  required: number;
  run: number;
  passed: number;
  failed: number;
  not_run: number;
  grade: string;
}

export interface ReceiptSigningView {
  profile: string;
  signed: boolean;
  key_id?: string;
  state: "unsigned" | "valid" | "invalid" | "unverifiable";
  trusted?: boolean;
}

export interface ReceiptAttachmentView {
  attached: boolean;
  ref_name: string;
  commit_oid?: string;
  note_line_sha256?: string;
  attached_at?: string;
  state: "none" | "attached" | "stale" | "orphaned";
}

export interface ReceiptRecheckSummary {
  state: "current" | "drifted" | "unavailable";
  checked_at: string;
  drifted_paths: number;
}

export interface ReceiptSummary {
  id: string;
  verdict: VerdictName;
  schema: string;
  pre_v2: boolean;
  intent: string;
  claim: string;
  claim_kind: string;
  created_at: string;
  sealed_at?: string;
  workspace_id?: string;
  workspace_name?: string;
  commit?: string;
  evidence_count: number;
  coverage: ReceiptCoverageView;
  signing: ReceiptSigningView;
  attachment: ReceiptAttachmentView;
  recheck?: ReceiptRecheckSummary;
  matches_stored: boolean;
  accepted: boolean;
}

export interface ReceiptCounts {
  all: number;
  verified: number;
  partial: number;
  unverified: number;
  contradicted: number;
  unassessable: number;
  draft: number;
}

export interface ReceiptListResponse {
  receipts: ReceiptSummary[];
  unreadable: number;
  next_cursor?: string;
  counts: ReceiptCounts;
}

export interface ReceiptListQuery {
  status?: string;
  workspace?: string;
  search?: string;
  limit?: number;
}

export interface ReceiptAcceptanceView {
  state: VerdictName;
  accepted: boolean;
  seal_matches: boolean;
  rechecked: boolean;
  recheck_current: boolean;
  blocked_by: string[];
  detail: string;
}

export interface ReceiptDriftView {
  changed: string[];
  added: string[];
  removed: string[];
}

export interface ReceiptRecheckView {
  checked_at: string;
  root_available: boolean;
  artifact_match?: boolean;
  suite_match?: boolean;
  commit_state: "present" | "missing" | "orphaned" | "not_git" | "unknown";
  signature: ReceiptSigningView;
  drift: ReceiptDriftView;
  current: boolean;
  reasons: string[];
}

export interface ReceiptDocumentView {
  document: Record<string, unknown>;
  view: Record<string, unknown>;
  derived: Record<string, unknown>;
  schema: string;
  pre_v2: boolean;
  stored_verdict_digest: string;
  derived_verdict_digest: string;
  matches_stored: boolean;
  acceptance: ReceiptAcceptanceView;
  signing: ReceiptSigningView;
  attachments: ReceiptAttachmentView[];
  limitations: string[];
  /** Verification objects linked to this receipt (outside the signed bytes). */
  linked_verifications?: VerificationView[];
}

export interface ReceiptVerifyResponse {
  state: VerdictName;
  matches_stored: boolean;
  stored_verdict_digest: string;
  derived_verdict_digest: string;
  signing: ReceiptSigningView;
  recheck?: ReceiptRecheckView;
  acceptance: ReceiptAcceptanceView;
  reasons: string[];
  mismatch?: string;
}

export interface ReceiptRecheckResponse {
  recheck: ReceiptRecheckView;
  receipt: ReceiptDocumentView;
}

export interface ReceiptCheckRequest {
  id: string;
  argv?: string[];
  cwd?: string;
  timeout_s?: number;
  format?: string;
  required?: boolean;
  why?: string;
  what_would_verify?: string;
  estimate_s?: number;
}

export interface ReceiptCheckResultView {
  check_id: string;
  argv: string[];
  status: string;
  exit_code?: number;
  duration_ms?: number;
  stdout_sha256?: string;
  output_truncated: boolean;
  captured_at: string;
  detail?: string;
}

export interface ReceiptCollectRequest {
  checks?: ReceiptCheckRequest[];
  import?: Record<string, unknown>[];
  only?: string[];
}

export interface ReceiptCollectResponse {
  receipt: ReceiptDocumentView;
  checks: ReceiptCheckResultView[];
  state: VerdictName;
  sealed_at?: string;
}

export interface ReceiptExportResponse {
  statement: Record<string, unknown>;
  dsse: Record<string, unknown>;
  svr: Record<string, unknown>;
  predicate_type: string;
  signed: boolean;
  key_id?: string;
  limitation: string;
}

export interface ReceiptClaimRequest {
  outcome: string;
  kind: string;
  truth_condition: string;
  does?: string[];
  does_not?: string[];
  required_checks?: string[];
}

export interface ReceiptCreateRequest {
  workspace: string;
  session?: string;
  turn?: string;
  claim: ReceiptClaimRequest;
  checks?: ReceiptCheckRequest[];
  previous_receipt?: string;
  baseline?: boolean;
}

export interface ReceiptSignResponse {
  signing: Record<string, unknown>;
  signature_valid: boolean;
  key_trusted: boolean;
  receipt: ReceiptDocumentView;
}

export interface ReceiptAttachResponse {
  attachment: ReceiptAttachmentRecordView;
  state: ReceiptAttachmentView;
  confirmed: boolean;
  pushed: boolean;
}

export interface ReceiptKeyResponse {
  key: ReceiptKeyView;
}
export interface ReceiptKeyView {
  key_id: string;
  public_key: string;
  label: string;
  trusted: boolean;
  created_at: string;
  last_signed_at?: string;
}

export interface ReceiptKeysResponse {
  keys: ReceiptKeyView[];
}

export interface ReceiptAttachmentRecordView {
  receipt_id: string;
  receipt_sha256: string;
  verdict: VerdictName;
  claim_kind: string;
  created_at: string;
  commit: string;
  key_id?: string;
  note_line_sha256: string;
  attached_at: string;
  inline: boolean;
}

export interface ReceiptAttachmentsResponse {
  attachments: ReceiptAttachmentRecordView[];
  repo_root?: string;
  ref_name: string;
  notes_head_signature: string;
  limitation: string;
}

/** The derived verdict shape (receipt/2) as the engine sends it, projected for rendering. */
export interface DerivedVerdictView {
  state: VerdictName;
  coverage: {
    required: string[];
    run: string[];
    passed: string[];
    failed: string[];
    errored: string[];
    not_run: {
      check_id: string;
      why: string;
      what_would_verify: string;
      estimate_s?: number;
    }[];
    grade: string;
    ratio: number;
  };
  independence: {
    grade: string;
    oracle?: string;
    producers: { role: string; id: string; session?: string }[];
    distinct_sessions: number;
    oracle_editable_by_producer: boolean;
    best_tier?: string;
  };
  freshness: {
    artifact_sha256?: string;
    evidence_artifact_sha256?: string;
    age_s?: number;
    max_age_s?: number;
    stale: boolean;
  };
  contradictions: {
    check_id: string;
    kind: "negative" | "conflict";
    evidence_ids: string[];
    detail: string;
  }[];
  tally: { positive: number; negative: number; neither: number; conflict: number };
  reasons: {
    code: string;
    severity: "blocking" | "capping" | "info";
    detail: string;
    evidence_ids?: string[];
  }[];
  unverified: {
    check_id: string;
    why: string;
    what_would_verify: string;
    estimate_s?: number;
    owner: "rerun" | "tool" | "human" | "collector";
  }[];
  admissibility: {
    evaluator_locked: boolean;
    suite_sha256?: string;
    declared_suite_sha256?: string;
    test_files_touched_by_producer: string[];
    skips_added: boolean;
    flaky: string[];
    inadmissible: { evidence_id: string; reason: string; detail: string }[];
  };
  prose_used_as_evidence: boolean;
  computed_by: string;
}

/** The receipt/2 view subset the detail surface renders directly (the rest is `Raw JSON`). */
export interface ReceiptDetailFields {
  id: string;
  schema: string;
  created_at: string;
  workspace: { id: string; name: string; root: string; engine: string };
  subject: {
    commit?: string;
    tree?: string;
    base_commit?: string;
    dirty: boolean;
    artifact_sha256: string;
    materials?: { path: string; sha256: string }[];
  };
  task: { id: string; intent: string; scope?: string[] };
  claim: {
    outcome: string;
    kind: string;
    truth_condition: string;
    does?: string[];
    does_not?: string[];
    required_checks?: string[];
  };
  checks?: {
    id: string;
    argv?: string[];
    required: boolean;
    why?: string;
    what_would_verify?: string;
    estimate_s?: number;
  }[];
  evidence: {
    id: string;
    check_id?: string;
    kind: string;
    status: string;
    tier: string;
    tool: string;
    argv?: string[];
    exit_code?: number;
    duration_ms?: number;
    stdout_sha256?: string;
    captured_at: string;
    required: boolean;
    output_truncated: boolean;
    artifact_sha256?: string;
    producer: { role: string; id: string; session?: string };
    detail?: unknown;
  }[];
  baseline?: {
    base_commit?: string;
    captured_at: string;
    captured_by: string;
    suite_sha256?: string;
    suite_skip_markers?: string[];
    suite_files?: string[];
    artifact_sha256?: string;
  };
  provenance?: {
    agent?: { id: string; session?: string; human?: string };
    model?: { provider?: string; id?: string; config_sha256?: string };
    tools?: { name: string; version: string; sha256?: string }[];
    approvals?: {
      action: string;
      approver: string;
      policy_sha256: string;
      nonce: string;
      at: string;
    }[];
    trace_id?: string;
  };
  sealed?: { sealed_at: string; sealed_by?: string };
  limits?: { max_age_s: number; min_agreeing_runs: number };
  signing: {
    profile: string;
    status: string;
    public_key?: string;
    key_id?: string;
    signed_at?: string;
    signed_payload_sha256?: string;
  };
  limitations?: string[];
  links?: {
    commit?: string;
    previous_receipt?: string;
    notes?: {
      ref: string;
      commit_oid: string;
      note_line_sha256: string;
      attached_at: string;
    };
  };
}

export function receiptDetail(detail: ReceiptDocumentView): ReceiptDetailFields {
  return detail.view as unknown as ReceiptDetailFields;
}

export function receiptVerdict(detail: ReceiptDocumentView): DerivedVerdictView {
  return detail.derived as unknown as DerivedVerdictView;
}
