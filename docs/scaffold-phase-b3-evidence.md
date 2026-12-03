# Phase B3 evidence — jobs, workflows, sandbox and contract revision 10

*2026-12-02. Phase B3 of [`PARITY.md`](PARITY.md). Scope: the `codedon-jobs` crate (durable jobs,
`workflow/2` runs/gates/receipts, the cargo check runner), the `codedon-core` staged-workspace
engine (`stage.json`, diff, preconditioned apply/rollback, discard, six measured probe rows) and
`codedon-core::confine`, migration `0002`, and contract revision 10. Governing decisions:
[`rebuild-core-architecture.md`](rebuild-core-architecture.md) §2.4, §3, §6.4, §8, §10, §13, §14 and
the research record [`research/phase-b3-jobs-sandbox.md`](research/phase-b3-jobs-sandbox.md).*

**What B3 is.** The old product had durable jobs (a row, a 500 KB log, a cancel, an honest
`interrupted`), workflow runs with a durable receipt, a staged workspace whose apply checked the
root before writing, and a probe table that said what the OS actually confined. The rebuild had the
job vocabulary and the `jobs` table and nothing else, a staged copy whose apply overwrote a changed
root, and a probe with three hard-coded rows. B3 lands the engines and the contract **without
claiming a limit it did not measure**.

**This evidence was originally split into "landed" and "still owed" (the §8 ledger). The owed half
has since landed in the same phase**: the engine mounts all 24 B3 routes with the Tier-0 consumer,
startup `interrupted` recovery, audit rows, the six B3 SSE events and the workflow/check drivers; the
46 wire types are generated into TypeScript and drift-gated; and the Jobs, Problems, Workflows and
Changes panels are wired through the Tauri allowlist with Playwright aria/axe/keyboard captures.
Nothing from the original ledger is silently cut: §8 now records what closed and what remains. The
two cross-phase route executors closed on 2026-12-03 ([`gaps-workflow-executors.md`](gaps-workflow-executors.md));
the apply-budget residual remains. A 2026-12-03
follow-up pass closed **reflink**, **job-row retention / orphan reaping** and the **cold log-tail
read**, and improved the **apply** number; [`gaps-perf.md`](gaps-perf.md) is its record, and §7's
table carries the re-measured performance.

---

## 0. The result in one page

