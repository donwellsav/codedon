# gaps-workflow-evidence — a workflow run cites its own executed steps as B2 evidence

*2026-12-03. Scope: the last honest remainder of
[`gaps-workflow-executors.md`](gaps-workflow-executors.md) §8 — "B2 evidence import sources are
closed … a run cannot mechanically convert 'step 3 exited 0' into evidence without a new B2 source
and tier decision". Read the B2 evidence model in
[`scaffold-phase-b2-evidence.md`](scaffold-phase-b2-evidence.md) and the `receipt.seal` lifecycle in
[`gaps-workflow-executors.md`](gaps-workflow-executors.md) §2 first; this record covers only the
delta.*

**The one-line result.** The B2 evidence vocabulary gained a fourth imported source, **`workflow`**:
one record per executed workflow step, validated and **tiered by the executor that produced it**
(T2 for a command/tool/check the codedon engine spawned and observed, T3 for a product route/notify
action). `receipt.seal` with no explicit `evidence` now auto-collects the run's own **succeeded**
steps into the receipt through the real B2 store; explicit `evidence` records still merge; the seal
is idempotent across a replay/resume; a skipped/failed step, a vanished step log or a missing
artifact is a **typed refusal before any store write**, and the verdict is derived from the step
outcomes through the existing receipt/2 verdict rules (a failed step, had one been citable, is
admissible negative evidence; here it refuses instead — see §4). The run timeline shows which steps
became evidence (ids, tiers, log/result digests, artifact digests) and the receipt detail shows the
workflow source citations.

**No route, contract revision, wire type, golden or TS binding changed.** The step result rides in
the existing `WorkflowStepRunView.result` (opaque JSON, additive keys), the evidence record detail
rides in the existing `receipt/2` evidence JSON, and the HTTP `POST /v1/receipts/{id}/collect`
request is unchanged. `contract/VERSION`, the route goldens and the generated TS bindings were not
touched.

---

## 1. What was wrong

A workflow run could execute command, tool, check, route and notify steps and seal a receipt, but the
receipt had to be fed *imported* evidence (`ci`/`terminal`/`computer_use`) or a caller-written
`checks` plan: the run's own durable step rows — its job exit codes, its check parser result, its
route results, its produced artifacts — were visible in the run timeline and the
`workflow-receipt/1`, but **not admissible as B2 evidence**. "Step 3 exited 0" was a fact about the
run, not a fact in the receipt.

## 2. The `workflow` B2 source and its tier decision

`crates/engine/src/receipts/collect.rs::imported_evidence` accepts `"source": "workflow"`. The
validator (not the producer) enforces the shape and decides the tier; the engine is the only
producer in the product path, but the HTTP collect route accepts the source like any import, and the
same trust caveat applies (a submitted record asserts its own producer — the B2 signature covers
what was recorded, never who authored it).

| executor | evidence kind | tier | rationale (recorded in the evidence detail) |
| --- | --- | --- | --- |
| `command`, `tool` | command | **T2** | codedon spawned the argv itself (argv only, no shell), waited for the child and observed its exit code plus the job log's SHA-256. This is the same producer path as the B2 collector's own `run_check`, which the design already tiers T2 (a verifier run of a caller-authored check plan). |
| `check` | test (for `check_kind: test`) / build | **T2** | the B3 check runner re-ran `cargo check`/`test`/`clippy` against the workspace and parsed cargo's own JSON output; the output digest is the check result's `output_sha256`. |
| `route` | command | **T3** | a closed-registry product action (`git.status`, `workspace.reindex`, `receipt.seal`, `library.verify`); its success is the product's own structured report with no independent child exit/log — the limitation imported terminal/computer-use evidence already carries. |
| `notify` | command | **T3** | a run-directory document write; it proves the side effect and the written bytes' digest, not the claim. |
| `gate` | — (not citable) | — | an approval is the run's durable decision row, never evidence. |

