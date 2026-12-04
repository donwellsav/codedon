# gaps-workflow-executors — the `receipt.seal` / `library.verify` route steps

*2026-12-03. Scope: the B3 §8.2 item "route executors that need another phase's store" — the two
`route` ids the `workflow/2` format allowlisted (`receipt.seal`, `library.verify`) but the engine
reported `skipped` because a workflow run had no receipt/session context. Read
[`scaffold-phase-b3-evidence.md`](scaffold-phase-b3-evidence.md) §8.2 and
[`docs/research/phase-b3-jobs-sandbox.md`](../docs/research/phase-b3-jobs-sandbox.md) §"route"
first; this record covers only the delta on top of them.*

**The one-line result.** A workflow run now **owns a receipt context**: `receipt.seal` creates and
seals a `receipt/2` through the B2 store (real minisign signing + a signed DSSE envelope), is
idempotent across a replay/`resume:"safe"` step, records the receipt id and the sealed digest in the
run timeline and in the run's `workflow-receipt/1`, and refuses with a typed
`receipt_inputs_missing` when the run states nothing to seal. `library.verify` runs the B1
verification for the configured root (and an optional entry set), fails the step honestly on
problems, refuses typed when the library/entry/key is absent, and bounds the result. **No route,
contract revision, or wire type changed**: the step result rides in the existing
`WorkflowStepRunView.result` field. No step reports `skipped` for these ids any more.

---

## 1. What was wrong

The `route` allowlist has named `receipt.seal` and `library.verify` since B3, but
`run_route_step` had no executor for them: any other allowlisted id returned
`StepOutcome::Skipped { note: "… needs its phase's store (receipts/library); skipped in this engine
session" }`. That was honest but useless: a run could claim it sealed a receipt while nothing was
sealed, and a workflow could not gate on the library's own verification. The engine also had no
place to keep a run's receipt: the B2 store was only reachable from `/v1/receipts/*`, and the B1
runtime only from `/v1/library/*`.

## 2. `receipt.seal` — the run's owned receipt

### 2.1 The route inputs (typed route arguments)

The workflow format carries `route.args` as **templates**; the executor renders each with the
run's template context (so `{{inputs.claim}}`, `{{root}}`, `{{steps.check.result}}` all work).
Definition-time validation now rejects an argument the closed registry does not accept (stable code
`unknown_route_argument`), so a typo is a definition error rather than silently ignored input.

| argument | type | required | meaning |
| --- | --- | --- | --- |
| `claim` | object (or JSON object text) | one of `claim`/`receipt_id` | the claim the caller states: `outcome`, `kind`, `truth_condition`, optional `does`/`does_not`/`required_checks`. The engine copies it verbatim — it never invents a claim. |
| `receipt_id` | receipt id string | one of `claim`/`receipt_id` | seal an **existing** B2 receipt instead of creating one (a draft that another flow created). |
| `checks` | array of `ReceiptCheckRequest` | no | the check plan `collect` runs (argv-only through the B2 collector). |
| `evidence` | array of imported evidence records (`ci` / `terminal` / `computer_use`) | no | evidence the B2 collector imports and tier-caps. With `checks`/`evidence` supplied, the step uses the real `collect` path and then seals. |
| `key_id` | string | no | the signing key. Omitted: the store's **one trusted key** is used; zero or several trusted keys are typed refusals. |

### 2.2 The lifecycle (through the B2 store, not a run-local fake)

1. **A pre-minted id and a context file.** The executor mints the receipt id, writes
   `<run-dir>/receipt-context.json` (`workflow-receipt-context/1`, state `sealing`) and only then
   calls the store, so a crash/resume re-enters the same receipt id instead of minting a second one.
2. **Create** (`ReceiptStore::create_with_id`): the B2 draft rule still applies — the subject
   manifest is captured, the check plan detected/stored, and the store refuses a draft with no
   planned check and no turn. That refusal is surfaced typed (`receipt_create_failed`).