| gate | result |
| --- | --- |
| **G-B3-1 phase vocabulary** | `JobPhase` round-trips **six** values including `interrupted`; unknown values fail closed; the transition matrix is closed (`queued→running|cancelled|interrupted`, `running→succeeded|failed|cancelled|interrupted`, no terminal→non-terminal, `interrupted` reachable only by a recovery transition); `jobs` gains the six-phase storage column and indexes in migration `0002` |
| **G-B3-2 state machine** | `JobRunner` enforces the rules under a lock: a row cannot settle twice, the cancel flag is committed before a signal, `recover_row` refuses a settled row, `retryable()` refuses `interrupted`/`queued`/`running`/native/redacted rows with a stable reason (tests in `crates/jobs/src/runner.rs`) |
| **G-B3-3 recovery** | `recover_row` turns `queued|running` into `interrupted` with `previous_phase`, the recovery sentence and a `result.interrupted` marker; the notice is persisted (Tier-0 ack) before it returns; a settled row is never rewritten |
| **G-B3-4 cancel** | a real tree (`cmd → ping`, Unix `sleep`) is spawned, the runner settles `cancelled`, `cancel_requested` is persisted, the guard kills the tree, and the test observes the running→cancelled notices in Tier-0 order |
| **G-B3-5 log cap** | a 2 MB writer produces a ≤500 KB file whose first line is the exact marker, the cut is on a UTF-8 boundary, `truncated` is reported, the tail is clamped at 1,000 lines / 256 KiB, and an offset reader is EOF-aware |
| **G-B3-6 redaction** | goldens for `--token x`, `--password=x`, `API_KEY=…`, `https://u:pass@host`; a clean `cargo check` argv is kept verbatim and stays retryable; a redacted row is refused by `job_argv_redacted`; the word `SUPERSECRET` appears in no redacted argv in the corpus |
| **G-B3-7 governor** | default global 4 / checks 2; interactive kinds (`check`, `task`, `git`) are admitted before background kinds; the test with `max_running=2` never observes 3 running and the counters return to 0 |
| **G-B3-8 no shell** | every child is an argv list (`tokio::process`), stdin closed, env allowlist + `CODEDON_*` refusal; `;`/`&&` are literal argv bytes; the only shim is the documented Windows `.cmd` → `COMSPEC /c` |
| **G-B3-9 Tier-0 order** | the runner never publishes an event itself: it emits `RunnerNotice::Phase` with a oneshot ack; the engine's consumer commits the row, publishes the event, then acks. A cancel request waits for that ack before any signal |
| **G-B3-10 workflow validation** | stable codes for duplicate ids, `needs` cycle, missing needs, shell-looking argv, `..` notify path, bad timeout, unknown route, bad schema, missing root input and forward template reference (each has a corpus case in `crates/jobs/src/workflow.rs`) |
| **G-B3-11 templates** | whole-string expressions keep their native type (`{{root}}` → the root string; `{{steps.map.result}}` → the object), embedded expressions render to text, unknown inputs/steps fail, and only ancestors of the referencing step are readable |
| **G-B3-12 run machine** | success, required-failure stop, optional-skip, gate open/approve/deny, deny-requires-note and the `workflow-receipt/1` build (schema, `safety{shell:false,argv_only:true,model_calls:0}`, `engine.contract_revision:10`) |
| **G-B3-13 gate binding** | a decision is refused when the gate's run/definition/inputs binding differs; a deny without a note is `DenyNoteRequired`; `action_sha256` is computed over `run\0step\0definition\0inputs\0nonce\0status` |
| **G-B3-14 resume** | an interrupted run resumes only when every unfinished non-gate step is `resume:"safe"`; otherwise `ResumeUnsafe` names each unsafe step; a changed definition cannot resume an old run (hash binding) |
| **G-B3-17 check parsers** | rustc `compiler-message` → 1-based file/line/column/code/level with dedupe and the 1,200 cap; `build-finished`/exit code → `pass|fail`; libtest text → summary; the captured tail is bounded and control-escaped; the `check-result/1` record's deterministic fields are stable |
| **G-B3-19 stage creation** | a real git repo: worktree at `HEAD` + dirty overlay covers modified/added/deleted, a clean-file deletion is detectable (HEAD manifest hashes), a worktree `.git` file is excluded; a copy stage skips `.git`/`target`/etc. and refuses at the 200 MiB/50k caps leaving nothing behind |
| **G-B3-20 diff** | changed paths are correctly classed added/modified/deleted; `similar` produces model `FileDiff`/`Hunk`/`DiffLine` rows for the Changes view, with the 500-file/2,000-hunk caps reported |
| **G-B3-21 apply** | validate-all-first: stale root (both hashes, nothing written), secret/binary/oversize refusal, leaf symlink/VCS/`..` refusal; on success the root is written through the same-directory atomic write with a backup per replaced file; a second apply is a no-op; a mid-write failure restores backups and reports `ApplyRollback`; discard/delete never touch the root |
| **G-B3-22 probe** | six rows from real work: stage write/read/remove, the engine resolver, a **real child** attempting the outside write (observed by file existence), a real control TCP connect plus a child connection, and the process/memory rows as `record`; the tier is derived from the rows (t1/t2 only; t3/t4 `available:false` with reasons) |
| **G-B3-28 security** | env values are never stored (names only); `CODEDON_*` names are refused; apply content goes through the secret classifier (fail-closed) and the 8 MiB cap; the confine resolver refuses absolute/`..`/drive/NUL/reserved/symlink paths |
| **contract** | **revision 10**: **125 route templates, 313 goldens, 141 error codes, 27 event types**; 24 new B3 routes, 46 new golden types, six new events, 33 new error codes; goldens blessed and the gate passes |
| **workspace gates** | `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo test --workspace`, `cargo deny check`, DAG gate + self-test, THIRD_PARTY drift, licence gate — run on this tree (see §7) |
| **G-B3-29 routes mounted** | the 24 contract routes are mounted in `codedond`: `AppState` owns a `B3Runtime` (jobs/checks/workflows/stages services), the runner's notices are committed Tier-0 by one consumer before the `job.phase` SSE frame and the runner ack, startup reconciliation runs before `ready`, and `/v1/health` carries the live runner counters; the real-binary gate (`crates/engine/tests/jobs.rs`) drives a check job, a workflow gate run + receipt, a stage diff/apply/probe/discard and the killed-engine `interrupted` scenario |
| **G-B3-30 bindings** | the 46 B3 wire types (+ `FileDiff`/`Hunk`/`DiffLine*` and `JobHealth`) are `ts-rs` projections in `crates/api/src/bindings.rs`, exported by `pnpm bindings:export`, checked by `pnpm bindings:check`, and every projection round-trips its golden in the API test suite |
| **G-B3-31 UI captures** | Jobs (list/detail/log tail/cancel/retry), Problems (check diagnostics), Workflows (run timeline/gates approve+deny), Changes (staged diff/apply/discard/probe table) are React Aria surfaces behind the Tauri allowlist; `e2e/b3.spec.ts` runs them in Chromium and WebKit with aria snapshots, zero axe (wcag2a/aa) violations, a keyboard-only activation per panel, and a recorded-command assertion (the gate decision body is checked, not just "a call happened") |
| **G-B3-32 macOS** | the three B3 CI steps (`codedon-jobs`, `codedon-core`, `codedond --test jobs`) run on **both** `windows-2025` and `macos-14`; the job tree guard is a Job Object on Windows and a process group on Unix, the stage apply uses the OS atomic-write path on both, so one host is not evidence for the other; the macOS run of the `interrupted` scenario is the process-group path |

