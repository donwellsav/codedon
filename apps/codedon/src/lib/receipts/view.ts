/**
 * Pure receipt view models (phase B2). No React, no DOM, no client-side verdict logic.
 *
 * The rules encoded here are the honesty rules from the research record (§4.4, §9.3, §9.5):
 *
 * 1. a status is **icon + word + colour**; the word is required, colour is never the only signal;
 * 2. only the exact lowercase engine state is a known state — `VERIFIED`, `verified `, or an
 *    invented value render as muted raw text and never as accepted;
 * 3. the word "verified"/"accepted" appears only when the engine's acceptance gate says so: the
 *    derived state is `verified` **and** the re-check is current;
 * 4. coverage is counted with denominators (`3/5`), never a percentage, and there is no
 *    confidence/probability/score anywhere;
 * 5. a draft without evidence is a draft, not a pass;
 * 6. the Not-verified rows are always visible when non-empty, sorted by cost-to-verify, and carry
 *    why / what would verify it / estimate / owner.
 */
import type {
  DerivedVerdictView,
  ReceiptCoverageView,
  ReceiptDetailFields,
  ReceiptDocumentView,
  ReceiptSigningView,
  ReceiptSummary,
  ReceiptCounts,
  ReceiptAttachmentView,
  ReceiptRecheckView,
} from "./types";

/** The five derived states plus the two display-only ones. */
export type ReceiptTone =
  "verified" | "partial" | "unverified" | "contradicted" | "unassessable" | "draft" | "unknown";

/** A status as the UI renders it: icon + word + tone, never colour alone. */
export interface StatusDisplay {
  /** The display bucket. */
  tone: ReceiptTone;
  /** The icon glyph (decorative; the word carries the meaning). */
  icon: string;
  /** The word (in the accessible name). */
  word: string;
  /** True only when the engine's acceptance gate accepts this receipt. */
  accepted: boolean;
}

const TONE_ICONS: Record<ReceiptTone, string> = {
  verified: "✓",
  partial: "◐",
  unverified: "○",
  contradicted: "✕",
  unassessable: "⊘",
  draft: "·",
  unknown: "?",
};

const TONE_WORDS: Record<ReceiptTone, string> = {
  verified: "Verified",
  partial: "Partial",
  unverified: "Unverified",
  contradicted: "Contradicted",
  unassessable: "Unassessable",
  draft: "Draft",
  unknown: "Unknown",
};

/** The known engine states (exact lowercase only). */
const KNOWN_STATES = new Set(["verified", "partial", "unverified", "contradicted", "unassessable"]);

/** Map an engine state string to a tone; anything not exactly known is `unknown`. */
export function toneOf(state: string): ReceiptTone {
  return KNOWN_STATES.has(state) ? (state as ReceiptTone) : "unknown";
}

/** A list row's status: a draft is never green, and acceptance is the engine's. */
export function statusOf(summary: ReceiptSummary): StatusDisplay {
  if (isDraft(summary)) {
    return { tone: "draft", icon: TONE_ICONS.draft, word: TONE_WORDS.draft, accepted: false };
  }
  const tone = toneOf(summary.verdict);
  return {
    tone,
    icon: TONE_ICONS[tone],
    word: tone === "unknown" ? summary.verdict : TONE_WORDS[tone],
    accepted: summary.accepted && tone === "verified",
  };
}

/** True when a receipt row is a draft (nothing collected, no recorded seal). */
export function isDraft(summary: ReceiptSummary): boolean {
  return summary.evidence_count === 0 && summary.sealed_at === undefined;
}

/** The counted coverage line: `3/5 required checks passed · run 4 · failed 0 · not run 1`. */
export function coverageLine(coverage: ReceiptCoverageView): string {
  return (
    `${coverage.passed}/${coverage.required} required checks passed` +
    ` · run ${coverage.run} · failed ${coverage.failed} · not run ${coverage.not_run}`
  );
}

/** A short coverage line for a list row. */
export function coverageShort(coverage: ReceiptCoverageView): string {
  return `${coverage.passed}/${coverage.required} passed · not run ${coverage.not_run}`;
}