3. **Seal/collect.** With `checks`/`evidence` the step calls `ReceiptStore::collect` (real check
   argv/imports, tier caps, the `sealed` index event) and then `seal_draft` for the facts; without
   them `ReceiptStore::seal_draft` records the seal and derives the verdict (a claim with no
   collected evidence is honestly `unverified`, never `verified`).
4. **Sign** (`ReceiptStore::sign`): a real minisign signature over the receipt payload with the
   trusted key from the local TOFU store.
5. **Export** (`ReceiptStore::export` with the key id): a **signed DSSE envelope**, written to
   `<run-dir>/receipt.dsse.json` with its SHA-256 recorded in the step result.
6. **The sealed digest** is the SHA-256 of the stored receipt bytes **after** signing; it is
   recorded in the step result (`sealed_digest`), in the context file, and — because the
   `workflow-receipt/1` carries every step row — in the run's receipt file. A later
   `receipt.seal`/resume re-reads the receipt bytes and refuses (`receipt_context_mismatch`) if they
   no longer hash to the recorded digest.

### 2.3 Idempotency and resume

- A second `receipt.seal` step in the same run (or a replay after an interruption) finds the
  `sealed` context and returns the **same** receipt id and digest with `"idempotent": true`; it does
  not create or sign again.
- A crash between "context written" and "receipt sealed" leaves a `sealing` context; the replayed
  step reuses that id and finishes the seal. A receipt id supplied by the definition is never
  re-minted.
- The step should be declared `"resume": "safe"` in a definition: the executor is idempotent, so
  replaying it cannot create a second receipt. (Without that annotation the machine's normal
  `ResumeUnsafe` rule still refuses a blind resume — that is the existing, honest behaviour.)
- **A pending gate survives a restart.** Startup reconciliation marks the interrupted run
  `interrupted` but leaves a pending gate pending: its record is durable, its TTL is enforced at the
  decision boundary, and resume re-enters the same nonce. Previously reconciliation expired pending
  gates, which could let a resumed run settle `succeeded` around a dead gate; the driver now also
  fails any denied/expired gate step before it settles (and `WorkflowMachine::fail` makes the run
  failed when no step is left to settle), so the gate can never produce a false success.

### 2.4 Typed refusals (never a fake pass, never a silent skip)

Each is a `StepOutcome::Refused { code, note }`; the step settles `failed` (required) or `skipped`
(optional) with `result: {refused: true, code, note}` in the run timeline/receipt.

| code | when |
| --- | --- |
| `receipt_inputs_missing` | the run supplies neither `claim` nor `receipt_id` (there is nothing to state) |
| `receipt_claim_invalid` | the claim object/text is not a claim (missing/invalid `outcome`/`kind`/`truth_condition`) |
| `receipt_checks_invalid` / `receipt_evidence_invalid` | `checks`/`evidence` are not the B2 request shapes |
| `receipt_argument_invalid` / `receipt_id_invalid` | a route argument failed to render / the id is not a receipt id |
| `receipt_signing_key_missing` | no trusted key (or the named key does not exist) |
| `receipt_signing_key_untrusted` / `receipt_signing_key_ambiguous` | the named key is untrusted / several trusted keys and none named |
| `receipt_create_failed` | the B2 draft rule refused (e.g. no detectable check plan and no turn) |
| `receipt_collect_failed` / `receipt_collect_timeout` | the B2 collector refused/timed out |
| `receipt_seal_failed` | the store could not record the seal |
| `receipt_signing_failed` / `receipt_dsse_export_failed` / `receipt_dsse_write_failed` | the real signature/export/write failed |
| `receipt_context_invalid` / `receipt_context_stale` / `receipt_context_mismatch` / `receipt_context_write_failed` | the run-owned context is unreadable, points at a missing receipt, or its bytes drifted |
| `receipt_workspace_unavailable` | the run's workspace is no longer registered |
| `workflow_cancelled` | the cancel flag was set before/while the seal ran |

## 3. `library.verify` — the B1 verification, honestly gated

- The root is the **configured** root (`CODEDON_LIBRARY_ROOT`, one `LibraryRuntime` per engine
  run). A `root` argument is optional and must match the configured root (canonicalised), otherwise
  `library_root_mismatch`: the step never opens an arbitrary path.
