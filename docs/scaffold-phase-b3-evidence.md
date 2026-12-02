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

**This evidence is deliberately split into "landed" and "still owed".** The engine core, the
cross-crate vocabulary, storage and the wire contract are landed and tested here. Mounting the
routes in `codedond` and the four UI surfaces (Jobs, Problems, Workflows, Changes) are **not** in
this change; they are named in §8 with what they need, so the phase is not silently declared done.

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
| job `submit → running` | **p50 3.8 ms, p95 13.5 ms** (20 real `cmd /c echo` spawns through the runner, Tier-0 queued + running commits included) | p95 ≤ 150 ms | **pass** (10× headroom; the research's 20.6–23.0 ms total spawn cost included the full child run) |
| log tail 1,000 lines / ≤256 KiB | **p50 1.26 ms, p95 31.78 ms** over a 489,683-byte truncated log | p95 ≤ 30 ms | **miss, 1.78 ms** — the first read dominates (Defender + a cold file handle); a per-file handle cache or a `pread` of the tail window would close it. Flagged, not hidden. |
| stage create, 2,000 × 64 KiB (128 MiB) | **4,447 ms** for 2,000 files / 131,072,000 bytes (`copy_mode:"copy"`) | ≤ 3 s | **miss, 1.45 s** — the copy hashes every file for the baseline (2,000 SHA-256 reads) and Defender scans each write; the research's 1,501 ms robocopy number had no hashing. |
| stage apply, 2,000 changed files (128 MiB written + 128 MiB backed up) | **27,146 ms** | ≤ 2 s | **miss, 25 s** — the cost is per-file atomic commit (temp write + flush + rename) on NTFS: 2,000 × ~13 ms, not bytes. A batch strategy (write every temp, then rename; one directory flush) is the fix and is now a named B3 follow-up. |

Reading: the job path is comfortably inside its budget; the sandbox's **copy/apply** numbers are
honest misses on Windows/NTFS with per-file durability and Defender. They do not change the
correctness result (the same tests assert preconditions, rollback and no-root-change), but they are
recorded so the next session does not re-litigate the design on a stale 2 s claim.

The research record's measured facts that this implementation keeps (and does not re-claim):
`win32job` create 14–17 µs + assign ~25 µs, kill-on-close → leader settled 0 ms with the grandchild
marker never written; `process-wrap 11.0.0` measured **+128 ms/spawn**, which is why it is rejected.

## 8. No-cut ledger — what B3 still owes (named, not silently cut)

| owed | why it is not in this change | what it needs |
| --- | --- | --- |
| **engine route mounting** | the 24 B3 routes are in the contract, but `codedond`'s handlers need the `AppState`/`JobSink`/`StageService` wiring; this change stops at the crate behind that seam | `codedon-jobs` + `codedon-core::stage` services in `crates/engine/src/{jobs,stages}.rs`, handlers in `crates/engine/src/http/`, route registration, storage read queries for job/stage lists, the runner's startup recovery call, and the `/v1/health` counters |
| **generated TS bindings** | the 46 new wire types have goldens but not `ts-rs` projections; hand-writing them would break E7 | projections in `crates/api/src/bindings.rs` + `pnpm bindings:export` + the drift gate |
| **Jobs / Problems / Workflows / Changes UI** | they need the bindings and the mounted routes first; the view-model and React/RAC work is the second half of B3 | `apps/codedon/src/lib/model/{jobs,checks,workflows,changes}.ts` (pure reducers, Vitest), the four RAC surfaces, Playwright aria + axe + keyboard captures (`jobs`, `jobs-log`, `checks`, `workflows-run`, `workflows-gate`, `changes-diff`, `changes-apply-conflict`, `probe-table`) |
| **real-app V5 scenario** | needs the engine routes | kill/relaunch → `interrupted` + log survival + retry refusal; gate pause→approve→resume; stage write→apply/discard with an unchanged root manifest; probe rows == session tier |
| **macOS verification** | no macOS host here | `macos-14` run of the same stage/workflow/job tests; process-group kill; `sandbox-exec` presence row stays `available:false` |
| **workflow run driver in the engine** | the machine, validation, gates and receipt are pure and tested, but nothing drives the executors yet | `WorkflowHost` implementation using the job runner (`command`/`tool`), the check runner, a closed `RouteInvoker`, the notify renderers, the run/step/gate storage writes and the run-dir logging |
| **check route wiring** | the parser/plan/record are tested; no route executes cargo | handler that submits a `check` job, stores `CheckRecord`, publishes `check.finished`, serves the 30 s cache |
| **audit rows** | `audit_log` append is a storage variant but the handlers that would call it do not exist | `job.run/cancel/retry`, `workflow.run/gate.*`, `check.run`, `stage.*` at the mounted routes |
| **reflink** | not attempted: the optional crate is not added in this change, so `copy_mode` is `copy`/`worktree` only | add `reflink-copy 0.1.33` behind a feature, probe support per volume, record `copy_mode:"reflink"`; NTFS is expected unsupported (ReFS/APFS only) |
| **200-row job retention / orphan reaping** | runner-side policy; the engine's startup sweep is not wired | retention delete of oldest settled rows + their log files; orphan log/stage pruning at startup |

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

Do not add UI for B3's Jobs/Problems/Workflows/Changes in a B4 session without first completing
§8's engine mounting: the surfaces would be unbacked.