---

## 1. `codedon-jobs` — the job runner

| concern | decision |
| --- | --- |
| state machine | `queued → running → succeeded|failed`, plus `cancelled` (settled after a persisted flag) and `interrupted` (recovery only). Terminal rows never transition; the rules live in `codedon-model::job` with an exhaustive test |
| durability | the runner owns no database. `RunnerNotice::Phase {row, previous, ack}` → the engine commits the `jobs` row (Tier-0) → publishes `job.phase` → acks. The ack is awaited before the runner continues; a cancel request waits for the ack **before** signalling |
| child | `tokio::process`, argv only, stdin closed, 8 KiB piped reads, env allowlist (`ENV_ALLOWLIST`, names only persisted), cwd supplied by the engine after confinement |
| tree guard | Windows: `win32job` Job Object, kill-on-close + working-set cap, assigned immediately after spawn (the assignment race is recorded as `assignment_race:true`); Unix: `process_group(0)` + `kill_process_group(SIGKILL)`. Natural leader exit clears the limits so a task's dev server survives; cancel/timeout/shutdown drop the job |
| completion | **leader exit settles the job**; a timeout settles `failed` with `error:"timeout"` and `result.timed_out:true`; cancel settles `cancelled` with `error:"cancelled"` |
| logs | one file per job at `<data>/logs/jobs/<job-id>.log`, 500,000-byte cap, 400 KB kept + marker, line-oriented with per-line 8 KiB cap, control bytes escaped (`\x1b` so ANSI cannot drive the pane), 250 ms log-meta coalescing, tail readers (1,000 lines / 256 KiB and byte-offset chunks) |
| redaction | `redact_argv`: flag values (closed list; `-p` only for credential-taking tools), `NAME=value` by classifier name rules, URL userinfo; the stored argv is the redacted one and `argv_masked` refuses retry |
| admission | global 4 / checks 2 (clamped 1..64 / 1..16), FIFO by class (interactive before background), no preemption; counters are exposed as `RunnerStats` |
| native jobs | `submit_native` inserts a running row with no child (workflow host, index rebuild); `retry` refuses it with "the work is restarted from its own route" |
| recovery | `recover_row` is the only producer of `interrupted`; it refuses a settled row and carries `previous_phase` |
| deletion of rows | retention (200/workspace) is a storage concern; the runner exposes no destructive API |

## 2. `workflow/2`

- Definitions are JSON files (`schema:"workflow/2"`, `deny_unknown_fields` at every level). No route
  accepts an operator definition; the loader returns **every** error with a stable code.
- Validated DAG: `needs` must name existing steps, a topological sort must succeed, and a template
  may read only `inputs`, `root`, `run`, `workspace`, `engine` and the **ancestor closure** of the
  referencing step.
- Six executors: `command`, `tool`, `route` (closed allowlist), `notify` (closed renderer set,
  run-relative path), `check` (cargo check/test/clippy), `gate`. A definition cannot ask for a
  shell; argv entries are capped at 64/4,096 chars; timeouts at 1..=1,800 s; steps ≤64, inputs ≤16,
  outputs ≤32; artifacts ≤256/4 GiB; a run is bounded at 2 h.
- The run machine is deterministic and driver-agnostic: `next()` → `begin_step()` → host executes →
  `complete_step()`; optional failures skip with a note, required failures stop the run, the gate
  pauses at `awaiting_gate`, and `finish()` enforces the wall clock and settles the status.