A `passed` record must carry an observed digest (`log_sha256` or `result_sha256`), and a non-zero
`exit_code` on a `passed` record is refused. `argv` is the redacted argv (the job/check record was
redacted by `codedon-jobs::redact`); a token that still looks like a raw credential is refused
(`--token <redacted>` is accepted, `--token hunter2` is not). Bounds: 64 records per import, 64 argv
tokens × 1024 bytes, 16 artifacts per record, 512-char artifact paths, 160-char run/workflow/step
ids. Each record is bound to the receipt's artefact digest like every import, and its producer is
`verifier`/`codedon-workflow` with the run id as the session.

### 2.1 The record the engine builds

`crates/engine/src/b3/workflow_evidence.rs::collect_workflow_evidence` reads the run's **durable step
rows** (never the definition alone, never prose):

```json
{
  "source": "workflow",
  "run": "run-…", "workflow": "…", "step": "compile", "executor": "check",
  "route": null, "path": null, "check_kind": "check",
  "status": "passed", "exit_code": 0,
  "argv": ["cargo", "check", "--message-format=json"],
  "log_sha256": "…", "result_sha256": "…", "output_truncated": false,
  "duration_ms": 1327,
  "artifacts": [{"scope": "run", "path": "summary.md", "sha256": "…", "bytes": 812}],
  "captured_at": "2026-12-03T12:00:02.500Z"
}
```

* `log_sha256` — command/tool: the SHA-256 of the job's bounded log file (the truncation marker is
  detected, so `output_truncated` is honest); check: the check result's `output_sha256`.
* `result_sha256` — the SHA-256 of the step's canonical result JSON, for every executor.
* `artifacts` — each `produces` path re-hashed now; paths are **run-relative or
  workspace-relative** (`scope`), never host-absolute, so an exported receipt does not leak local
  paths.
* `captured_at` — the step's durable `finished_at`, so a replay builds byte-identical records and a
  resumed collect cannot duplicate them (an identical evidence id is accepted as the same
  observation; a same-id record with different bytes fails closed).

The check step result gained `kind`, `output_sha256`, `argv`, `duration_ms`, `truncated` and `cwd`
(additive keys in the existing opaque `result` JSON) so the seal can build this record from the
durable row alone.

## 3. `receipt.seal` integration

In `crates/engine/src/b3/workflows.rs::run_receipt_seal_step`, after the inputs/key/workspace are
resolved and **before any store write**:

1. `collect_workflow_evidence` builds the run's import records and bounded citations. It skips the
   sealing step itself, ignores steps that have not executed (pending/running/awaiting-gate, and
   gates), and returns a typed refusal for a citable step that is `skipped`/`failed`/`cancelled`/
   `interrupted` or whose log/artifact is gone (§4).
2. Explicit `evidence` (the route argument) is validated as an array and **merged after** the
   auto-collected records, so evidence ids stay stable across a resume.
3. The receipt is created (the existing B2 lifecycle). `auto_plan` is recorded in the engine-owned
   `workflow-receipt-context/1`: when the store auto-detected a check plan only to satisfy the B2
   draft rule and the seal runs no planned checks, an import-only collect drops that never-run plan
   so the run's step ids become the coverage set (rather than leaving not-run plan rows behind).
4. When the step also carries a `checks` plan, the real `ReceiptStore::collect` runs it plus the
   merged imports; otherwise the new `ReceiptStore::collect_imports` records the imports without
   running or discovering checks. Both are the store's real lifecycle (open → complete → sealed,
   with the index events) and derive the verdict through the receipt/2 rules.
5. The seal result carries `workflow_evidence` (bounded citations) and `workflow_evidence_count`;
   the context file records the citations, so a second `receipt.seal` step or a replayed/resumed
   seal returns the same facts. The signature and signed DSSE export are unchanged.