- `entries` (comma-separated string or array of scrap ids) selects the entry set; absent/empty is
  the whole catalog. The B1 crate gained `Library::verify_entries` (same `VerifyReport`, subset
  entries, unknown ids are `unknown_scrap`, cap `MAX_VERIFY_ENTRIES = 4096`); it re-hashes payload
  and licence evidence exactly like `Library::verify`.
- The run is `spawn_blocking` with the step timeout; the result is the exact `VerifyReport`
  (`ok`, `entries`, `files`, `bytes`, licence counts, `catalog_digest`, `problems`, `duration_ms`).
  `ok == false` **fails the step** (`library_verify_failed`, first problem in the note) — it never
  reports success. The result carries at most 20 problems / 320 chars each, under a 64 KiB step
  result cap; `problem_count` stays exact and `problems_truncated` says what was cut.
- Typed refusals: `library_not_configured`, `library_not_in_build` (core-only engine),
  `library_unknown_entry` (B1 `unknown_scrap` mapped to the route vocabulary),
  `library_entries_invalid`, `library_entry_set_too_large`, `library_verify_in_progress` (the B1
  in-flight guard), `library_verify_timeout`, `library_root_invalid`/`library_root_mismatch`,
  `library_argument_invalid`, `workflow_cancelled`.

## 4. Engine wiring

- `B3Runtime::start` now takes the **B2 `ReceiptStore`** and the **B1 `LibraryRuntime`** the engine
  already builds for `/v1/receipts` and `/v1/library` (one store, one cache, one open root — the
  library runtime is now `Arc`-shared, so the B5 scaffold/vend paths reuse it too).
- Every route step still publishes the existing Tier-0 run/step rows and the `workflow.run` SSE
  frame (begin + settle), and now also appends a `workflow.route` audit row
  (`run`, `workflow`, `step`, `route`, `status`, and the receipt id/digest/verdict or verify
  counts). No new event type or wire type was introduced.
- **Cancellation** is now real for an executing run (the previous code removed the run from the
  `active` map while it executed, so `POST …/cancel` answered "not active"): the service keeps a
  per-run `RunCancel` handle (flag + current child job), cancel sets it and cancels the child, the
  driver settles the run `cancelled` **before** recording the step outcome, and `executing` steps
  check the flag between phases. A run paused at a gate is still cancelled synchronously through the
  `active` map. The cancel route waits (bounded, 20 s) for the durable row to settle before it
  answers.
- **Resume**: interrupted runs resume as before; a `receipt.seal` step marked `resume:"safe"` is
  idempotent (see §2.3), and a store-receipt/mismatch is a refusal rather than a silent reseal.