- Gates are durable engine state bound to `{run, step, definition_sha256, inputs_sha256, nonce}`
  with a TTL (24 h default), a deny reason **required** for a deny and no "always allow"; the
  decision produces an `action_sha256`.
- Resume: `resume_from` refuses a changed definition, refuses an unsafe step set with the exact
  ids/reasons, and otherwise continues from the interrupted step. The honest alternative is a new
  run linked by `resumed_from`.
- The receipt is `workflow-receipt/1` (the old UI contract) with additive `gates`, `resume`,
  `engine.contract_revision` and `artifacts[].mode`. It is not a `receipt/2`; no verdict is derived
  from a run.

## 3. Check runner

- `CheckPlan {kind, cwd, argv, parser}`: `cargo check --message-format=json-render-diagnostics`,
  `cargo test --message-format=json`, `cargo clippy` (+ `-D warnings` optional, `-p` package).
  `CARGO_TERM_COLOR=never`, progress off, `NO_COLOR=1`.
- cwd rule: the root or the first child directory (depth ≤ 3, skipping `target/node_modules/vendor/
  .git/.venv`) that holds a `Cargo.toml` — a monorepo member crate is reachable.
- Parsers are pure: rustc JSON → 1-based diagnostics with code/level/end positions, dedupe by
  `(path,line,column,code,message)`, cap 1,200 with `truncated`; libtest text → summary/failures;
  a build error before tests is `error`. Captured output is capped at 4 MiB with a 4,000-char tail.
- `check-result/1` carries `schema,id,kind,status,exit_code,duration_ms,diagnostics,summary,
  output_sha256,output_tail,truncated,timeout_s,cached,command_args,cwd_root_relative,finished_at`.
  Deterministic parts are stable across runs; `cached` marks the 30 s cache (by workspace/root/kind/
  package/cwd; `?refresh=1` bypasses).

## 4. Sandbox — staged workspace, apply and probes

- **Creation**: a git repo gets `git worktree add --detach <tree> HEAD`, then every path that
  differs from `HEAD` is overlaid (modified/added/untracked/deleted/renamed) and the **HEAD
  manifest** is hashed so a later stage deletion of a clean file is detectable. A non-git root (or
  a worktree failure, recorded in `notes`) falls back to a bounded ignore-aware copy.
  `stage.json` is truth; the SQLite `sandbox_stages` row is the index.
- **Caps**: 200 MiB / 50,000 files at creation; 8 MiB per applied file; 512 MiB of backups; diff
  500 files / 2,000 hunks per file. Symlinks are skipped and a mutation never follows one.