**Verdict honesty.** The derived verdict is the normal receipt/2 derivation over the imported
records: a behaviour/build claim with two passed T2 command/check steps named in
`claim.required_checks` is `verified`; a T3 notify record only lifts the tally and cannot meet a T2
floor; `claim.required_checks` empty falls back to the evidence's check ids (the step ids). The engine
never writes a verdict state itself.

## 4. Refusals (typed, before any store write)

Each is `StepOutcome::Refused { code, note }`: a required seal step fails the run with the code in
its result and the run error, and **no receipt / no receipt context** is created.

| code | when |
| --- | --- |
| `workflow_evidence_step_skipped` | a citable step settled `skipped` (an optional tool not available, a refused optional step) — the seal will not silently drop it from the cited set |
| `workflow_evidence_step_failed` | a citable step settled `failed`/`cancelled`/`interrupted` |
| `workflow_evidence_artifact_missing` | a `produces` path no longer exists / is no longer a file / cannot be hashed |
| `workflow_evidence_artifact_too_large` | an artifact exceeds 64 MiB (only its digest is cited) |
| `workflow_evidence_artifact_unconfined` | a `produces` path is outside the run directory and the workspace |
| `workflow_evidence_artifacts_too_many` | a step cites more than 16 artifacts |
| `workflow_evidence_log_missing` | the job log is gone, or the check result carries no output digest |
| `workflow_evidence_step_invalid` | a succeeded step lost the facts the record needs (redacted argv, job id, route id, written path) |
| `workflow_evidence_step_unknown` | a step row exists that the definition does not name |
| `workflow_evidence_too_many_steps` | more than 64 citable steps |
| `receipt_evidence_invalid` | the explicit `evidence` argument is not an array |
| `receipt_collect_failed` / `receipt_collect_timeout` | the B2 store refused the import-only collect |

A **failed** step cannot normally reach the seal: a required failed step stops the run before it, and
an optional failed step is recorded `skipped`. The failed/cancelled/interrupted refusal exists so a
corrupt/hand-recovered run cannot be laundered into evidence, and it is unit-tested directly.

## 5. UI

* **Run timeline** (`apps/codedon/src/lib/model/workflows.ts`, `components/b3/WorkflowsView.tsx`):
  `stepResultSummary` now says `… · cites N step(s) as evidence`, and the seal step lists one bounded
  line per citation: `cites step probe → ev_workflow_1_probe (T2, command) · log 3fa2… · result
  91bc… · 1 artifact digest`. `StepRow.evidence` carries the citations for any consumer.
* **Receipt detail** (`apps/codedon/src/lib/receipts/view.ts`,
  `components/receipts/ReceiptDetail.tsx`): a new **Workflow evidence** section lists the records
  whose stored detail names the `workflow` source — the step/executor/route/path, the evidence id,
  the earned tier, the log/result digests and the artifact paths/digests/bytes.

## 6. Tests