/** `~40 s` / `~2 min` / `~1 h` / `unknown` (never a fabricated estimate). */
export function estimateLabel(seconds: number | undefined): string {
  if (seconds === undefined || seconds === null || Number.isNaN(seconds)) {
    return "unknown";
  }
  if (seconds < 90) {
    return `~${Math.max(1, Math.round(seconds))} s`;
  }
  if (seconds < 3600) {
    return `~${Math.round(seconds / 60)} min`;
  }
  return `~${Math.round(seconds / 3600)} h`;
}

/** The owner word for an actionable row. */
export function ownerLabel(owner: string): string {
  switch (owner) {
    case "rerun":
      return "re-run";
    case "tool":
      return "install tool";
    case "human":
      return "human decision";
    case "collector":
      return "repair evidence path";
    default:
      return owner;
  }
}

/** One Not-verified row. */
export interface NotVerifiedRow {
  kind: "unverified" | "not_run" | "contradiction" | "reason";
  checkId: string;
  why: string;
  whatWouldVerify: string;
  estimate: string;
  owner?: string;
}

/** The Not-verified panel rows: `unverified[]`, then `not_run[]`, then contradictions, then reasons. */
export function notVerifiedRows(detail: ReceiptDocumentView): NotVerifiedRow[] {
  const verdict = detail.derived as unknown as DerivedVerdictView;
  const rows: NotVerifiedRow[] = [];
  const seen = new Set<string>();
  const push = (row: NotVerifiedRow) => {
    const key = `${row.kind}:${row.checkId}:${row.why}`;
    if (seen.has(key)) {
      return;
    }
    seen.add(key);
    rows.push(row);
  };
  for (const row of verdict.unverified ?? []) {
    push({
      kind: "unverified",
      checkId: row.check_id,
      why: row.why,
      whatWouldVerify: row.what_would_verify,
      estimate: estimateLabel(row.estimate_s),
      owner: ownerLabel(row.owner),
    });
  }
  for (const row of verdict.coverage?.not_run ?? []) {
    push({
      kind: "not_run",
      checkId: row.check_id,
      why: row.why,
      whatWouldVerify: row.what_would_verify,
      estimate: estimateLabel(row.estimate_s),
    });
  }
  for (const contradiction of verdict.contradictions ?? []) {
    push({
      kind: "contradiction",
      checkId: contradiction.check_id,
      why: contradiction.detail,
      whatWouldVerify:
        contradiction.kind === "conflict"
          ? "decide which run is authoritative, or fix the disagreement, then re-run"
          : "fix the failing check, then re-run the claim",
      estimate: "unknown",
    });
  }
  for (const reason of verdict.reasons ?? []) {
    if (reason.severity === "info") {
      continue;
    }
    push({
      kind: "reason",
      checkId: reason.code,
      why: reason.detail,
      whatWouldVerify: whatWouldVerifyFor(reason.code),
      estimate: "unknown",
    });
  }
  return sortRows(rows);
}

function whatWouldVerifyFor(code: string): string {
  switch (code) {
    case "independence_floor":
    case "self_attested_only":
      return "run an independent verifier (T1/T2) over every required check";
    case "stale_evidence":
      return "re-run the required checks to refresh the evidence";
    case "coverage_incomplete":
    case "not_run":
      return "run the outstanding required checks";
    case "waiver_accepted":
      return "nothing: a waiver accepts the result but never verifies it";
    case "test_files_edited":
    case "suite_hash_changed":
    case "suite_skips_added":
      return "restore the pinned, unedited suite, then re-run";
    case "collection_interrupted":
      return "re-issue the receipt with a complete collect";
    case "tool_unavailable":
    case "verifier_unavailable":
      return "install the tool / make the workspace readable, then re-run";
    default:
      return "re-check the receipt's evidence path";
  }
}

/** Sort rows by cost-to-verify ascending; unknown estimates last; ties keep insertion order. */
export function sortRows(rows: NotVerifiedRow[]): NotVerifiedRow[] {
  const rank = (row: NotVerifiedRow): number => {
    const match = /~(\d+)\s*(s|min|h)/.exec(row.estimate);
    if (!match) {
      return Number.MAX_SAFE_INTEGER;
    }
    const value = Number(match[1]);
    return match[2] === "h" ? value * 3600 : match[2] === "min" ? value * 60 : value;
  };
  return rows
    .map((row, index) => ({ row, index }))
    .sort((left, right) => rank(left.row) - rank(right.row) || left.index - right.index)
    .map((entry) => entry.row);
}