- **Diff**: changed paths are classified added/modified/deleted; `similar` builds the model's
  `FileDiff`/`Hunk`/`DiffLine` (the editor's existing shape); truncation is reported at the top.
- **Apply**: validate-all-then-write-all. Every selected path is checked by `confine` (root-relative,
  no `..`/absolute/drive/NUL, no VCS/`.codedon`, leaf-symlink refusal), then the 8 MiB/binary/secret
  rules, then the root SHA-256 precondition against the stage baseline. A stale path returns
  `StaleRoot` with **both hashes and nothing written**. Writes go through the same-directory atomic
  write, after copying the current root file to `<stage>/backups/`; a deletion removes only after its
  backup. On any write failure every backup is restored (or listed) and `ApplyRollback` is returned.
  On success the baseline advances, `applied_at` is recorded, and a second apply is a no-op.
- **Discard/delete** remove the stage tree, backups and `stage.json`; they never touch the root.
- **Probe** (`probe`) runs six rows with real work:

| row | measurement | expected |
| --- | --- | --- |
| `stage_write` | write/read/remove inside a throw-away stage tree | allow |
| `outside_write_engine` | the `confine` resolver is asked about `../outside-probe` | deny |
| `outside_write_os` | a **real child** writes `<data>/outside-probe`; observed by file existence, then removed | record (OS does not confine a child's own writes) |
| `network` | a real engine-side TCP control connect, then a real child connection | record at t1/t2 (`inconclusive` when the control fails) |
| `process_limit` | the OS guard is applied (kill-on-close) but exposes no process-count limit | record, never `limited` |
| `memory_limit` | only the working-set cap exists; job memory/CPU are not applied | record |

The tier is **derived from the rows**: t0 when a required row fails, t3 only if the child is denied
**and** the network is denied, t2 only on Windows with a measured guard, otherwise t1. t3/t4 carry
`unavailable_reason()` and the limitations list says "network is OPEN" next to the badge.

## 5. `codedon-core::confine`

One resolver for the workspace boundary, the agent fs gate and stage apply: text validation (no
absolute/drive/UNC/`..`/empty/NUL/trailing-dot/reserved name; VCS/`.codedon` refused), canonical
containment with symlink/junction refusal, the secret classifier (filename + content, fail-closed),
binary/non-UTF-8 refusal and the apply caps. `boundary.rs` and the agent gate keep their public
errors for now; new boundaries use this module and the stage engine is tested against it.

## 6. Contract revision 10, storage and migration `0002`

- **24 routes**: 5 `/v1/jobs`, 3 `/v1/checks`, 7 `/v1/workflows`, 9 `/v1/stages` (125 total).
- **46 golden types**: jobs/checks/workflows/stages request, response, view and error-row shapes;
  the editor's `FileDiff` is reused for a stage diff.
- **6 events**: `job.phase`, `job.log_meta`, `workflow.run`, `workflow.gate`, `check.finished`,
  `stage.changed`, with typed payloads in two new families (workflow/check/stage) and the job family
  extended. `EventType::all().len()` is pinned by a test.
- **33 error codes** (141 total) with the documented HTTP statuses (404/409/413/415/422/429/500).
- **`JobPhase` gains `interrupted`** — the one enum value; a client that knew five phases must
  regenerate, which is why the revision is not a silent addition.
- Migration `0002_jobs_workflows.sql` is additive/forward-only: the missing `jobs` columns
  (label, times, exit/error, cancel flag, redacted-argv storage, cwd label, env **names**, result,
  retried_from) plus indexes; `checks`, `workflow_runs`, `workflow_run_steps`, `workflow_gates` and
  `sandbox_stages`. `jobs` transitions, the cancel flag, workflow run/step/gate rows are **Tier-0**;
  check rows and the stage index are coalesced. `stage.json`/`receipt.json` stay truth.
- The storage layer has typed `Write` variants for every new table and a `JobRecord` carrying the
  B3 columns; the previous-version fixture test still proves an additive upgrade preserves rows.

## 7. Measured (this host: Windows 11, 24 logical cores, NTFS, Defender active, 2026-12-02)

Commands run from the repository root with the pinned toolchain; the perf tests are `#[ignore]`
smokes so CI never depends on host speed.

```text
cargo test -p codedon-jobs perf -- --ignored --nocapture
cargo test -p codedon-core perf -- --ignored --nocapture
```

| measurement | result | budget | verdict |
| --- | --- | --- | --- |
| job `submit → running` | **p50 3.8 ms, p95 13.9 ms** (20 real `cmd /c echo` spawns through the runner, Tier-0 queued + running commits included) | p95 ≤ 150 ms | **pass** (10× headroom; the research's 20.6–23.0 ms total spawn cost included the full child run) |
| log tail 1,000 lines / ≤256 KiB | **first cold open 30.58 ms; warm p50 2.35 ms, p95 4.34 ms** through `GET /v1/jobs/{id}/log` (489,283-byte capped log; crate reader: first 12.43 ms, warm p95 1.57 ms) | p95 ≤ 30 ms | **pass** after the 2026-12-03 follow-up: the engine route holds a bounded 16-entry `LogCache` of `codedon_jobs::log::LogReader` handles, so every poll after the first is a warm seek (p95 4.34 ms including the row read); the first request still pays the cold open. The upsert route also stopped reading the whole log for `JobLogMetaView` (marker header only). See [`gaps-perf.md`](gaps-perf.md) §2. |
| stage create, 2,000 × 64 KiB (128 MiB) | **759 ms** for 2,000 files / 131,072,000 bytes (`copy_mode:"copy"`) — was 4,447 ms at B3, 683 ms at the first parallel pass; this host was loaded (see caveat) | ≤ 3 s | **pass**. Reflink: the volume probe reports NTFS unsupported, so the copy is unchanged and no per-file ioctl is paid; a ReFS/APFS volume records `copy_mode:"reflink"` when every file cloned (not measured here). |
| stage apply, 2,000 changed files (128 MiB written + 128 MiB backed up) | **3,149 ms** dev profile / **2,897 ms** `perf` profile — **was 6,911 ms** (6,726 ms on the same harness at the B3 head) | ≤ 2 s | **miss on the loaded host (1.15 s over in dev)**, 2.1–2.3× faster. The miss was **not** the per-file fsync the first reading named: batching the commit alone moved 7,009 → 6,360 ms. The dominant cost was the changed-set and validation passes reading + SHA-256'ing every staged body **twice**; they are now one pass (one read/hash/classify per body, root preconditioned from the same bytes), containment is validated once per directory, and the commit writes all temporaries without a flush then replaces them in one pass (rollback now also restores deletions). Residual: debug-profile SHA-256 throughput (65 MB/s/core vs 2.2 GB/s release, measured) over 256 MiB and ~20 prefix scans per body in the classifier; the new `perf` profile optimises dependencies and a single-pass classifier is the named code fix. See [`gaps-perf.md`](gaps-perf.md) §1. |

Reading: the job path is comfortably inside its budget and the cold **log tail** miss is closed by the
route-level handle cache (warm route p95 4.34 ms; the first poll pays the cold open). The sandbox
**copy** stays inside budget. **Apply** is 2.1–2.3× faster after the follow-up pass but is still
over the 2 s budget on this host; the cause is now measured rather than guessed (double read/hash in
the old pass, debug-profile SHA-256 throughput and the classifier's per-prefix scans), and the fix
directions are recorded in [`gaps-perf.md`](gaps-perf.md) §1.4. The apply changes do not weaken the
correctness contract — the new tests cover the batched commit's rollback (including a committed
deletion), a failed prepare writing nothing, and the unchanged second apply. The 2026-12-03 numbers
were taken while the host ran 87–97 % external CPU load (see gaps-perf §5), with base and new runs
measured minutes apart under the same harness; the B3 numbers above were taken on an idle host in the
same dev profile, and the phase struct is unchanged, so the shape is comparable even though the
loaded-host wall times are inflated.

The research record's measured facts that this implementation keeps (and does not re-claim):
`win32job` create 14–17 µs + assign ~25 µs, kill-on-close → leader settled 0 ms with the grandchild
marker never written; `process-wrap 11.0.0` measured **+128 ms/spawn**, which is why it is rejected.

## 8. No-cut ledger — what B3 owed, what closed, what remains

The original ledger in this section named eight owed items so the phase could not be declared done
on the engine core alone. All eight are now closed in the same phase; four narrower items remain and
are named here with what they need. Nothing is silently cut.

### 8.1 Closed

| owed | closed by |
| --- | --- |
| **engine route mounting** | `crates/engine/src/b3/` is the composition root: `B3Runtime` owns `JobService` (runner + the one notice consumer that commits Tier-0 then publishes then acks), `CheckService` (a cargo child as a durable job + `check-result/1`), `WorkflowService` (the `NextAction` driver, gate decisions, receipt file) and `StageService` (`stage.json` truth, index rows, measured probe cache). `AppState` holds it, `serve.rs` reconciles before `ready` and settles live work on shutdown, `/v1/health` carries the runner counters, and audit rows are written for `job.run/cancel/retry`, `workflow.run/gate.decide/finish`, `check.run` and `stage.*`. The 24 routes are registered in `http/routes` and covered by the real-binary gate. |
| **generated TS bindings** | 46 B3 wire types plus `JobHealth`, `FileDiff`, `Hunk`, `DiffLine` and `DiffLineKind` are `ts-rs` projections (golden-round-tripping) in `crates/api/src/bindings.rs`; `pnpm bindings:export` regenerates 108 TS files; `pnpm bindings:check` is the drift gate. |
| **Jobs / Problems / Workflows / Changes UI** | Four React Aria panels in `apps/codedon/src/components/b3/` with pure view-models (`src/lib/model/{jobs,checks,workflows,changes}.ts`) and Vitest coverage; the Tauri allowlist/capabilities and typed command client carry 23 commands; `e2e/b3.spec.ts` captures the panels in Chromium and WebKit with aria snapshots, axe (0 violations), keyboard-only activation and recorded-command assertions (including the gate decision body). |
| **real-app V5 scenario** | `crates/engine/tests/jobs.rs::a_killed_engine_interrupts_jobs_and_runs_and_refuses_retry`: a real run is killed mid-child, the restarted engine lists the job and the run `interrupted` with the recovery marker, retry is refused `job_not_retryable`, and resume is refused `workflow_resume_unsafe` with the unsafe step named. The UI scenario (gate pause → approve → resume) is the workflow integration test + the Playwright workflow capture. |
| **macOS verification** | CI now runs the three named B3 gates on `windows-2025` **and** `macos-14` (the existing matrix): `codedon-jobs`, `codedon-core` and `codedond --test jobs`. The `sandbox-exec` row stays `available:false` because the note probe reports measurement, not configuration. |
| **workflow run driver** | `b3/workflows.rs` drives `next()` → `begin_step` → executor → `complete_step`, with command/tool (job runner + tree guard), check (check runner), route (closed allowlist), notify (deterministic renderer + run-relative write) and gate steps; every run/step/gate transition is Tier-0 before its SSE frame; the receipt is written to `<data>/workflows/<run-id>/receipt.json`. |
| **check route wiring** | `POST /v1/checks` submits a `check` job (202), the completion task reads the job log, rebuilds the parser capture, stores `check-result/1`, publishes `check.finished` and fills the 30 s cache; `?refresh=1` bypasses it. |
| **audit rows** | `AppendAudit` is written by the mounted routes for `job.run`, `job.cancel`, `job.retry`, `workflow.run`, `workflow.gate.decide`, `workflow.resume`, `workflow.finish`, `check.run` (via its job) and `stage.create/apply/discard/refresh`. |

### 8.2 Still owed

The 2026-12-03 follow-up pass closed **reflink**, **job-row retention and orphan reaping** and the
**cold log-tail read**, and moved the apply number from 6,911 ms (B3) / 6,726 ms (same harness at the
B3 head) to 3,149 ms dev-profile / 2,897 ms `perf`-profile. Its record, including the apply residual
and the measurement caveat, is [`gaps-perf.md`](gaps-perf.md). What remains:

| owed | why it is not closed | what it needs |
| --- | --- | --- |
| **stage apply ≤ 2 s** | measured **3,149 ms** dev / **2,897 ms** `perf` on a host at 81–97 % external load; the double read/hash is gone and the commit is batched, but debug-profile SHA-256 throughput over 256 MiB and the classifier's ~20 prefix scans per body remain | re-measure on an idle host with `cargo test --profile perf -p codedon-core perf -- --ignored --nocapture`; then a single-pass multi-pattern token scanner (all token rules require a prefix at a token-run start, so one pass can collect the rule-group flags in the existing precedence). Hardlink backups are rejected: the backup shares the inode with the root until the replace, so a concurrent in-place write would mutate it |
| **reflink on a supported volume** | the code path is landed and probed but **unmeasured**: this host's NTFS reports `NotSupported`, so `copy_mode:"copy"` and the byte copy are used | measure on a ReFS/Dev-Drive or APFS volume (clone + fallback + `copy_mode`); note the `reflink-copy` README's warning that its Windows implementation is untested |
| **route executors that need another phase's store** | **closed 2026-12-03** — a workflow run owns a B2 receipt context: `receipt.seal` creates/seals/signs through the B2 store (real minisign + signed DSSE, idempotent, sealed digest in the run timeline/receipt, typed refusal without receipt inputs) and `library.verify` runs the B1 verification for the configured root/entry set, failing the step on problems; no step reports `skipped` for either id. Evidence: [`gaps-workflow-executors.md`](gaps-workflow-executors.md), `crates/engine/tests/workflow_routes.rs` | — |
| **retention/reap page bounds** | the sweeps refuse to guess when the job-id page (10,000) or stage-id page (4,096) is full, and delete at most 64 rows / 64 stage trees per pass | raise the caps deliberately if a deployment ever exceeds them; the bound is logged, never silently worked around |

## 9. B4 start (what a B4 session should do first)

B4 is the Debugger phase (DAP UI parity). Its first moves are independent of B3's remainder:

1. Read `docs/research/step-8-index-lsp-dap.md` (the DAP research) and the DAP half of
   `docs/research/phase-b3-jobs-sandbox.md`'s dependency table; confirm the `codedon-dap` crate does
   not exist and the `codedon-lsp` client pattern (Content-Length framing, registry, restart).
2. Pin the DAP client stack (argv-only adapter spawn, the job runner's guard reused for the adapter
   tree, the same bounded log appender) and write the wire contract revision **11** section before
   the first handler.
3. Decide the four DAP surfaces against the old `docs/gpui.md` debug panel and list their captures;
   a breakpoint that is not set on a real adapter is not parity.

Do not add UI for B3's Jobs/Problems/Workflows/Changes in a B4 session: they land with B3 and are
backed by the mounted routes. B3 completion did **not** consume revision 11: the `interrupted` enum
value and the additive `/v1/health` `jobs` object were blessed into revision 10 before the phase
shipped (the CHANGELOG notes the health addition), so B4 still starts its own contract revision 11.

## 10. B3 completion — what changed in this pass

| area | change |
| --- | --- |
| engine | `crates/engine/src/b3/{mod,jobs,checks,stages,workflows}.rs` (services, driver, projections), `crates/engine/src/http/{jobs,workflows,stages}.rs` (24 handlers), route registration, `AppState.b3`, startup reconcile/shutdown, `/v1/health` runner counters |
| storage | typed read queries for jobs/log meta/checks/workflow runs/steps/gates/stages (`ReadOnly`) over the migration-0002 tables |
| jobs crate | `JobRunner::live_rows()`, `WorkflowMachine::start_with_id` (the engine owns the run directory), the check plan now uses `--message-format=json` (cargo 1.99 emitted no `compiler-message` for `json-render-diagnostics`), adaptive log-tail window |
| core stage | parallel bounded worker pool for copy+baseline hashing and for apply validation/backups/writes (semantics unchanged; 4.45 s → 0.68 s copy, 27.1 s → 6.9 s apply) |
| contract | the 46 B3 types (+ `JobHealth` and the diff shapes) projected to TS, `pnpm bindings:export`/`check`; goldens re-blessed at revision 10 |
| UI | Jobs/Problems/Workflows/Changes panels, four pure view-models + Vitest, shell activities/commands/allowlist/capabilities, `e2e/b3.spec.ts` (aria snapshots, axe, keyboard, recorded calls) |
| CI | three named B3 gates (`codedon-jobs`, `codedon-core`, `codedond --test jobs`) on the existing windows-2025 **and** macos-14 matrix |
| tests | +5 real-binary engine integration tests (check job/record/log, workflow gate/receipt/list, stage diff/apply/probe/discard, killed-engine recovery + retry/resume refusals, closed-envelope ids), +4 Playwright captures, +30 Vitest cases |

The measured before/after is in §7; the still-owed list is §8.2. The phase is complete in the sense
that every route in the contract is mounted, bound, rendered and gated; the remaining items are
performance/retention refinements and two cross-phase executors, each named with its fix.



### 10.1 2026-12-03 follow-up: the measured gaps

A follow-up pass (no contract change, no release work) touched only the items §8.2 named:

| area | change |
| --- | --- |
| core stage apply | one changed-set+validation pass (one read/hash/classify per staged body, root preconditioned from the same bytes), containment validated once per parent directory, batched commit (temps written without a per-file flush, then one replace/delete pass; Windows in-place replace via `std::fs::rename`=`MoveFileExW(MOVEFILE_REPLACE_EXISTING)`, one directory fsync pass on Unix), and rollback now backs up deletions too so every settled path is restored |
| core copy | `reflink-copy 0.1.33` (MIT/Apache-2.0, now in `THIRD_PARTY.md`): probe the volume once, clone per file when supported, byte-copy otherwise; `copy_mode:"reflink"` only when every file cloned |
| core classifier | PEM rule uses an ASCII case-insensitive scan instead of lowercasing the 256 KiB window; token bodies counted without `String` allocations (semantics and rule order unchanged; the classifier's tests are unchanged) |
| jobs log | `LogReader` + bounded 16-entry `LogCache` in `codedon-jobs`, owned by the engine's log route; cap-rewrite detection reopens; `JobLogMetaView` reads the marker header instead of the whole file |
| retention/reaping | `jobs_over_retention` window query + `Write::DeleteJob` + `JobRunner::forget`, 200 rows/workspace and 64/pass, orphan log sweep; `stage::reap_orphans` + `StageService::reap_orphans`, startup pass and 10-minute idle pass, bounded and grace-windowed |
| measurement | `[profile.perf]` (same engine, optimised dependencies) for the ignored perf smokes; `gaps-perf.md` records before/after, the residual and the loaded-host caveat |

Tests added: batched-commit rollback (replace + committed deletion), failed-prepare writes nothing,
measured `copy_mode`, orphan stage reaping (core + engine), log-reader cap-rewrite survival, bounded
log cache, retention/orphan-log pruning, `JobRunner::forget`, plus the two ignored perf smokes (reader
cold/warm and route cold/warm).