| gate | test | what it proves |
| --- | --- | --- |
| `cargo test -p codedon-jobs` | (existing workflow/check/resume suite) | the run machine and durable rows the evidence builder reads are unchanged |
| `cargo test -p codedond --lib` | `imported_workflow_evidence_earns_its_executor_tier` | command/tool/check are T2, route/notify T3, the check kind maps to Test/Build, and the tier rationale + limitation are recorded |
| `cargo test -p codedond --lib` | `imported_workflow_evidence_refuses_unobserved_and_unredacted_rows` | a passed record needs an observed digest and exit 0; an unredacted credential, an unknown executor and a route record without a route are refused |
| `cargo test -p codedond --lib` | `the_workflow_evidence_id_is_stable_and_bounded` | the citation id formula is stable and bounded |
| `cargo test -p codedond --lib` | `a_command_step_becomes_a_bounded_workflow_record_with_digests` | the builder reads the real job log + artifact, relativizes paths, records digests and the durable `captured_at`, and names the exact evidence id |
| `cargo test -p codedond --lib` | `a_skipped_or_failed_step_is_a_typed_refusal_not_evidence` | skipped/failed steps refuse with the stable codes |
| `cargo test -p codedond --lib` | `a_missing_artifact_or_log_is_a_typed_refusal` | a deleted artifact / pruned log refuses |
| `cargo test -p codedond --lib` | `gates_pending_steps_and_the_sealing_step_are_not_evidence` | approvals, unexecuted steps and the sealing step are never cited |
| `cargo test -p codedond --test workflow_routes` | `a_workflow_run_cites_its_own_steps_as_receipt_evidence` | **real binary + real stores**: command/check/notify run, seal auto-collects 3 records through B2, the stored receipt/2 carries them (T2/T2/T3, the real log digest and the real `summary.md` digest, run-relative artifact paths), the derived verdict is `verified` and the seal matches its derivation, and the run's `workflow-receipt/1` carries the 3 citations |
| `cargo test -p codedond --test workflow_routes` | `a_skipped_step_makes_the_seal_refuse_and_creates_no_receipt` | an optional tool whose detection fails settles `skipped`; the seal refuses `workflow_evidence_step_skipped`, fails the run with the code, and creates no receipt/context |
| `cargo test -p codedond --test workflow_routes` | `a_missing_step_artifact_makes_the_seal_refuse` | the artifact is deleted while the run pauses at a gate; the resumed seal refuses `workflow_evidence_artifact_missing` |
| `cargo test -p codedond --test workflow_routes` | `a_restarted_run_keeps_its_step_evidence_and_never_duplicates_the_receipt` | kill at the gate, restart, resume: the persisted seal step keeps its receipt id/digest and its one citation, the receipt's evidence set is unchanged, and no second receipt is minted |
| `pnpm test` (Vitest) | `workflows.test.ts` | the citation block is parsed only from the seal result, digests/counts are projected, garbage yields an empty list, and the summary/row carry the citations |
| `pnpm test` (Vitest) | `receipts/__tests__/view.test.ts` | only `detail.source == "workflow"` records are cited, with tier/digests/artifacts, and the one-line citation is bounded |

## 7. Contract

**No contract change.** No `codedon-api` type was added or edited (the `ReceiptCollectRequest.import`
doc comment now names the workflow source; no field, no serde shape). No route template, contract
revision, golden or generated TS binding changed. The step result and the evidence detail are
existing opaque JSON fields. The engine-owned `workflow-receipt-context/1` gained the internal
`citations`/`auto_plan` keys (a run-directory artifact, never a wire type).

## 8. Remaining (honest)

- **The source is a claim about its producer.** A record asserts "this workflow step executed"; the
  engine is the only product producer, but the HTTP collect route also accepts the source. Like
  `ci`/`terminal`/`computer_use`, the signature covers what was recorded, not that the producer was
  who it says. The tier is the producer path the record names.
- **A skipped step refuses the whole seal.** That is deliberate (a receipt that cites "the run's
  steps" cannot omit one), but a run that legitimately wants optional detection steps must either
  make them non-optional or seal with an explicit `evidence` set — there is no per-step opt-out yet.
- **The evidence is bound to the artefact digest captured when the receipt was created**, after the
  steps ran (the receipt cannot exist before its steps). The limitation text says so; a step that
  rewrites the workspace is represented by the post-run subject, not a per-step subject.
- **Only command/tool/check/route/notify are citable.** A gate is the run's approval row (a `review`
  claim could cite the receipt's own approval mechanics instead); no per-step admissibility facts
  (edited test files, skips) are derived from step results — the receipt-level admissibility block is
  still the collector's.
- **A resumed run whose pre-upgrade check step row lacks `output_sha256`** (or whose job log was
  pruned by job retention) refuses the seal with `workflow_evidence_log_missing` rather than citing
  an unobserved run. Re-run the workflow to get a citable row.
- **The `checks` and imported `evidence` route arguments still exist**; the auto-collection is
  additive, so a definition can mix a real B2 check plan with step evidence.