/** The two sides of a contradiction, so the fail surface can show both without a winner. */
export function contradictionSides(detail: ReceiptDocumentView): {
  checkId: string;
  kind: string;
  detail: string;
  evidence: { id: string; status: string; tool: string; argv: string[]; producer: string }[];
}[] {
  const verdict = detail.derived as unknown as DerivedVerdictView;
  const receipt = detail.view as unknown as ReceiptDetailFields;
  return (verdict.contradictions ?? []).map((contradiction) => ({
    checkId: contradiction.check_id,
    kind: contradiction.kind,
    detail: contradiction.detail,
    evidence: (receipt.evidence ?? [])
      .filter((record) => contradiction.evidence_ids.includes(record.id))
      .map((record) => ({
        id: record.id,
        status: record.status,
        tool: record.tool,
        argv: record.argv ?? [],
        producer: record.producer.id,
      })),
  }));
}

/** The signature line(s): never the word "verified". */
export function signingLabel(signing: ReceiptSigningView): string {
  switch (signing.state) {
    case "unsigned":
      return "unsigned";
    case "valid":
      return signing.trusted === true
        ? "signature valid · key trusted"
        : signing.trusted === false
          ? "signature valid · key not trusted here"
          : "signature valid · key trust not checked";
    case "invalid":
      return "signature invalid";
    case "unverifiable":
      return "signature present but unverifiable";
    default:
      return "signature state unknown";
  }
}

/** The attachment line. */
export function attachmentLabel(attachment: ReceiptAttachmentView): string {
  switch (attachment.state) {
    case "attached":
      return `attached to ${(attachment.commit_oid ?? "").slice(0, 8)}`;
    case "stale":
      return "the attached copy differs from the current receipt — re-attach";
    case "orphaned":
      return "the commit this attachment names is not in history";
    default:
      return "not attached";
  }
}

/** The notes-head signature statement, kept separate from the attachment. */
export function notesHeadLabel(state: string): string {
  switch (state) {
    case "valid":
      return "the notes ref head is signed";
    case "unverifiable":
      return "a signature is present but this repository has no allowed-signers file to verify it";
    default:
      return "the notes ref head is unsigned (a merge creates an unsigned commit)";
  }
}

/** The re-check line: the third fact, always separate from the recorded verdict. */
export function recheckLabel(recheck: ReceiptRecheckView | undefined): string {
  if (!recheck) {
    return "not re-checked since sealing";
  }
  if (!recheck.root_available) {
    return "the workspace could not be re-read (not a pass)";
  }
  if (recheck.current) {
    return `re-checked ${recheck.checked_at} · workspace unchanged · suite unchanged · commit ${recheck.commit_state}`;
  }
  const drifted =
    recheck.drift.changed.length + recheck.drift.added.length + recheck.drift.removed.length;
  return `the workspace has changed since sealing (${drifted} drifted path${drifted === 1 ? "" : "s"}); this verdict describes the older tree`;
}

/** True when the workspace/suite/commit drifted (a finding, not a stale badge). */
export function recheckDrifted(recheck: ReceiptRecheckView | undefined): boolean {
  return recheck !== undefined && recheck.root_available && !recheck.current;
}

/** The recorded/deduced/verified three facts, as labelled rows. */
export function threeFacts(
  detail: ReceiptDocumentView,
): { label: string; value: string; ok: boolean }[] {
  const acceptance = detail.acceptance;
  return [
    {
      label: "Recorded seal",
      value: detail.matches_stored
        ? `the stored verdict is the derivation (sha256 ${detail.stored_verdict_digest.slice(0, 12)}…)`
        : "the stored verdict does not match the derivation",
      ok: detail.matches_stored,
    },
    {
      label: "Re-derived verdict",
      value: `${acceptance.state}${acceptance.seal_matches ? "" : " · seal mismatch"}`,
      ok: acceptance.seal_matches,
    },
    {
      label: "Re-checked world",
      value: acceptance.rechecked
        ? acceptance.recheck_current
          ? "current"
          : "not current"
        : "not re-checked",
      ok: acceptance.rechecked && acceptance.recheck_current,
    },
  ];
}