- **A gate that is denied or expired fails the run.** The driver settles the gate's step `failed`
  even when recovery had reset it to `pending`, and the new `WorkflowMachine::fail` closes the
  terminal `Done { Failed }` state when no step is left to settle. A dead gate can therefore never
  settle `succeeded` (research R-B3-5's falsifier), and a restart no longer expires a still-pending
  gate: it survives with its nonce and TTL, so resume re-enters the same gate.

## 5. UI

The Workflows timeline now renders a bounded one-line result for every step that carries one
(`apps/codedon/src/lib/model/workflows.ts::stepResultSummary`, rendered in
`components/b3/WorkflowsView.tsx`):
`new rcpt_… sealed · verified · signed with f965df3c… · aaaaaaaaaaaa…`,
`library verified · 1 entries · 1 files · 0 problem(s)`, `refused: receipt_inputs_missing`, or
bounded JSON for any other result. A route step therefore shows what it did instead of a dead
`Skipped` row; a refusal shows its stable code. No new wire field was needed (the timeline already
receives `WorkflowStepRunView.result`).

## 6. Tests

| gate | test | what it proves |
| --- | --- | --- |
| `cargo test -p codedon-jobs` | `a_refusal_is_a_typed_failed_step_with_a_recorded_code` | `StepOutcome::Refused` records the code in the step result, fails required steps / skips optional ones, and names the code in the run error |
| `cargo test -p codedon-jobs` | `validation_returns_every_stable_code` (+`unknown_route_argument`) | route arguments are validated against the closed registry |
| `cargo test -p codedon-library --features pdf` | `verify_entries_covers_the_named_set_only_and_refuses_unknown_ids` | the B1 subset verification hashes only the named entries, a full run still sees out-of-set corruption, unknown ids refuse, empty set = all |
| `cargo test -p codedond --test workflow_routes` | `receipt_seal_and_library_verify_execute_through_the_real_stores` | over the real binary + real stores: the seal step **succeeds** (not skipped), the stored receipt/2 is sealed and minisign-signed, the sealed digest equals the SHA-256 of the stored bytes, a signed DSSE envelope is written and hashes to the recorded digest, the `workflow-receipt/1` carries the executed results, the `workflow.run` SSE replay has both steps' frames, and a second `receipt.seal` step returns the same receipt/digest (`idempotent:true`) |
| `cargo test -p codedond --test workflow_routes` | `route_executor_refusals_are_typed_and_never_skipped_success` | `receipt_inputs_missing`, `library_not_configured`, `library_unknown_entry`, `receipt_signing_key_missing`; a refused seal creates no receipt |
| `cargo test -p codedond --test workflow_routes` | `a_resumed_run_reuses_the_sealed_receipt_after_a_restart` | kill the engine at a gate, restart, resume: the run re-enters the **same** gate nonce, the sealed step keeps its receipt id/digest, no second receipt is created, and approving the re-entered gate finishes the run |
| `cargo test -p codedond --test workflow_routes` | `an_expired_gate_fails_the_run_and_never_settles_success` | a 1 s gate TTL makes the decision boundary expire the gate: the run and the gate step fail, the run says why, and the step after the gate never runs (no false success) |
| `cargo test -p codedond --test workflow_routes` | `a_running_workflow_run_is_cancelled_cooperatively` | cancelling an executing run kills the child, settles the run/step `cancelled`, never runs the receipt step, and leaves no receipt context |
| `pnpm test` (Vitest) | `apps/codedon/src/lib/model/__tests__/workflows.test.ts` | the timeline summaries for both route results, refusals, bounded generic results, and the run-row projection |

The pre-existing B3 gates (`cargo test -p codedond --test jobs`, the jobs crate suite) continue to
cover the gate/receipt/resume/killed-engine behaviour unchanged.

## 7. Contract

**No contract change.** No `codedon-api` type was added or edited; the route step results are the
existing `WorkflowStepRunView.result: Option<serde_json::Value>` (already in the contract and the
generated TS binding). `contract/VERSION`, route goldens and the TS bindings were not touched.

## 8. Remaining (honest)

- **B2 evidence import sources are closed.** A workflow run's own executed steps are not a B2
  evidence source (`ci`/`terminal`/`computer_use` are). A run that wants evidence in its receipt
  supplies `checks` or imported `evidence` records explicitly; it cannot mechanically convert
  "step 3 exited 0" into T2 evidence without a new B2 source and tier decision. Recorded here, not
  faked. **Closed 2026-12-03:** the `workflow` B2 source and its tier decision, the `receipt.seal`
  auto-collection and the UI citations are implemented in
  [`gaps-workflow-evidence.md`](gaps-workflow-evidence.md); this bullet is the historical statement
  of the gap it closes.
- **The DSSE envelope lives in the run directory**, not in the receipt store: the store keeps the
  receipt/2 document (which carries the minisign signature); the envelope is a run artifact named by
  its digest. A future "attachments" feature could move it.
- **A seal needs a trusted signing key.** That is deliberate (a seal nobody can verify is not the
  feature), but it means a fresh data directory must run the existing key generate/trust routes
  first; the refusal sentence says so.
- **`library.verify` is a blocking B1 action.** A cancel/timeout stops waiting, but the
  `spawn_blocking` verification itself finishes (and updates the runtime cache). There is no
  per-file interruption inside `codedon-library`.
- **The receipt context is engine-owned metadata, not a wire type**: it is not exposed by a route;
  the timeline carries the facts a UI needs. The DSSE/context files are run-directory artifacts
  listed in the step's `produces`.