/** The one place "verified"/"accepted" may be shown: the engine accepted the receipt. */
export function acceptedWord(detail: ReceiptDocumentView): string | null {
  return detail.acceptance.accepted && detail.acceptance.state === "verified" ? "Verified" : null;
}

/** The export dialog's plain-language rows: what each format does and does not prove. */
export function exportFormats(): {
  name: string;
  detail: string;
  proves: string;
  doesNot: string;
}[] {
  return [
    {
      name: "in-toto Statement v1",
      detail: "the receipt as a standard attestation statement (predicate type follows the schema)",
      proves: "the claim and evidence as recorded",
      doesNot: "that the claim is true; that is the derived verdict",
    },
    {
      name: "DSSE envelope",
      detail: "the statement in a signed-envelope container; unsigned by default",
      proves: "with a signature: who authored these bytes",
      doesNot: "that the verdict is correct, or who is trusted",
    },
    {
      name: "SVR v0.2",
      detail: "the verifier's summary properties for every state (no SLSA VSA is emitted)",
      proves: "the counted verdict facts",
      doesNot: "a SLSA build level: codedon assesses a task claim, not a platform",
    },
    {
      name: "receipt document",
      detail: "the receipt/1 or receipt/2 JSON itself",
      proves: "the full record",
      doesNot: "that the workspace still matches; that needs a re-check",
    },
  ];
}

/** The closed claim-kind list (mirrors the receipt/2 vocabulary). */
export const CLAIM_KINDS = [
  "exists",
  "build",
  "licence",
  "test",
  "behaviour",
  "regression",
  "performance",
  "security",
  "provenance",
  "spec",
  "review",
] as const;

/** The filter chips with real server counts. */
export function filterChips(counts: ReceiptCounts): { id: string; label: string; count: number }[] {
  return [
    { id: "", label: "All", count: counts.all },
    { id: "verified", label: "Verified", count: counts.verified },
    { id: "partial", label: "Partial", count: counts.partial },
    { id: "unverified", label: "Unverified", count: counts.unverified },
    { id: "contradicted", label: "Contradicted", count: counts.contradicted },
    { id: "unassessable", label: "Unassessable", count: counts.unassessable },
    { id: "draft", label: "Draft", count: counts.draft },
  ];
}

/** At most three action classes for the full reason list (the rest behind a count). */
export function reasonActionClasses(
  reasons: { code: string }[],
): { action: string; codes: string[] }[] {
  const classes = new Map<string, string[]>();
  for (const reason of reasons) {
    const action = actionClass(reason.code);
    if (action === "none") {
      continue;
    }
    const list = classes.get(action) ?? [];
    list.push(reason.code);
    classes.set(action, list);
  }
  return [...classes.entries()]
    .map(([action, codes]) => ({ action, codes }))
    .sort((left, right) => right.codes.length - left.codes.length)
    .slice(0, 3);
}

function actionClass(code: string): string {
  switch (code) {
    case "rerun":
    case "not_run":
    case "coverage_incomplete":
    case "insufficient_runs":
    case "stale_evidence":
    case "errored":
    case "prose_only":
    case "no_evidence":
    case "not_checked":
    case "collection_interrupted":
      return "re-run";
    case "independence_floor":
    case "self_attested_only":
    case "baseline_absent":
    case "waiver_accepted":
      return "independent check";
    case "tool_unavailable":
    case "verifier_unavailable":
      return "install/repair";
    case "test_files_edited":
    case "suite_hash_changed":
    case "suite_skips_added":
    case "evidence_artifact_mismatch":
    case "evaluator_unlocked":
    case "artifact_drifted":
    case "suite_drifted":
      return "repair evidence path";
    case "negative_evidence":
    case "conflict_unresolved":
      return "human decision";
    case "verdict_mismatch":
    case "malformed":
      return "inspect the record";
    default:
      return "none";
  }
}

/** One step a workflow run contributed to this receipt as B2 evidence (the `workflow` source). */
export interface WorkflowCitation {
  /** The B2 evidence record id. */
  evidenceId: string;
  /** The step id the record is about (also the evidence's check id). */
  step: string;
  /** The workflow id the run executed. */
  workflow: string | null;
  /** The run id the step belongs to. */
  run: string | null;
  /** The executor (`command`, `tool`, `check`, `route`, `notify`). */
  executor: string | null;
  /** The route id (route steps). */
  route: string | null;
  /** The written path (notify steps). */
  path: string | null;
  /** The earned tier (`T2`/`T3`). */
  tier: string;
  /** The recorded outcome. */
  status: string;
  /** The tier rationale the engine recorded with the record. */
  tierReason: string | null;
  /** SHA-256 of the observed log/output. */
  logDigest: string | null;
  /** SHA-256 of the step's canonical result JSON. */
  resultDigest: string | null;
  /** The artifact digests the record cites. */
  artifacts: { path: string; sha256: string; bytes: number | null }[];
}

function asText(value: unknown): string | null {
  return typeof value === "string" && value.length > 0 ? value : null;
}

/**
 * The workflow step citations of a receipt: evidence records whose stored detail names the
 * `workflow` source (the run's own executed steps, imported by `receipt.seal`).
 *
 * The detail is engine-written and already validated; this projection only selects it, so a record
 * that is not a workflow citation is never shown as one.
 */
export function workflowCitations(detail: ReceiptDocumentView): WorkflowCitation[] {
  const receipt = detail.view as unknown as ReceiptDetailFields;
  const citations: WorkflowCitation[] = [];
  for (const record of receipt.evidence ?? []) {
    const info =
      record.detail !== null && typeof record.detail === "object"
        ? (record.detail as Record<string, unknown>)
        : null;
    if (info === null || info.source !== "workflow") {
      continue;
    }
    const artifacts = Array.isArray(info.artifacts)
      ? info.artifacts
          .filter(
            (row): row is Record<string, unknown> =>
              row !== null && typeof row === "object" && !Array.isArray(row),
          )
          .map((row) => ({
            path: asText(row.path) ?? "",
            sha256: asText(row.sha256) ?? "",
            bytes: typeof row.bytes === "number" ? row.bytes : null,
          }))
      : [];
    citations.push({
      evidenceId: record.id,
      step: asText(info.step) ?? record.check_id ?? "unknown",
      workflow: asText(info.workflow),
      run: asText(info.run),
      executor: asText(info.executor),
      route: asText(info.route),
      path: asText(info.path),
      tier: record.tier,
      status: record.status,
      tierReason: asText(info.tier_reason),
      logDigest: asText(info.log_sha256),
      resultDigest: asText(info.result_sha256),
      artifacts,
    });
  }
  return citations;
}

/** A short digest (`3fa2…`); an absent digest is named, never guessed. */
function shortDigest(value: string | null): string {
  return value === null ? "none" : `${value.slice(0, 12)}…`;
}

/** The one-line citation the receipt detail shows (step, executor, tier and digests). */
export function workflowCitationLine(citation: WorkflowCitation): string {
  const target =
    citation.route !== null
      ? `route ${citation.route}`
      : citation.path !== null
        ? citation.path
        : (citation.executor ?? "step");
  return (
    `${citation.step} (${citation.executor ?? "?"}, ${target}) → ${citation.evidenceId}` +
    ` · ${citation.tier} ${citation.status} · log ${shortDigest(citation.logDigest)}` +
    ` · result ${shortDigest(citation.resultDigest)}` +
    ` · ${citation.artifacts.length} artifact digest(s)`
  );
}

/** A copy-test guard: the receipt UI may not show these words. */
export const BANNED_RECEIPT_WORDS = [
  "confidence",
  "probability",
  "trust score",
  "verified by ai",
  "pass rate",
] as const;

/** True when a string violates the no-probability rule (used by the copy test). */
export function hasBannedWording(text: string): boolean {
  const lowered = text.toLowerCase();
  return BANNED_RECEIPT_WORDS.some((word) => lowered.includes(word));
}

/** The claim-kind label (`licence`, `behaviour` stay the engine's words). */
export function claimKindLabel(kind: string): string {
  return (CLAIM_KINDS as readonly string[]).includes(kind) ? kind : `${kind} (unknown)`;
}
