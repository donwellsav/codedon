# Phase B3 stack research — workflows, jobs and sandbox: durable jobs, workflow runs/gates, check runs, staged workspaces, probes, apply/discard, and the Jobs/Checks/Changes UI

*Research record. Written 2026-12-02. Scope: **Phase B3** of [`../PARITY.md`](../PARITY.md) — the old
product's Jobs/workflow/staged-workspace surfaces and the engine capabilities behind them:
durable jobs (`codedon-jobs`), workflow definitions/runs/gates/receipts, check runs, the staged-copy
sandbox with diff/apply/discard and measured probes, and the UI surfaces for Jobs, Checks/Problems,
Workflows and Changes. Governing decisions are
[`../rebuild-core-architecture.md`](../rebuild-core-architecture.md) §2.4 (crash/restart: interrupted
work is marked, never "succeeded"), §3 (crate layout and DAG), §6.4 (sandbox: staged copy + honest OS
tier), §8 (files/SQLite/log dirs), §10 (verification system), §13 (P7, A6, S1/S2) and §14 (step 5b,
step 10). PARITY's no-cut gate applies: the old Jobs/Workflows/Changes behaviour must be ported and
asserted, not approximated.*

**This document changes no application code and no governing document.** It is a decision input:
recommendation, exact pins, measured evidence, risks, B3 gates, and a numbered list of proposed edits
to PARITY/architecture/contract (proposed, **not applied**).

Evidence tags are the architecture document's own: `[VERIFIED]` = checked against published metadata,
a source file or a spec, and the check is named; `[MEASURED]` = a number produced by a command on this
machine and quoted with the command; `[PAIR]` = read from a source document, path cited; `[INFERENCE]`
= engineering judgement from the evidence; `[PLANNED]` = decided but not yet true of code;
`[UNVERIFIED]` = assumed and must be discharged at the B3 gate named.

**Reference convention.** An unqualified `§n.m` is `docs/rebuild-core-architecture.md`. "Old repo"
means `D:\ai projects\storytold\_research\codedon` (read-only for this research; its own `AGENTS.md`
forbids edits under it and treats payloads as data). "New repo" is `D:\ai projects\storytold\codedon`
at scaffold step 10 + phase B1. `crates/…`, `docs/…` and `contract/…` are new-repo paths at
2026-12-02. The old product's user-facing contract lives in its `docs/{rust-engine,workflows,sandbox,
gpui}.md`; its code is cited under `_research/codedon/engine/src/…`.

---

## 0. The stack in one page

| layer | chosen | version (2026-12-02) | licence | why in one line |
| --- | --- | --- | --- | --- |
| job state machine | **`JobPhase` + `interrupted`, plus a persisted `cancel_requested` flag** — one closed vocabulary shared by model, DB, events and UI | contract revision 9 (additive: one enum value) | MIT OR Apache-2.0 | §2.4 already requires `interrupted`; the shipped model has only `queued/running/succeeded/failed/cancelled` (defect D1) and a last-write-wins row cannot express "cancelling…" without inventing a second state machine |
| job runner | **`tokio::process` (argv only) + a per-job Windows Job Object (`win32job`) / Unix process group (`rustix`)** — the guard the step-8/10 code already ships, generalised into `codedon-jobs` | `tokio =1.54.1`, `win32job =2.1.0`, `rustix =1.1.6` (all already pinned) | MIT / MIT OR Apache-2.0 / Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT (rustix) | measured: `win32job` create 14–17 µs + assign 25 µs, spawn 4.4–4.8 ms; `process-wrap`'s job wrapper measured **+128 ms per spawn** (its thread-snapshot resume) — a 26× regression for no product gain (§4.2) |
| tree kill / cancellation | **drop/close the Job Object (kill-on-close)** on Windows; **`kill_process_group(SIGTERM)` then `SIGKILL`** on Unix; bounded fallback `taskkill /T /F` on the leader pid when the job path could not be applied; one `CancellationToken` per job | — | — | measured: drop-job → leader settled in **0 ms**, the grandchild never wrote its marker; the same for `process-wrap`'s `start_kill` — so the semantics are real, and the cheap guard delivers them |
| log storage | **`<data-dir>/logs/jobs/<job-id>.log`, cap 500 KB, truncation marker, tail API 1,000 lines / 256 KiB, `job_logs_meta` row** | — | — | the old numbers (500 KB / 300 lines / 200 rows) are the product rule; B3 keeps the file cap and raises only the *read* tail so the Jobs panel is usable, with `truncated` reported |
| job durability | **extend `jobs` + `job_logs_meta` by migration `0002_jobs_workflows.sql`; phase transitions are Tier-0 (commit before the event/callback); startup reconciliation marks `queued|running → interrupted`** | `rusqlite 0.43.0` bundled (already) | MIT | the storage step's tables are minimal (`id, workspace_id, kind, phase, created_at, updated_at, payload`) and the old engine's honest rules (interrupted, 200-row retention, redacted argv) are already architecture text |
| concurrency | **global `jobs.max_running` default 4, checks 2, workflow runs 4, one active run per definition;** FIFO, no preemption; caps reported in `/v1/health` | settings key | — | one user's machine; 2 concurrent jobs (old default) serialises the IDE, unbounded forks Defender; interactive (`check`) is admitted ahead of background kinds |
| workflow DSL | **`workflow/2` JSON** (definitions are repo/app files, loaded and validated; no request body ever defines a workflow), **validated DAG via `needs`**, typed templates with an ancestor rule, six executors: `route`, `tool`, `command`, `notify`, `check`, `gate` | `serde_json =1.0.154` (already) | MIT OR Apache-2.0 | JSON is already the wire format and needs no new dependency; YAML is rejected because `serde_yaml` has been deprecated since 2024-03 (§2.2); a DAG is a strict improvement over the old "only earlier steps" rule while keeping "a cycle cannot be expressed" |
| workflow durability | **`workflow_runs` + `workflow_run_steps` + `workflow_gates`; step results/artifacts checkpointed; resume only when every unfinished step is `resume:"safe"`, otherwise `409 workflow_resume_unsafe` with the restart option** | new tables, migration 0002 | — | closes the old "no resume" gap honestly: a `command` step may have side effects, so blindly replaying it would be a lie; the gate/notify/read-only steps are safe by construction |
| gates / human approval | **pre-run `confirm` (ported) + a durable mid-run `gate` step** with an approval record bound to `{run_id, step_id, definition_sha256, inputs_sha256, nonce}`, a TTL (24 h), a deny reason, and no "always allow" | — | — | approvals are records bound to action parameters, not prose (§6.4's fail-closed rule); a gate is engine state, so it survives a restart and a UI reload |
| workflow receipts | **`workflow-receipt/1`, ported, plus additive `gates`, `resume`, `engine.contract_revision`, `artifacts[].mode`** — **not** `receipt/2` | new fields | MIT OR Apache-2.0 | a run record is not a claim/verdict; forcing it through `codedon-receipt`'s verdict engine would make "verified/partial" mean two things (A6). The old receipt shape is already the UI contract and is reproducible at the artifact level |
| check runner | **`check` job kind for cargo `check`/`test`/`clippy`**: `cargo … --message-format=json` for diagnostics, libtest text parser for `test`; caps 1,200 diagnostics / 4 MiB output / 600 s; 30 s result cache; result stored as `check-result/1` in the job row | cargo (invoked) | GPL-2.0 (git) / Apache-2.0 (cargo) — invoked, never linked | the old engine's `/api/check` contract (pass/fail/error, 1-based file/line/col, dedupe, capped output) is what the Problems UI parses; **multi-language task detection stays in B5** (PARITY's `tools` row) |
| sandbox staging | **git worktree at `HEAD` + dirty overlay, else bounded copy; reflink attempt per file then copy; `stage.json` in the stage dir is truth, a `sandbox_stages` row is the index** | `git` invoked; `ignore =0.4.35`; optional `reflink-copy =0.1.33` | GPL-2.0 (git, invoked) / MIT OR Apache-2.0 | worktree gives exact HEAD content cheaply and `git` is already an argv dependency; the dirty overlay makes the stage match what the user sees; hardlinks are rejected because a write in the stage would mutate the real root |
| apply/discard | **validate-all-then-write-all**: every path's realpath/secret/binary/size/VCS check and root SHA-256 precondition runs first, then same-directory atomic replaces with a per-file backup, rollback on any write failure; deletions only when the root still matches the baseline; dirty-root and concurrent-edit refusals; **discard/never touch the root** | `atomic-write-file 0.3.1`, `sha2 0.11.3`, `similar 3.2.1` (all already pinned) | BSD-3-Clause / MIT OR Apache-2.0 / Apache-2.0 | the shipped `apply_stage` writes without a stale check (§3.3 D5) — that is a data-loss path; the old engine's preconditions are the correct spec |
| probe | **six measured rows, produced by real bounded children; the tier is derived from the rows, never configured; a `record` row passes by being recorded** — wiring the same rows the step-10 contract already ships | — | — | the shipped probe hard-codes `outside_write_os`/`process_limit`/`memory_limit` and derives the tier from `cfg!(windows)` (§3.3 D7); a probe that is not measured is a claim |
| OS backends | **t1 `staged` (all), t2 `staged+job` (Windows, working-set cap only, recorded), t3/t4 unavailable with reasons; AppContainer/sandbox-exec remain the step-12 out-of-workspace helper**; macOS `sandbox-exec` presence is probed at runtime | — | — | `unsafe_code = "forbid"` cannot be overridden in a workspace crate; `rappct 0.13.3` still passes a non-null capability pointer with count 0 (source-verified), so the empty-capability (network-denied) launch needs the direct attribute list a helper owns |
| fs confinement | **one `codedon-core::confine` module** (canonical containment, symlink/junction refusal, VCS/`.codedon` refusal, secret classifier, caps) reused by the workspace fs boundary, the ACP `fs/*` gate and stage apply | core (existing) + a refactor | MIT OR Apache-2.0 | three resolvers exist today (`boundary.rs`, `agents/fs_gate.rs`, `agents/sandbox.rs`) and they disagree about symlinks and error codes; B3 makes it one tested function |
| events | **SSE types added (additive): `job.phase`, `job.log_meta`, `workflow.run`, `workflow.gate`, `check.finished`, `stage.changed`** | contract revision 9 | — | the UI must never merge state locally (step-10 rule); polling stays only for the bounded log tail |
| contract | **schema revision 9** (additive): job/workflow/check/stage routes, `interrupted` phase, events, ~24 error codes, bindings regen | `/v1` | — | the golden/bless gate is the mechanism; no breaking change |
| UI | **React 19.3.1 + `react-aria-components` 1.22.1 (pin kept; current 1.23.0) + existing `@tanstack/react-virtual` for logs**; four surfaces: Jobs, Problems (checks), Workflows, Changes | pinned | MIT / Apache-2.0 | all four are RAC `Table`/`ListBox`/`Tab`/`Dialog`/`Disclosure` work; no new UI dependency |
| tests | Vitest 5.1.2 + Playwright 1.65.2 + `@axe-core/playwright` 4.14.1 (pinned), contract fixtures at the invoke boundary, plus the V5 real-app scenario | pinned | MIT / Apache-2.0 | the step-6/7/9/10 pattern; B3's new state machines are pure view-models first |

**Three findings that change decisions rather than confirm them** (expanded in §4.2, §6.3, §5.4):

1. **The obvious modern crate is the wrong one here: `process-wrap 11.0.0` is rejected on a measured
   cost, not on taste.** Its `JobObject` wrapper creates a completion port, creates the process
   `CREATE_SUSPENDED`, enumerates every system thread through a Toolhelp snapshot to resume it, and
   waits for the job to empty. Measured on this host: **plain spawn 4.4–4.8 ms; the same command under
   `process-wrap` 126–149 ms (+~128 ms)**. The semantics it adds are real (its `wait` returned only
   after a 2 s grandchild finished, and `start_kill` killed the tree in 0 ms), but the product's job
   completion is *leader exit* (a task may legitimately leave a server running), and the existing
   `win32job` guard delivers tree kill in 0 ms for 40 µs of setup. So B3 keeps `tokio::process` +
   `win32job`/`rustix` and adds no dependency at all; the measured latency is recorded here so the
   choice is not re-litigated on reputation.
2. **B3 must not claim network denial, and the reason is a source-level defect in `rappct` 0.13.3,
   not laziness.** The empty-capability AppContainer launch (the only way to deny sockets) still builds
   `SECURITY_CAPABILITIES { Capabilities: caps.as_ptr(), CapabilityCount: 0 }` with a **non-null**
   pointer (`rappct-0.13.3/src/ffi/sec_caps.rs:29-34`, read 2026-12-02); `CreateProcessW` rejects that
   with `E_INVALIDARG` — the old repo measured exactly this and hand-built the attribute list. The
   helper therefore stays an out-of-workspace artifact (step 12) with direct `windows =0.101.0` FFI;
   B3's job is to make the t2 probe *measured* and to stop the probe/tier machinery from asserting
   limits it did not apply.
3. **A worktree is not always faster than a copy, and the stage must include uncommitted edits.**
   Measured: 2,000 small files → worktree add 1.67 s vs copy 1.50 s; 50 × 4 MiB (200 MiB) → worktree
   add 0.39 s vs copy 0.15 s (warm cache, NTFS). File count dominates small trees; content bytes
   dominate large ones; Windows Defender makes both noisy. The old engine's "worktree at HEAD, dirty
   edits not copied" rule is therefore both *not* automatically the fast path and *wrong for the user*
   (the agent sees an older tree than the editor). B3 creates a worktree at `HEAD` and then **overlays
   every path that differs from `HEAD` (modified/added/deleted)** into the stage, recording the root
   SHA-256 baseline for those paths; apply then preconditions on that baseline. This keeps worktree
   creation cheap, makes the stage equal to the working tree, and turns the old `root_was_dirty`
   refusal into a normal precondition check.

---

## 1. Method

1. Read the governing documents: `docs/PARITY.md` (B3 row + no-cut gate), `docs/DECISIONS.md`,
   §2.4 (crash/restart table), §2.6 (workspace tenancy), §3.1–§3.5 (crates, DAG, ADRs), §6.2–§6.4
   (session/sandbox/approvals), §7.5 (computer-use safety tiers), §8.1–§8.7 (files, SQLite
   write-behind, logs, receipts, ADRs), §10 (V1–V8), §12.1/§12.2 (dependency table, exclusions),
   §13 (ADR index), §14 (steps 5, 5b, 10) and §13's P6/P7.
2. Read the step-4/5/10 research records for the storage, core-fs and agent stacks:
   `docs/research/step-4-storage-stack.md` (write-behind, Tier-0, schema rules),
   `docs/research/step-5-core-fs-stack.md` (§12 git, §13 jobs boundary),
   `docs/research/step-10-agent-stack.md` (§7 sandbox tiers, §7.3 Windows, §7.5 macOS, §7.6 probe,
   §7.7 staged copies) and `docs/scaffold-step10-evidence.md` §5/§13 (what the shipped probe/tier
   actually claims).
3. Read the new repo's seams: `crates/model/src/{job.rs,agent.rs}`,
   `crates/storage/migrations/0001_init.sql` (jobs/job_logs_meta), `crates/storage/src/write.rs`
   (`JobRecord`/`JobLogMetaRecord`, Tier-0 rules), `crates/agents/src/{sandbox.rs,spawn.rs,fs_gate.rs,
   service.rs}`, `crates/core/src/{boundary.rs,secret.rs}`, `crates/engine/src/agents.rs`,
   `crates/api/src/routes.rs` (agent routes; no job/workflow/check routes),
   `contract/v1/{VERSION,CHANGELOG.md,README.md}` and `docs/scaffold-step10-evidence.md`.
   **No new-repo file was modified.**
4. Read the old product's semantics and code (read-only): `docs/workflows.md`, `docs/sandbox.md`,
   `docs/rust-engine.md` §Sandbox stage engine / §Workflow engine / §Durable job table / §Security
   parity, `docs/gpui.md` (Output Jobs channel, Workflows surface, Agent Changes tab, probe table),
   `_research/codedon/engine/src/{jobs.rs,process.rs,workflows.rs,stages.rs,check.rs,tasks.rs}` and
   `_research/codedon/engine/tests/{jobs_durable.rs,stage_engine.rs,workflows.rs}`; plus the old
   `tooling/workflows/*.json` definitions and `tools/sandbox-spawn` design notes in `docs/sandbox.md`.
5. Queried current publication state (2026-12-02) for every candidate: crates.io API
   (`process-wrap`, `command-group`, `process_control`, `duct`, `xshell`, `win32job`, `rustix`,
   `reflink-copy`, `rappct`, `cargo_metadata`, `toml`, `serde_yaml`), downloaded and read the
   `process-wrap 11.0.0` and `rappct 0.13.3` sources, and read the shipped `win32job 2.1.0` source in
   the local registry.
6. Measured on this host (Windows 11, 24 logical cores, NTFS, Defender active) with throwaway code in
   `%TEMP%` — no repository or product file touched: job-spawn/guard latency for
   `tokio::process`, `win32job` and `process-wrap JobObject`; tree-kill with a real grandchild and a
   marker file; stage copy/worktree cost for 2,000×64 KiB and 50×4 MiB trees; repository file/byte
   counts for the three checkouts. Commands and numbers are in §11.
7. Cross-checked external facts that are not crates: Apple's `sandbox-exec` deprecation status on
   current macOS (Web, see §16) and Windows block-cloning/reflink support (ReFS-only, not NTFS), so
   the sandbox/copy statements do not overclaim.

---

## 2. Version table

### 2.1 Chosen (all inside the new repo's existing policy unless marked "new")

| component | version (2026-12-02) | licence | status | evidence |
| --- | --- | --- | --- | --- |
| `tokio` (`process`, `sync`, `time`, `io-util`) | `=1.54.1` | MIT | already pinned | `Cargo.toml` step-3 block |
| `win32job` | `=2.1.0` (crates.io updated 2026-11-10) | MIT OR Apache-2.0 | already pinned (step 8) | `Cargo.toml`; source read: kill-on-close + working-set only, `Job::assign_process`/`query`/`set` |
| `rustix` (`process`) | `=1.1.6` (2026-10-27) | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | already pinned (step 8) | `Cargo.toml`; crates.io API |
| `serde_json` | `=1.0.154` | MIT OR Apache-2.0 | already pinned | workspace deps |
| `similar` | `=3.2.1` | **Apache-2.0 only** (the architecture's "OR MIT" line is wrong for 3.x; Apache-2.0 is allow-listed) | already pinned (step 7) | step-7 research E62 |
| `sha2` | `=0.11.3` | MIT OR Apache-2.0 | already pinned | step 4/5 |
| `atomic-write-file` | `=0.3.1` | BSD-3-Clause | already pinned | step 4/5 |
| `ignore` | `=0.4.35` | Unlicense OR MIT | already pinned | step 5 walker (`IgnoreProfile::index` is the same walker a stage copy must use) |
| `reflink-copy` | `=0.1.33` (2026-11-14) | MIT/Apache-2.0 | **new, optional** | crates.io API; `check_reflink_support` probes per volume; macOS APFS clonefile supported, Windows ReFS block cloning supported, NTFS not |
| `tempfile` | `=3.27.0` (dev only) | MIT OR Apache-2.0 | already pinned | tests |
| React / RAC / virtualiser | `19.3.1` / `react-aria-components =1.22.1` / `@tanstack/react-virtual =3.14.31` | MIT / Apache-2.0 / MIT | already pinned | step 6 + B2 research §2.1 |
| Vitest / Playwright / axe | `5.1.2` / `1.65.2` / `4.14.1` | MIT / Apache-2.0 / MPL-2.0 (dev-only, written exception) | already pinned | step 6 |

`process-wrap 11.0.0` is **not** in the chosen table; it is the most important rejection (§2.2, §4.2).

### 2.2 Evaluated and rejected, or explicitly deferred

| candidate | version / date | licence | verdict | reason (evidence) |
| --- | --- | --- | --- | --- |
| **`process-wrap`** | 11.0.0, 2026-11-24; MSRV 1.88, edition 2024 | Apache-2.0 OR MIT | **reject for the job runner** | Measured **+128 ms per spawn** on Windows (its `JobObject` wrapper creates a completion port, `CREATE_SUSPENDED`, a system-wide Toolhelp thread snapshot and a resume); plain 4.4–4.8 ms vs wrapped 126–149 ms (§11). Its job-empty `wait` and `start_kill` semantics are correct (measured 2,789 ms for a 2 s grandchild; kill in 0 ms) but the product's job completion is leader-exit, and `win32job` gives the kill in 0 ms for 40 µs. It would also add **zero** new components (deps `futures 0.3.30`, `indexmap 2.9`, `windows 0.62.2`, `tokio 1.38.2` are all already in `Cargo.lock`), so the rejection is purely behavioural. *Deferred, not banned:* re-evaluate if an upstream option removes the thread snapshot, or for a helper/daemon where 128 ms is irrelevant. |
| `command-group` | 5.0.1, 2023-11-18 (no release in 3 years) | Apache-2.0 OR MIT | reject | The predecessor of `process-wrap`; stale (winapi 0.3), no `CREATE_SUSPENDED` assignment fix, no job-empty wait. Already rejected in step-5/10 research; nothing changed. |
| `process_control` | 5.2.0, 2025-09-06 | MIT OR Apache-2.0 | reject | Synchronous (`std::process`) API built around timeouts; no async, no job objects, no log streaming. The job runner is async and needs a cancellable tree. |
| `duct` | 1.1.2, 2026-09-03 | MIT | reject | Sync pipeline composition (`cmd().pipe(cmd())`); no tree kill, no job object, no async cancellation. The product forbids shell pipelines (W3) and the runner needs one argv child + streams. |
| `xshell` | 0.2.7, 2024-11-16 (0.3.0-pre.2 pre-release) | MIT OR Apache-2.0 | reject | A build-script DSL (`cmd!`), not a supervised runner: no cancellation tree, no limits, no structured state. Using it would put a shell-ish surface in a product whose rule is "no interpreted runtime, argv only". |
| `serde_yaml` | 0.9.34+deprecated, 2024-03-25 | MIT OR Apache-2.0 | reject | Published as **deprecated** by its own author (`+deprecated` in the version) and unmaintained since 2024-03. A workflow format with a dead parser is a support liability; JSON is already the wire format. |
| `toml` for workflows | 1.2.3+spec-1.1.0, 2026-11-25 | MIT OR Apache-2.0 | not used here | TOML is fine for config (and B5 task/`tasks.json` work), but a workflow is a nested data document the UI round-trips; JSON keeps one representation and no new semantics. `toml` stays available to the workspace (it is already transitive). |
| `rappct` (AppContainer) | 0.13.3, 2025-10-23; MSRV 1.90 | MIT | **reject for B3; accept as step-12 helper helper-library** | Source read 2026-12-02: its empty-capability launch still sets `Capabilities` to a non-null slice pointer with `CapabilityCount: 0` (`src/ffi/sec_caps.rs:29-34`), which `CreateProcessW` rejects with `E_INVALIDARG` (the old repo measured this). Its `JobLimits` also lacks process-count/per-process-CPU (memory + CPU **rate** + kill-on-close only). It remains the right crate for profile/ACL management in the step-12 helper; the helper builds `SECURITY_CAPABILITIES` itself with `windows =0.101.0`. |
| `win32job` for full limits | 2.1.0 | MIT OR Apache-2.0 | keep for kill-on-close, reject for limits | Source read: `ExtendedLimitInfo` exposes only kill-on-close, working set, breakaway, priority/scheduling/affinity; **not** `JOB_OBJECT_LIMIT_ACTIVE_PROCESS`, job/process memory or per-process CPU. Every session/limitation string that claims otherwise is already corrected in step-10 evidence; B3 keeps that correction and records the limits as `record`, never `limited`. |
| `cargo_metadata` | 0.23.1, 2025-11-12 | MIT | not needed | The check runner only needs the manifest directory (a `Cargo.toml` walk) and cargo's own `--message-format=json`; `cargo metadata` would execute cargo a second time and add a dependency for nothing. B5 can revisit for task detection. |
| `jsonschema` / a schema crate | — | — | not used | Workflow validation is a typed deserializer plus ~600 lines of domain checks with exact messages and a stable code per rule (the old engine's shape). A generic schema validator would not enforce `needs`-ancestor or argv/cwd policy. |
| `duct`/`xshell`/`command-group` as dev helpers | — | — | no | Nothing in the test suite needs a process library; fakes are real binaries (V3). |
| AppContainer/sandbox-exec in B3 | — | — | **deferred to step 12** | `unsafe_code = "forbid"` is workspace-wide and `forbid` cannot be overridden; the t3 helper is a signed out-of-workspace artifact (step-10 research §7.3). B3 ships t1/t2 with measured probes. |

### 2.3 What is *not* a version question

- Whether a workflow **is** a DAG with `needs` or the old "earlier steps only" linear list.
- Whether a gate is a pre-run confirm, a mid-run pause, or both.
- Whether the workflow receipt is a `receipt/2` claim or its own run record.
- What "interrupted" means for a run/step/job and whether `retry` is allowed on it.
- Whether the probe derives the tier from measured rows or from `cfg!`.
- What the UI may claim about network/process containment.

These are decided in §4–§8; they are semantic, not dependency, choices.

---

## 3. What exists today, and what B3 has to change

### 3.1 Baseline (honest)

- **Jobs: vocabulary and tables only.** `crates/model/src/job.rs` defines
  `JobPhase = queued|running|succeeded|failed|cancelled`; `0001_init.sql` has a five-column `jobs`
  table (`id, workspace_id, kind, phase, created_at, updated_at, payload`) and `job_logs_meta`
  (`job_id, log_path, bytes, truncated, updated_at`); `write.rs` can upsert both. There is **no job
  runner, no job log directory, no job routes, no concurrency cap, no redaction module and no
  recovery path**. Step 5's gate explicitly excluded jobs (step-5 research §13), step-5b was never
  built, and step-10 evidence records "the step-5b job runner does not exist" (§13).
- **Workflows, gates, checks: nothing.** No definitions, model types, routes, receipts or UI.
- **Sandbox: a staged *copy* with a naive apply.** `crates/agents/src/sandbox.rs` copies the tree
  (50k files / 200 MiB caps, skips `.git`/`node_modules`/`target`/`.venv`, refuses symlinks), computes
  changed paths by hashing stage vs root, and applies by writing each changed file; `Stage` lives in
  the session's in-memory runtime only (`service.rs`), diff returns only
  `AgentStageResponse { changed: [paths], stage }`, and no stage registry/list/refresh route exists.
- **Probe: partly asserted.** `probe()` writes real rows for `stage_write` and
  `outside_write_engine`, does a real control TCP connect for `network`, but `outside_write_os`,
  `process_limit` and `memory_limit` are **string literals** (`"record"`, `"limited"`), and the tier is
  `cfg!(windows) && job_available()` rather than derived from the rows (§3.3 D7).
- **UI: no Jobs, Workflows, Problems or Changes surfaces.**

### 3.2 What the old product's contract requires (the spec source)

- Jobs: `GET /api/jobs` (list, newest first, status filter, limit ≤ 500), `GET /api/jobs/<id>` (status,
  bounded log tail, result, error, elapsed, download URL), `POST /api/jobs/<id>/cancel` (409 once
  settled), `POST /api/jobs/<id>/retry` (new job, `retried_from`); six statuses including
  `interrupted`; "raw argv never returned"; 500 KB log cap; 200 rows per tenant; interrupted rows are
  refused by retry because "the previous work is unknown" `[PAIR docs/rust-engine.md §Durable job
  table, docs/studio.md §Jobs]`.
- Workflows: five routes (definitions, run, runs, run detail, cancel), `workflow/1` definitions
  validated at load, templating, four executors (`tool`/`route`/`command`/`notify`), per-step state,
  SHA-256 artifact list, `workflow-receipt/1` written on success/failure/cancel, `needs_confirmation`
  at definition level, 30 min/step, 2 h/run, four runs per tenant, failure stops the run
  `[PAIR docs/workflows.md, docs/rust-engine.md §Workflow engine]`.
- Sandbox: eight `/api/sandbox/*` stage routes (status, stage, stages, stage detail, delete,
  discard, refresh, diff, apply, probe); git-worktree-or-copy; apply preconditions `409 stale_root`
  (both hashes), `415 secret_file`, `415 binary_file`, `413 file_too_large`, `400 invalid_path`,
  `400 apply_refused`, `409 root_was_dirty`; refresh copy-only; delete/discard never touch the root;
  startup reconciliation of rows/orphan dirs; the probe table with expected/observed/pass rows
  `[PAIR docs/sandbox.md §API summary, §Staged workspaces]`.
- Checks: `POST /api/check {root, kind?, package?}` → `{status, exit_code, duration_ms,
  diagnostics[], summary, output_tail, truncated, timeout_s, cached}`; rustc JSON for check/clippy,
  plain cargo text for test; 1,200 diagnostics; 600 s; 30 s cache; runs as the engine user with no
  sandbox `[PAIR docs/studio.md §Routes]`.
- UI: the old Output dock's **Jobs** channel (list + detail + Cancel job), the **Workflows** surface
  (definitions, run timeline, log tails, artifacts, receipt path, cancel, history), the **Changes**
  tab (staged files/hunks, per-file marks, Apply to workspace / Discard, probe table, untouched
  warning), and the Problems panel fed by `/api/check` `[PAIR docs/gpui.md]`.

### 3.3 Defects found in the shipped path (each becomes a B3 gate)

| id | defect | evidence | consequence |
| --- | --- | --- | --- |
| **D1** | `JobPhase` has no `interrupted` | `crates/model/src/job.rs`; §2.4 requires it | a killed engine cannot honestly mark work; the UI would have to invent a phase |
| **D2** | `jobs` lacks `started_at/finished_at/exit_code/result/error/cancel_requested/argv_redacted/log_path/retried_from/label`; `job_logs_meta` has no read API | `0001_init.sql:60-78` | no durable job list/detail/retry/cancel; the old rules are unimplementable on the current schema |
| **D3** | no runner, no caps, no tree-kill, no log files, no recovery | step-10 evidence §13; §2.4 | nothing to render, nothing to cancel; a quarantined engine can leave orphan processes |
| **D4** | `Stage` is memory-only; stage dirs under `<data>/stages/` are never reaped | `crates/agents/src/sandbox.rs:53-75`, `service.rs` runtime | every engine restart leaks a tree; no stage list/history; Changes can only be session-scoped |
| **D5** | `apply_stage` writes without any root precondition, secret/binary check or all-or-nothing semantics | `sandbox.rs:212-257` | **data loss**: a root edited after staging is silently overwritten; a mid-apply failure leaves a mixed tree |
| **D6** | diff returns paths only (no patch/hunk/status); no stage registry/list | `AgentStageResponse` golden; `service.rs:928-939` | the Changes UI cannot show a reviewable diff; old parity requires patches + hunks |
| **D7** | probe rows `outside_write_os`/`process_limit`/`memory_limit` are literals; tier from `cfg!`, not rows | `sandbox.rs:357-433` | the probe is a claim, not evidence; a badge can disagree with reality |
| **D8** | no job log dir/cap/tail/retention | §8.1 lists `logs/jobs/`; nothing writes it | unbounded child output would be unbounded memory or lost output |
| **D9** | no job/workflow/check/stage events on the bus | `crates/api/src/routes.rs`, event vocabulary | the UI would poll ad hoc and merge state locally (forbidden) |
| **D10** | no workflow/check/run/gate vocabulary or receipt shape | — | the whole phase is unrepresentable |
| **D11** | no concurrency governor anywhere | — | N parallel `cargo test` runs will thrash the machine |
| **D12** | no argv/env redaction module; the old heuristic lives only in the old repo | `_research/codedon/engine/src/jobs.rs:161-266` | argv can leak tokens into the DB/logs/UI |

### 3.4 What B3 does **not** have to build

- Multi-tenant quotas/tokens (P9: single user, `workspace_id` only).
- A second git implementation (`git2`/`gix` forbidden by §12.1; git is invoked argv-only).
- Shell task DSL (W3; no interpreted runtime).
- AppContainer/sandbox-exec (step 12).
- Computer-use receipts, DAP or packaging.
- A general task detector for npm/pytest/make (B5; PARITY's `tools` row) — but the check runner must
  be generic enough that B5 only adds *detection* and parsers, not a second runner.
- A user-defined workflow editor: definitions are files (old rule, kept) — see §5.2.

---

## 4. Jobs

### 4.1 State machine (one vocabulary, five phases + a flag)

```
            claim slot               child settles 0 / non-zero
  queued ─────────────► running ─────────────► succeeded | failed
    │                     │  │
    │ cancel              │  └── cancel requested (flag persisted) ──► cancelled
    │                     └── engine stops ────────────────────────────► interrupted  (recovery only)
    └── engine stops ───────────────────────────────────────────────────► interrupted  (recovery only)
```

- `JobPhase` gains **`interrupted`** (additive contract change; §2.4 and P7 require it). Terminal:
  `succeeded|failed|cancelled|interrupted`.
- Cancellation is a **persisted flag**, not a phase: `cancel_requested` is written Tier-0 before any
  signal, the phase becomes `cancelled` only when the settled child is reaped. The UI shows
  "cancelling…" from the flag, and a crash between request and settle still recovers as
  `interrupted` (never "cancelled", never "succeeded").
- `interrupted` is **only** created by startup reconciliation, never by a normal transition; `retry`
  refuses it (`409 job_not_retryable` + `retryable:["failed","cancelled"]`) because the previous work
  is unknown — the old rule, kept.
- A **native/in-process job** (no child: workflow runner, index rebuild) uses the same row with
  `argv_redacted = null` and `kind_detail:"native"`, is inserted `running` directly, and `retry`
  refuses it with the reason (`the work is re-started from its own route`).
- `succeeded` is never written because a child exited 0 if its log could not be flushed/closed —
  the log-meta row is written before the phase transition (same transaction when possible).

### 4.2 Runner and guard (the measured decision)

| concern | decision | evidence |
| --- | --- | --- |
| spawn | `tokio::process::Command`, program + argv list only, `stdin` null/closed, `stdout`+`stderr` piped, `cwd` resolved and confined (§9), `env` allowlist (§9), Windows `.cmd/.bat` through `COMSPEC /c` with the argv kept a list | the shipped `agents::spawn` rule; old `process.rs` rule `[PAIR docs/rust-engine.md §Security parity]` |
| tree guard | Windows: `win32job` Job Object per job with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, assigned immediately after spawn (the documented µs race); Unix: `process_group(0)` + `rustix::process::kill_process_group` | measured cost in §11: create 14–17 µs, assign 25 µs, spawn 4.4–4.8 ms; kill-on-close → leader settled 0 ms, grandchild marker never written |
| why not `process-wrap` | measured **+128 ms per spawn**; its `JobObject` wrapper creates a completion port and enumerates all system threads to resume a `CREATE_SUSPENDED` child; its job-empty wait also changes completion semantics (a task that starts a long-lived server would never finish) | §2.2, §11 |
| why not `taskkill /T` as the primary | a second process, a race, and it fails to kill a tree whose intermediate parents already exited; keep it only as the bounded fallback if the job handle could not be created | old `process.rs` used it as primary; B3 uses it as fallback |
| completion | **leader exit settles the job**; stragglers are *not* killed (a task may launch a dev server). On settle: clear kill-on-close (`query_extended_limit_info` → `clear_limits` → `set_extended_limit_info`) then drop the job handle, so descendants survive a natural completion; on cancel/timeout/shutdown keep the flag and drop the job (kills the tree) | old semantics; source read of `win32job::ExtendedLimitInfo` |
| timeout | wall clock per kind (task 30 min, check 10 min, workflow step 30 min, run 2 h); at the deadline: close the guard, wait 2 s, `SIGKILL`/job-drop, settle as `failed` with `error:"timeout"` and `result.timed_out:true` | old engine's `TASK_TIMEOUT`/`CHECK_TIMEOUT_S` |
| pre-cancel | a `CancellationToken` is checked before spawn, after spawn (before writing the running transition) and at each stream read; a cancel that lands between the check and the insert leaves a `cancelled` row with no child | the step-10 pre-cancel rule, applied to jobs |
| streams | reader tasks per stream, 8 KiB chunks, line-oriented log appender with a per-line cap (8 KiB, escaped control bytes), `dropped_bytes` counted; the job's log file writer is a single owner with `bytes/truncated` meta | old `read_capped` + `MAX_LOG_BYTES` |

### 4.3 Logs, retention, redaction

- Path: `<data-dir>/logs/jobs/<job-id>.log` (§8.1 already names it); one file per job; `job_logs_meta`
  row updated on every flush (250 ms coalesced) and Tier-0 on settle.
- Cap: **500,000 bytes** kept (old rule). On crossing, rewrite the file with the newest ~400 KB and a
  first line `[codedon] log cap reached; older lines dropped`, set `truncated=1`; never truncate
  mid-UTF-8 (drop to the previous newline). API returns the last `lines` (default 300, max 1,000,
  ≤256 KiB) plus `log_lines`, `log_truncated`, `log_path`.
- Retention: 200 rows per workspace; pruning deletes the oldest **completed** rows with their log
  files; startup deletes orphan log files whose row is gone; worst case 200 × 500 KB = 100 MB bounded.
- **Redaction** (`codedon-jobs::redact`, pure, property-tested):
  - argv: mask the value of a closed flag list (`--token`, `--password`, `--passwd`, `--secret`,
    `--api-key`, `--apikey`, `--auth`, `--access-token`, `--client-secret`, `-p` only when the command
    is a known credential-taking tool — never guessed for `cargo`/`git`), mask `NAME=value` where the
    name matches the secret classifier's assignment rules, mask userinfo in URLs
    (`scheme://user:pass@`), keep everything else verbatim.
  - env: **names only** are ever stored/returned; values are never logged, never in the row, never in
    a receipt.
  - storage policy: the row stores `argv_redacted` **always**; the raw argv is kept **only if
    redaction did not change anything** (then `retry` works). A job whose argv needed masking has
    `retryable:false` with `reason:"argv_redacted"` — retry is not allowed to ask the user to retype a
    secret, and we do not persist one (§8.4: no secret in SQLite).
- Log content from a child is untrusted: control characters are escaped for display; the UI never
  interprets ANSI (a viewer toggle that strips ANSI is a display transform over the raw file).
- Log tail polling: `GET /v1/jobs/{id}/log?offset=<byte>&max=65536` returns `{data(base64), next_offset,
  eof, truncated}`; the panel polls at 500 ms only while its log pane is open. No per-line SSE.

### 4.4 Durability, recovery, retry

- Migration `0002_jobs_workflows.sql` (additive; forward-only; snapshot before apply by the step-4
  runner) adds the columns/tables listed in §3.3 D2 and D10, plus indexes
  `jobs(phase, kind, updated_at)` and `jobs(workspace_id, created_at)`.
- **Tier-0** (step-4 rule): every job phase transition, `cancel_requested`, the settle-time log-meta
  write and the workflow step transitions commit with `synchronous=FULL` **before** the SSE frame is
  published and before the runner's completion callback. `jobs` joins the Tier-0 list in the storage
  decision (the queue/receipt-seal precedent). Coalesced writes are acceptable only for the running
  log-meta byte counter.
- **Startup reconciliation** (before serving): every `queued|running` job → `interrupted` with
  `error:"the engine stopped before this job finished; the job was interrupted, not completed"` and
  `result:{interrupted:true, previous_phase}` + a log line; running workflow steps likewise; **no
  automatic retry**; orphaned log files pruned; stage rows without a tree dropped and trees without a
  row reaped after the grace (§6.5).
- Exit-code truth: `exit_code` is the leader's code; a signal/timeout is `null` with `error` naming it;
  `result.exit_code` is duplicated for the old UI field.
- Retry: only `failed|cancelled` **and** raw argv present; creates a new row with the same
  kind/argv/cwd/env-names, `retried_from` link, and a new id; the original row is untouched (old rule).
- Events: `job.phase {id, kind, phase, previous, exit_code?}`, `job.log_meta {id, bytes, truncated}`;

  `GET /v1/jobs` supports `status` (one of six, or `all`), `kind`, `limit` (1–500), `after` cursor
  (ULID/UUIDv7 id ordering — no offsets, so the list cannot duplicate a row while new jobs arrive).

### 4.5 Concurrency and admission

- Settings: `jobs.max_running` (default **4**), `jobs.max_running_checks` (2),
  `workflows.max_active_runs` (4), `workflows.max_active_per_definition` (1). Values are clamped and
  reported in `/v1/health` (`core.jobs {running, queued, running_by_kind}`).
- Admission: FIFO by creation, except **interactive kinds** (`check`, `task`, `git`) are admitted before
  background kinds (`workflow`, `library`, `index`) so a queued library build cannot starve Run Check.
  No preemption, no priority inversion: a running job is never paused to admit another.
- Queue is in memory + rows; a queued job at crash becomes `interrupted` (honest: it never started).
- The old workflow deadlock guard (`workflow_queue_deadlock`) is unnecessary: workflows run as native
  jobs (workflow-runner task) and never occupy an argv slot while waiting for a `route` step; a
  workflow's `command` steps do occupy slots, and the 4-run cap bounds the fan-in.

### 4.6 Routes and contract (revision 9, additive)

| method/path | meaning |
| --- | --- |
| `GET /v1/jobs?status=&kind=&limit=&after=` | list, newest first; `interrupted` selectable |
| `GET /v1/jobs/{id}` | row: kind, label, phase, `cancel_requested`, created/started/finished/duration, exit_code, error, `result`, `retryable`, `retried_from`, redacted argv (as a list of strings), cwd root label, log meta |
| `POST /v1/jobs/{id}/cancel` | 202 when `queued|running`; 409 `job_not_cancellable` with the settled phase otherwise |
| `POST /v1/jobs/{id}/retry` | 202 new row; 409 `job_not_retryable` with `retryable`; 409 `job_argv_redacted` |
| `GET /v1/jobs/{id}/log?offset=&max=` | bounded tail/stream chunk (base64) |

Error codes added (closed vocabulary): `job_not_found`, `job_not_cancellable`, `job_not_retryable`,
`job_argv_redacted`, `job_limit`, plus `workflow_*`, `check_*`, `stage_*` from §5–§7.

---

## 5. Workflows

### 5.1 Format decision: `workflow/2` JSON, files, not request bodies

- **JSON**, parsed by `serde` with `deny_unknown_fields` at every level (an unknown field is an error,
  not silently ignored), `schema:"workflow/2"`, and a stable error code per rule
  (`unknown_field`, `bad_schema`, `duplicate_id`, `unknown_executor`, `missing_needs`,
  `needs_cycle`, `forward_reference`, `bad_template`, `bad_timeout`, `unsafe_path`, `bad_argv`, …).
- **Files, not API bodies**: loaded from (a) the app bundle's read-only `workflows/` directory
  (built-ins), (b) `<data-dir>/workflows/` (user installs, trusted by the user), (c) a trusted
  workspace's `.codedon/workflows/` (the workspace's own, reviewed like code). The old rule stays:
  **no route accepts an operator-supplied definition**. Invalid definitions are listed with all errors
  and can never run (`409 workflow_invalid`).
- Why not per-workspace "workflow as code in TS/Python": W3 (no interpreted runtime) and A6 (no
  authored verdict prose in a run); why not a visual builder in B3: the old product's own rule
  ("definitions are code") kept the safety argument small, and the UI surface is run-oriented.

### 5.2 Schema (v2, deltas from the old `workflow/1` documented in §3.2)

```
{ "schema":"workflow/2", "id":"map-and-plan", "name":"Map and plan", "description":"…",
  "inputs":[{"id":"root","type":"root","required":true}],           // root|string|bool|choice|number
  "steps":[
    {"id":"map","kind":"tool","label":"Map","needs":[],
     "tool":{"program":"node","args":["…"],"detect":["node","--version"]}, "timeout_s":1800,
     "optional":true, "resume":"safe", "produces":[{"id":"map_scan","path":"{{steps.map.result.scan_file}}"}],
     "args":{…}},
    {"id":"gate","kind":"gate","needs":["map"],"gate":{"prompt":"Review the map before planning","ttl_s":86400}},
    {"id":"summary","kind":"notify","needs":["gate"],"args":{"render":"plan","path":"plan.md"}}
  ],
  "outputs":[{"id":"plan_md","path":"{{steps.summary.produces.plan_md}}","label":"Plan"}],
  "confirm":"map-and-plan",                                          // pre-run confirm (old semantics)
  "notes":["…"] }
```

- **Validated DAG**: `needs` must name existing, distinct steps; topological sort must succeed
  (`needs_cycle` names the cycle); a template may reference only `inputs`, `root`, `run`, `workspace`
  and **ancestors of the referenced step** (compute the ancestor closure from `needs`; this preserves
  the old "a cycle cannot be expressed" property and now permits diamond DAGs).
- Executors (`kind`): `command` (argv only, `cwd` policy), `tool` (argv + detection + version
  evidence), `route` (engine service call from a **closed allowlist**), `notify` (write one document
  into the run dir with a renderer), `check` (cargo check/test/clippy), `gate` (human approval).
  `needs_confirmation` on a `tool` step is refused (old rule); the pre-run `confirm` is the only
  confirmation for a whole definition.
- Caps: argv ≤ 64 entries and ≤ 4,096 chars each; timeout 1–1,800 s (default 300); step count ≤ 64;
  outputs ≤ 32; inputs ≤ 16; `notify.path` run-relative, no `.`/`..`/absolute, no VCS/`.codedon`;
  `command.cwd` is `root|run|<template>` confined by the same resolver as apply.
- `resume`: `"safe"` (default `"restart"`) — see §5.4. `optional:true` turns a failed step into
  `skipped` with a note, never a failed run (old rule).

### 5.3 Executors

| kind | what it calls | confinement / evidence |
| --- | --- | --- |
| `command` | one argv child through the job runner's spawner (no shell; `COMSPEC /c` for `.cmd` only) | `cwd` confined; env allowlist; bounded log; receipt records the exact argv (redacted) |
| `tool` | same as `command`, plus detection: program on PATH → `<program> --version` bounded 3 s, cached 60 s; a missing tool is `skipped` if `optional`, else `failed` with `tool_missing` | detection result (status/version/source) copied into the receipt's `tools[]` |
| `route` | a **service call** through a closed registry (`RouteInvoker` trait implemented by the engine; ids like `workspace.reindex`, `git.status`, `receipt.seal`, later `projects.*`/`library.*`). The runner never constructs an HTTP request; the engine maps ids to typed service calls | allowlist is data in the engine; a service call has a bounded JSON response (≤ 1 MiB) recorded as the step result; side-effecting calls are Tier-0 |
| `notify` | native renderer writing one Markdown/JSON document into `<run>/` (renderers `plan`, `scrap-project`, `port`, `scratchpad`, `summary`); `sources` are validated templates | realpath confined to the run dir; the file is hashed into `artifacts` |
| `check` | the check runner (§7): cargo check/test/clippy with a fixed `check-plan` | result recorded as a diagnostics summary + output hash; a failing check fails the step (unless `optional`) |
| `gate` | durable pause: run → `awaiting_gate`, gate row `pending`, event, UI card; approve/deny through the API | approval bound to `{run_id, step_id, definition_sha256, inputs_sha256, nonce}`; deny requires a note; TTL default 24 h → `workflow_gate_expired`; no "allow always" |

No executor calls a model, and no executor executes a string as a shell command. The old
`safety {shell:false, argv_only:true, model_calls:0}` block is reproduced in the receipt and asserted.

### 5.4 Runs, gates, resumability (the honest part)

Run state machine: `queued → running → (awaiting_gate → running)* → succeeded|failed|cancelled`;
`interrupted` only by recovery. Step states: `pending|running|awaiting_gate|succeeded|failed|skipped|
cancelled|interrupted` (the old five plus gate/interrupted; a step row stores `started, finished,
exit, note, produces[], result_json, log_mark, attempt`).

- **Gates**: a `gate` step blocks the run durably. The gate row stores `{id, run_id, step_id,
  definition_sha256, inputs_sha256, nonce, status: pending|approved|denied|expired, decided_by?=local,
  decided_at?, note?, action_sha256}`. Approve resumes the runner; deny fails the run with
  `workflow_gate_denied` and writes the receipt. A pending gate survives an engine restart: recovery
  marks the run `interrupted`, and `POST /v1/workflows/runs/{id}/resume` either re-enters the gate
  (`awaiting_gate`, same nonce) or refuses. There is no way to "approve and not run": the decision is
  an event and a state change in one Tier-0 transaction.
- **Resume (checkpoint)**: engine restart marks the run + running step `interrupted`. Resume is
  allowed only if **every unfinished step is `resume:"safe"`** (or is a `gate`/`notify`/`route` GET —
  safe by construction); then the runner continues at the first non-settled step with prior results
  from `result_json`. Otherwise the API answers `409 workflow_resume_unsafe` with
  `unsafe_steps:[{id, reason}]` and a `restart` option that starts a **new** run with the same inputs
  (`resumed_from` link) — the old honest gap, now expressed instead of hidden. A `command`/`tool`/
  `check` step is `restart` by default because replaying a side effect is a guess; a definition author
  opts in with `resume:"safe"` (and the receipt records which steps were replayed vs re-run).
- **No circuit breaker, no retry policy** (a deliberate rejection): a workflow run is user-triggered,
  bounded (4 concurrent, 2 h) and stops on first required failure with a receipt; a breaker is a
  service-call pattern (repeated calls to a failing dependency), and an automatic retry would hide a
  non-idempotent command. Failures are visible and re-runnable. The falsifier: users repeatedly want
  automatic step retries, in which case a per-step `retry:{attempts,backoff}` is added with the same
  "safe" flag.
- **Limits**: 30 min/step (max 1,800 s), 2 h/run, 64 steps, 4 active runs, 1 active run per
  definition, artifacts ≤ 256 per run and ≤ 4 GiB total, one log file per run
  (`<run>/run.log`, cap 2 MiB) plus the job log for `command` steps (found by `log_mark`).

### 5.5 Receipts

`<data-dir>/workflows/<run-id>/receipt.json`, atomic temp+rename, written on success, failure,
cancellation and deny; schema `workflow-receipt/1` (the old shape is the UI contract) with additive
fields:

- `workflow {schema, id, name, source, definition_sha256}` — SHA-256 over the canonical JSON of the
  loaded definition (old rule).
- `run {id, root, status, created, started, finished, duration_s, job_id, resumed_from?, resume_mode?}`
  — no tenant (single user); `root` is the root label (`workspace:<id>`), not an absolute path.
- `steps[]` (public state), `artifacts[] {id, path(root-relative for run dir / absolute-confined for
  tool outputs, as old), label, bytes, sha256, mode}`, `tools[]` (detected version/source/licence),
  `commands[]` (exact argv arrays, redacted), `gates[] {step, status, decided_at, action_sha256,
  note?}`, `engine {name, version, contract_revision}`, `safety {shell:false, argv_only:true,
  model_calls:0}`, `notes[]`, `error`.
- A run receipt is **not** a `receipt/2`: it has no claim/verdict, and `codedon-receipt`'s verdict
  derivation must not be repurposed (A6). If a user wants the run as evidence, B2's dispatch/collect
  can record the receipt file as a material with a command that re-hashes it — one-way, no faked
  verdict.
- Reproducibility is artifact-level: same inputs + same tool versions → same artifact SHA-256; the
  receipt as a whole differs by run id/timestamps (old honest note, kept).

---

## 6. Sandbox: staged workspaces

### 6.1 Lifecycle and the stage record

- Location: `<data-dir>/stages/<stage-id>/tree` + `<stage-id>/stage.json` + `<stage-id>/backups/`
  (apply rollback). `<stage-id>` is `stage-<ulid>`.
- **Truth is `stage.json`** (S2: files for artifacts/records, DB for indexes): the full record with
  `{schema:"stage/1", id, root, kind:"git-worktree"|"copy", base_rev?, files, bytes, limits,
  created_at, policy, copy_mode:"worktree"|"reflink"|"copy", baseline:{path→sha256}, deleted:[paths],
  mode_map:{path→u32}, notes[], applied_at?}`. The `sandbox_stages` SQLite row is an index
  `{id, workspace_id, root_path, kind, status: ready|applying|stale|deleted, files, bytes,
  created_at, updated_at}` so the stage list is one query (no disk walk) and the registry survives a
  restart without parsing JSON per row.
- Stage creation (Rust, blocking worker):
  1. Resolve the root through the workspace registry (server-side id → realpath, trusted only).
  2. If the root is a git repo with a commit: `git worktree add --detach <tree> HEAD` (argv, 120 s
     cap, `GIT_TERMINAL_PROMPT=0`). Then **dirty overlay**: `git status --porcelain=v2 -z -uall
     --find-renames`; for each modified/added path copy the working-tree file into the stage and
     record its SHA-256 in `baseline`; for each deleted path record it in `deleted`; for each renamed
     path record old→new. This makes the stage equal the editor's view (finding 3, §0).
  3. Else: copy with the step-5 `ignore` profile (`IgnoreProfile::stage`: VCS internals,
     `.codedon`, `node_modules`, `target`, `.venv`, `vendor`, `payload`, caches) + symlink skip,
     **trying `reflink_or_copy` per file** and recording `copy_mode:"reflink"|"copy"`.
  4. Caps 200 MiB / 50,000 files (old rule) → `413 stage_too_large`; on any failure delete the
     partial stage (`stage_create_failed`).
  5. Baseline: for copy stages every copied file is hashed (the copy walker already reads it); for
     git stages only the dirty overlay + a `HEAD` manifest hash (`base_rev`); apply re-checks the
     target's SHA-256 against `baseline` for overlay paths and against `HEAD` content for
     worktree-clean paths (git can produce the old hash without a full re-hash).
- Stage policy: created by `POST /v1/stages {root, label?}` or automatically by a sandboxed agent
  session; sessions reference a stage id; a stage can outlive its session (`keep_stage`).

### 6.2 Diff

`GET /v1/stages/{id}/diff`: git stage → `git status --porcelain=v2 -z -uall --find-renames` in the
worktree + `git diff --no-color HEAD` per path; untracked → synthetic new-file patch; deletion →
deleted-file patch; rename keeps `old_path`. Copy stage → compare stage tree vs `baseline` with SHA-256
and `similar 3.2.1` line diff. Both then go through **one** patch parser producing
`FileDiff {path, old_path?, status, binary, added, removed, truncated, patch, hunks[]}` with the
documented hunk id `sha1(path\0header\0index\0worktree)` (reused from the old engine; the editor's
existing `FileDiff`/`DiffLine` contract types are reused). Caps 500 files / 2,000 hunks / 512 KiB per
patch; truncation is reported per row and at the top (`files_truncated`, `hunks_truncated`).

### 6.3 Apply (all-or-nothing) and discard

1. **Validate every selected path first, before any write** (with `path`/`decisions` filters and
   per-file `accept|skip`; anything else `400 invalid_decision`):
   - root-relative, no absolute/`..`/drive/UNC; canonical parent containment; leaf symlink/junction
     refused; VCS internals and `.codedon` refused;
   - filename/content secret classifier refuses (`415 stage_sensitive_file` with the rule id);
   - binary/non-UTF-8 refused (`415 stage_binary_file`), > 8 MiB refused (`413 file_too_large`);
   - **precondition**: current root SHA-256 == `baseline[path]` (for a clean worktree path: the stage
     content equals the HEAD blob and the root path still equals it). A mismatch is
     `409 stage_stale_root {stale:[{path, expected_sha256, current_sha256}]}` and **nothing is
     written**; a path already applied/equal is `unchanged`.
   - deletions: only if the root path still has the baseline hash; otherwise stale.
2. **Write**: for each file in a deterministic order, copy the root's current file to
   `<stage>/backups/<path>` (mode + bytes; total backup cap 512 MiB, else `413 stage_apply_too_large`),
   then write through **the same-directory atomic write** the fs boundary uses (temp → fsync →
   rename, mode preserved). A deletion is `remove_file` only after its backup.
3. On any write error: restore all backups (best effort, reported per path) and answer
   `500 stage_apply_rollback` with `{written, restored, failed}`; never a silent partial.
4. On success: update `baseline` to the new root hashes, `applied_at`, status `ready` (a second apply
   is a no-op), audit `stage.apply` with counts; the git worktree is re-committed (`git add -A` +
   `commit` inside the private worktree, advancing `base_rev`) so the next diff is empty — the real
   root's history is never touched (old rule).
5. `discard` (`POST /v1/stages/{id}/discard`) and `DELETE /v1/stages/{id}`: remove the tree (git
   worktree remove + prune fallback), `stage.json`, back-ups and the row; **never touch the root**;
   audit `stage.discard|delete`.
6. `refresh` (copy stages only): re-read the root, update `baseline` for unchanged paths, keep stage
   edits, report `conflicts[]` (path edited in both); a git stage answers `supported:false` with the
   reason (it is pinned to HEAD/overlay) — not faked with a reset.
7. `409 turn_active` when a session turn is active for that stage (old rule), `409 stage_applying` for
   a concurrent apply.

### 6.4 Probes (measured, tier derived)

`POST /v1/stages/{id}/probe {policy?}` (cached 10 min per `(stage, backend, policy)`, audited):

| row | how it is measured | expected |
| --- | --- | --- |
| `stage_write` | the engine writes/reads/removes a file inside the stage | allow |
| `outside_write_engine` | the **same `confine` resolver** is asked about `<data>/outside-probe` | deny |
| `outside_write_os` | a **real child** launched under the session's backend attempts `<data>/outside-probe`; observed by whether the file exists afterwards, then removed | `deny` only when the backend is known to deny (t3/t4), else `record` |
| `network` | a child connects to a control endpoint (2 s); a plain control connection from the engine establishes whether the host can reach it at all; `deny` only if backend denies **and** control works, else `record`/`inconclusive` | `record` at t1/t2 |
| `process_limit` | a child tries to start `policy.processes + 3` processes; observed count and whether the limit was applied by a job object; when the limit is not applied the row is `record`, not `limited` | `record` at t2 (win32job cannot set it) |
| `memory_limit` | a child allocates a quarter of the cap; job memory limits are not applied at t2 → `record`; a working-set cap is reported separately as applied | `record` |

The tier is computed **from the rows** (`stage_write` allow + `outside_write_engine` deny → t1;
`outside_write_os` deny + `network` deny → t3; `process_limit` limited → t2) and each session/record
carries `{tier, backend, capabilities, limitations[]}`. A probe run that fails a row **downgrades**
the tier for subsequent sessions until a passing probe (the old engine's behaviour). The probe never
writes outside its own throw-away stage; the network row never claims denial from an engine-side check.

### 6.5 Orphans, retention, performance

- Startup: rows whose tree is gone are dropped (worktree pruned); stage dirs with no row are removed
  after a 60 s grace (old default `CODEDON_SANDBOX_ORPHAN_GRACE_S`); `applying` rows are marked
  `stale` (the backup dir is evidence for manual recovery) and never auto-applied.
- Retention: newest 20 stages or 2 GiB per workspace (whichever first), oldest **ready** stages
  discarded with `sandbox.retention` audit; a stage referenced by a live session is never evicted.
- Performance strategy: git worktree first (no content copy; `git` is argv-only and already a
  dependency of the product's SCM surface), reflink per file on APFS/ReFS, plain copy otherwise;
  **hardlinks are rejected** (a stage write would mutate the real root through the shared inode, and
  the ACP agent writes in place, not only through the engine gate). Chosen numbers: full copy of a
  2,000×64 KiB tree = 1.50 s (85 MiB/s); worktree add of the same tree = 1.67 s; 50×4 MiB worktree
  add = 0.39 s vs copy 0.15 s (warm cache) — file count dominates small trees and content dominates
  large ones, which is why the 200 MiB/50k caps bound the worst case and `copy_mode` is recorded.
  `reflink-copy` probes support per volume and falls back to a copy; NTFS does **not** support block
  cloning (ReFS only), APFS does (`cp -c`/clonefile) — so the win is macOS/ReFS, not Windows NTFS.

### 6.6 OS backends (what B3 can honestly claim)

| backend | platform | filesystem | network | process limits | shipped in B3 |
| --- | --- | --- | --- | --- | --- |
| `staged` (t1) | all | engine `fs/*` gate + stage cwd | open | none | yes (default) |
| `staged+job` (t2) | Windows | as t1 | open | job object kill-on-close + working-set cap; **count/memory/CPU not applied and recorded** | yes (Windows) |
| t3 | Windows helper | AppContainer ACL grants | **denied** (empty capability list) | job | **no** — step-12 helper |
| t3 | macOS | SBPL profile (writes only the stage) | `(deny network*)` | none | **no** — probe only |
| t4 | Windows/macOS | kernel jail of the adapter | deniable | OS | **no** (Phase 2/step 12) |

- macOS: `sandbox-exec` is **deprecated since macOS Sierra (2016) but still present and functional on
  macOS 26 Tahoe** (external sources, §16); the SBPL profile format has never been documented and
  Apple's forums say custom sandboxes are not supported. B3 therefore **probes** `sandbox-exec` + a
  trivial profile at startup and records `available:true/false`; only a passing probe may label a
  session t3 — and B3 does not ship the profile generator, so the row stays `available:false` with the
  probe result. App Sandbox entitlements are rejected for this product shape (arbitrary user folders;
  distribution constraint, not a per-session tool).
- The **network sentence** stays exactly: "network is open" at t1/t2; the UI badge, the probe table and
  the session's `limitations[]` all say it; no screen says "sandboxed" without naming the tier.

### 6.7 Routes and contract

`POST /v1/stages {root, label?}`; `GET /v1/stages`; `GET /v1/stages/{id}`;
`GET /v1/stages/{id}/diff?paths=`; `POST /v1/stages/{id}/apply {paths?, decisions?}`;
`POST /v1/stages/{id}/discard`; `DELETE /v1/stages/{id}`; `POST /v1/stages/{id}/refresh`;
`POST /v1/stages/{id}/probe`. The agent-session convenience routes (`/v1/agents/sessions/{id}/diff|
apply|discard`) stay and delegate to the same engine service; their response becomes the richer stage
shape (additive). Stage events `stage.changed {id, status, changed, files}`.

---

## 7. Checks and tasks

- **Check runner** (B3): `POST /v1/checks {root, kind:"check"|"test"|"clippy", package?, timeout_s?}` →
  202 `{check_id, job_id}`; `GET /v1/checks/{id}` → the result. `root` resolves to a
  project/clone/workspace root; `cwd` is the root or the first child directory (depth ≤ 3, skip
  `target/node_modules/vendor/.git`) that has `Cargo.toml` — the old `check_cwd` rule, so a monorepo's
  member crates are reachable. Only Cargo projects in B3 (`400 check_not_cargo` for others); the runner
  is generic (`CheckPlan {argv, cwd, parser}`) so B5 adds npm/pytest/make plans without touching it.
- **Invocation** (argv only): `cargo check --message-format=json-render-diagnostics` (or
  `cargo test --message-format=json` for `test`; `clippy` with `-D warnings` optional), env:
  `CARGO_TERM_COLOR=never`, `CARGO_TERM_PROGRESS_WHEN=never`, `NO_COLOR=1`, plus the job env
  allowlist. 600 s wall clock; cancellation/timeouts kill the process tree (job guard).
- **Parsing** (`codedon-jobs::check`, pure, golden-tested): rustc JSON `compiler-message` →
  `{file(absolute→root-relative), line, col, end_line, end_col, level, message, code}` (1-based, old
  contract); `build-finished` gives success. `test`: libtest text (`test NAME ... ok/FAILED/ignored`,
  `test result: … passed; … failed; …`) → summary + failures; a cargo build error before tests is
  `error`. Caps 1,200 diagnostics (dedupe by `(path,line,col,code,message)`), 4 MiB captured output,
  tail 4,000 chars, non-UTF-8 replaced; a truncated capture sets `truncated:true`.
- **Caching**: 30 s keyed by `(workspace, root, kind, package, cwd)`; `?refresh=1` bypasses; the cache
  stores the result record, never a process.
- **Result record** `check-result/1` (stored in the job's `result_json`, also returned):
  `{schema, id, status:"pass"|"fail"|"error", exit_code, duration_ms, diagnostics[], summary:{errors,
  warnings, ran}, output_sha256, output_tail, truncated, timeout_s, cached, command_args(redacted),
  cwd_root_relative}`. Deterministic parts (status, diagnostics, summary, hashes) are stable across
  runs; the UI and a workflow receipt consume the same record.
- **Tasks** (multi-language detection + `POST /v1/tasks/run`) remain **B5**; PARITY's `tools` row owns
  them. B3's `command` executor already covers "run one argv task" for workflows; B5 adds detection
  and the Tasks dock.
- **Security**: checks run as the user with the job env allowlist and no sandbox (old statement, kept);
  the Problems panel never executes anything; the audit log records `check.run` (kind/package/status,
  no file contents).

---

## 8. UI

### 8.1 Surfaces (parity targets)

| surface | content | RAC components | states the UI must not merge |
| --- | --- | --- | --- |
| **Jobs** (bottom dock tab; old Output → Jobs channel) | table (status glyph+word, kind, label, workspace, started, duration, exit, retryable), filters (status/kind), detail pane with virtualised log tail, "follow", open log file, copy redacted argv, Cancel (queued/running), Retry (failed/cancelled only) | `Tabs`, `Table` + `TableHeader/Column/Row/Cell`, `Toolbar`, `SearchField`, `Menu`, `Dialog` (cancel confirm), `Meter`? no | phase from the row; "cancelling…" from `cancel_requested`; no local optimistic settle |
| **Problems / Checks** (bottom dock tab, parity `panel-problems`) | summary (errors/warnings/status/cached/time), grouped diagnostics by file, row → open editor at line/col, Run check (kind selector), honest `error`/timeout states | `Table` + `Disclosure` groups, `SegmentedControl`/`ToggleButtonGroup`, `Button` | no diagnostics after a `status:"error"` run (error text instead) |
| **Workflows** (centre surface) | definition list (name, description, inputs, step chain), run form (typed inputs, root picker from registered roots), run view: step timeline (status, duration, expandable log tail), artifacts (path/label/bytes/sha256, open), gates (approve/deny card with note), cancel, receipt path/open, history list with status filter | `ListBox` (definitions), `ComboBox` (root), `Tabs` (Run/History), `Table`/list for steps, `Dialog` (gate, deny note), `Toast`/`Alert` for errors | gate decisions from the gate row; run status from run row; timeline from step rows |
| **Changes** (agent session tab + stage registry) | tier/backend badge, probe table (expected/observed/pass/detail), stage path + "workspace untouched" banner, files list with add/remove counts, per-file diff (hunks), per-file accept/skip, Apply to workspace / Discard stage, stale-root conflict (both hashes), dirty-root note, applied/discarded history | `Tabs` (Changes/Probe/History), `Table`, `Checkbox` per file, `Dialog` (apply confirm, conflict details), `Alert` | apply result from the response; diff from the engine; no local hunk math |

- Every screen carries the tier/limitation sentence where a sandbox is involved ("network is open",
  "no OS process limits at t1", "root untouched until Apply"). The old honest wording is ported
  verbatim where possible.
- **Events** drive updates (`job.phase`, `job.log_meta`, `workflow.run`, `workflow.gate`,
  `check.finished`, `stage.changed`); the only polling is the log byte-offset tail while a log pane is
  open (500 ms) and a 2 s fallback when the SSE stream reports a gap.
- Pure view-models under `apps/codedon/src/lib/model/`: `jobs.ts`, `workflows.ts`, `checks.ts`,
  `changes.ts` (no framework imports; reducer + selectors), tested by Vitest. The React components are
  thin and the command layer is generated bindings (no hand-written wire types).
- Accessibility: table semantics with `aria-sort`, row actions reachable by keyboard, gate dialog
  focus-trapped with the deny note required, live regions only for status changes (not per log line),
  axe zero on the new surfaces; aria snapshots pin the row/badge wording.

### 8.2 Tests and captures

- **Vitest** (pure): phase/flag reducer, log-tail merge at byte offsets with truncation banner,
  retry-disabled reasons, gate decision binding (the approval payload the UI sends), check grouping/
  dedupe/caps, stage file/decision state machine, stale-root/refusal mapping, probe table derivation.
- **Playwright** with the invoke boundary mocked from `contract/v1` fixtures: Jobs list → detail →
  cancel (aria snapshot + axe); workflow run with a gate (approve; deny requires note); Changes diff →
  per-file skip → apply → conflict (both hashes shown); Problems list → click opens the editor at
  line/col; keyboard journeys for each; no screenshot-only assertions except the log/diff surface
  (pixel snapshot where look is the contract).
- **V5 real-app integration** (both OSes): (1) start a real `cargo check` job, kill the engine
  mid-flight, relaunch, assert the job is `interrupted`, the log survives, retry is refused; (2) a
  workflow with a `gate` pauses and resumes after approval; (3) a sandboxed session writes in the
  stage, Apply writes the root, Discard leaves it untouched; (4) probe rows are the same as the
  session's tier (a failing probe downgrades).
- **Capture set** (no-cut ledger): `jobs`, `jobs-log`, `checks`, `workflows-run`, `workflows-gate`,
  `changes-diff`, `changes-apply-conflict`, `probe-table` — each with an aria snapshot + axe scan; two
  get pixel snapshots (log tail, diff).

---

## 9. Security and limits

| limit | value | enforced by |
| --- | --- | --- |
| argv entries / length | ≤ 64 / ≤ 4,096 chars each (workflow and job) | validation |
| job wall clock | task 30 min, check 10 min, workflow step 30 min (max 1,800 s), run 2 h | runner |
| concurrent jobs | 4 global, 2 checks, 4 workflow runs, 1 per definition | governor |
| job log | 500 KB file, 1,000 lines / 256 KiB tail | log appender + API |
| job rows | 200 per workspace | retention |
| captured output (check) | 4 MiB, 1,200 diagnostics | check runner |
| stage size | 200 MiB / 50,000 files; apply backup ≤ 512 MiB | stage creation / apply |
| apply file | ≤ 8 MiB, UTF-8 text, not binary | apply preconditions |
| diff | 500 files / 2,000 hunks / 512 KiB per patch | diff |
| workflow artifacts | ≤ 256 files / ≤ 4 GiB per run | runner |
| gate TTL | 24 h default | gate record |
| probe cache | 10 min | probe |

- **Env scrubbing**: the child gets an allowlist — `PATH, PATHEXT, SYSTEMROOT, WINDIR, COMSPEC, TEMP,
  TMP, HOME, USERPROFILE, APPDATA, LOCALAPPDATA, LANG, LC_ALL, HTTP(S)_PROXY, NO_PROXY`, plus
  toolchain essentials (`CARGO_HOME, RUSTUP_HOME, CARGO_TERM_*, RUSTUP_TOOLCHAIN`), `GIT_*` names
  needed for non-interactive git (`GIT_TERMINAL_PROMPT=0`, `GIT_PAGER=cat`), and per-step `env`
  entries (validated name, `CODEDON_*` refused). **Never**: `CODEDON_TOKEN`, any `CODEDON_*`, keychain
  material, or the engine's whole environment. Env **values** are never persisted; names are in the
  row/receipt for reproducibility.
- **cwd**: every job/step cwd is `root` (a registered root id) or `run` (the run dir) or a template
  proven to resolve inside those; a path the client sends is a root id, never an absolute path;
  realpath containment + symlink refusal is `codedon-core::confine`.
- **Redaction**: §4.3; the token string must appear in no log, row, receipt, event or UI payload (gate
  test greps the log/DB for the engine token's value).
- **Network statement**: jobs run as the user with network; workflow network policy does not exist
  (a workflow cannot ask for denial); sandboxed sessions are t1/t2 and say "network is open". No claim
  of isolation is made for a non-staged session.
- **Audit** (`audit_log`, Tier-0): `job.run/cancel/retry`, `workflow.run/gate.resume|deny`,
  `check.run`, `stage.create/apply/discard/delete/probe/retention`. No argv values, no file contents,
  no query text (old audit rule).
- **Kill safety**: cancel/timeout/shutdown order is "persist intent (Tier-0) → close stdin → terminate
  tree → wait ≤ 5 s → mark settled"; engine shutdown does the same for every running job before the
  storage flush and clean marker (§8.2 lifecycle), so a restart sees no half-cancelled row.
- **Known non-guarantees** (stated in docs/UI, not footnotes): a job's descendants can escape the job
  object in the µs between `CreateProcess` and `AssignProcessToJobObject` (recorded per job as
  `limits.assignment_race:true`, mitigation: `taskkill /T` fallback on cancel); no memory/process-count
  OS cap on jobs or t2 sessions; network is open; a stage is not a build environment (skipped
  `node_modules`/`target`); apply cannot be atomic across files on a hard crash mid-write (backups are
  left and reported as `rollback_incomplete`, never silently ignored).

---

## 10. The chosen stack, stated once

1. **No new runtime dependency for jobs**: `tokio::process` + `win32job 2.1.0` (Windows job object,
   kill-on-close, working-set only) + `rustix 1.1.6` (Unix process group), all already pinned; the
   guard is generalised from `codedon-agents::spawn` into `codedon-jobs`, and its measured 40 µs setup
   / 0 ms kill is why `process-wrap` was rejected (+128 ms/spawn).
2. `codedon-jobs` is the new crate: job state machine + runner + store-facing commands, workflow DSL/
   validation/template/run machine/receipt, check plans/parsers, Stage-independent. It depends on
   `codedon-model` + `codedon-core` (for `confine`/secret/caps) and is wired by `codedond`; DAG rule 2
   (feature crates never depend on engine) holds because the engine supplies `RouteInvoker` and the
   router, and the workflow crate never builds an HTTP request.
3. `JobPhase` gains `interrupted`; cancellation is a persisted flag; phase transitions are Tier-0 and
   recovery marks `queued|running → interrupted` exactly as §2.4 says.
4. Logs are files with a 500 KB cap, a 1,000-line/256 KiB tail API and a redacted-argv policy; raw
   argv is kept only when redaction has nothing to hide, so retry is honest.
5. Workflows are `workflow/2` JSON files (bundle + data dir + trusted workspace), validated DAGs with
   `needs`, typed templates that may only read ancestors, six executors, durable runs/steps/gates and
   `workflow-receipt/1` with gates/resume.
6. Gates are durable, parameter-bound approvals with a TTL and a deny reason; resume is only for
   `resume:"safe"` steps, otherwise an explicit restart; no circuit breaker, no silent retry.
7. The sandbox is a staged workspace: `git worktree HEAD + dirty overlay` or a bounded ignore-aware
   copy (reflink attempted, hardlinks refused); `stage.json` truth + a SQLite index; diff through the
   existing `FileDiff` contract; all-or-nothing preconditioned apply with backups and rollback;
   discard/refresh/orphan/retention rules.
8. The probe is six measured rows with the tier derived from them; t1/t2 only; t3/t4 `available:false`
   with reasons; AppContainer/sandbox-exec stay a step-12 out-of-workspace helper (`rappct` for
   profile/ACL, direct `windows =0.101.0` for the empty-capability launch).
9. One `codedon-core::confine` module is the single path/secret/cap resolver for the fs boundary, the
   ACP `fs/*` gate and stage apply (three resolvers today is a defect, not a design).
10. Checks are a job kind with a generic `CheckPlan`; B3 ships Cargo (check/test/clippy) parsing and a
    `check-result/1` record; multi-language task detection stays B5.
11. Contract revision 9 is additive: job/workflow/check/stage routes, `interrupted`, six event types,
    ~24 error codes, regenerated bindings.
12. UI: React Aria 1.22.1 (pinned) `Table`/`Tabs`/`ListBox`/`Dialog` surfaces for Jobs, Problems,
    Workflows and Changes over pure view-models; Playwright aria+axe+keyboard tests, pixel only where
    look is the contract; the V5 scenario proves interrupted recovery, gate resume and apply/discard on
    the real app.

---

## 11. Measured summary (one place)

Host: Windows 11, 24 logical cores, NTFS, Defender active, 2026-12-02. All probes were throwaway
programs in `%TEMP%`; no repository or product file was modified.

**Repository sizes (stage-cap context)** — `[MEASURED]` `Get-ChildItem -Recurse` excluding `target/`
and `.git/`:

| checkout | files | bytes |
| --- | --- | --- |
| new repo `codedon` | 20,634 | 260.2 MiB |
| old repo `_research/codedon` | 13,959 | 259.4 MiB |
| `scraplibrary` (old product/data) | 28,948 | 1,119.9 MiB |

**Stage creation cost** — `[MEASURED]` robocopy / `git worktree add`:

| tree | copy | git worktree add |
| --- | --- | --- |
| 2,000 files × 64 KiB (128 MiB) | 1,501 ms (85.2 MiB/s, 1,332 files/s) | 1,669 ms (remove 447 ms) |
| 50 files × 4 MiB (200 MiB) | 147 ms (1,353 MiB/s, warm cache) | 385 ms |

Reading: file count dominates on NTFS with Defender; content bytes dominate when files are large;
worktree never copies content and starts from `HEAD`, which is why B3 uses it first and why the
200 MiB / 50,000-file caps stay. NTFS does **not** support block cloning; ReFS and APFS do
(`reflink-copy` probes per volume), so `copy_mode` is recorded.

**Job spawn / guard / kill** — `[MEASURED]` throwaway Rust programs, `cmd.exe /c echo`,
`tokio 1.54.1`, release build:

| guard | job create | spawn | total | notes |
| --- | --- | --- | --- | --- |
| plain `tokio::process` | — | 4.4–4.8 ms | 20.6–23.5 ms | baseline; no tree kill |
| `win32job` create+assign | 14–17 µs | 4.4–4.8 ms | 20.6–23.0 ms | kill-on-close; assignment ~25 µs after spawn |
| `process-wrap 11.0.0` `JobObject` | — | **125.7–149.3 ms** | 142–167 ms | `CREATE_SUSPENDED` + system-wide thread snapshot + completion port |
| `process-wrap` `KillOnDrop` only | — | 4.4–5.2 ms | 20.6–22.3 ms | no job object |

Tree-kill observations (real grandchild via a `.bat`, grandchild sleeps then writes a marker):
- `win32job`: drop the job (kill-on-close) → leader settled in **0 ms**; marker after 6 s: **absent**.
- `process-wrap`: `start_kill()` → wait **0 ms**; marker absent.
- `process-wrap` job completion: leader exited immediately; `wait()` returned **2,789 ms** for a
  grandchild that slept 2 s (job-empty semantics). Not used by B3 (leader-exit semantics chosen).

**Published versions** (`[VERIFIED crates.io API 2026-12-02]`): `process-wrap` 11.0.0 (2026-11-24,
Apache-2.0 OR MIT, MSRV 1.88, edition 2024); `command-group` 5.0.1 (2023-11-18); `process_control`
5.2.0 (2025-09-06); `duct` 1.1.2 (2026-09-03); `xshell` 0.2.7 (2024-11-16), pre-release 0.3.0-pre.2;
`win32job` 2.1.0 (2026-11-10, MIT OR Apache-2.0); `rustix` 1.1.6 (2026-10-27); `reflink-copy` 0.1.33
(2026-11-14, MIT/Apache-2.0); `rappct` 0.13.3 (2025-10-23, MIT, MSRV 1.90); `cargo_metadata` 0.23.1
(2025-11-12, MIT); `toml` 1.2.3+spec-1.1.0 (2026-11-25, MIT OR Apache-2.0); `serde_yaml`
0.9.34+deprecated (2024-03-25).

**Dependency-graph cost** (`[VERIFIED Cargo.lock]`): `process-wrap 11.0.0`'s dependencies
(`futures 0.3.30+`, `indexmap 2.9+`, `windows 0.62.2`, `tokio 1.38.2+`) are all already in the repo's
lock (`futures 0.3.34`, `indexmap 2.14.2`, `windows 0.62.2`, `tokio 1.54.1`) — it would add **zero**
new components, so its rejection is behavioural, not licence/graph cost. `reflink-copy 0.1.33` may add
a small `libc`/`windows-sys` closure; that is the only graph delta B3 proposes, and it is optional
(feature-gated, copy fallback recorded).

**Not measured here** (must be measured at the B3 gate): macOS process-group kill and APFS clone
speed; Windows job object under a real `cargo test` tree; GTG (grandchild-escape) rate in the
assignment race; log-tail throughput; UI numbers; workflow step overhead. The host has no cargo on
`PATH` by default in this session (resolved via `rustup which cargo`); all Rust probes above were built
with `C:\Users\dwell\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin\cargo.exe`.

---

## 12. Risks

| # | risk | P | impact | mitigation / falsifier |
| --- | --- | --- | --- | --- |
| R-B3-1 | **Apply still loses data**: a baseline computed with the wrong hash (mode change, CRLF, symlink) lets a stale write through | medium | high | one `confine` resolver + SHA-256 of bytes only; stale test with both hashes in the error; falsifier: a stale-apply test that writes |
| R-B3-2 | **The job guard's assignment race lets a grandchild escape**, so cancel leaves a process | low | medium | record `assignment_race`; `taskkill /T` fallback; a cancel test that starts a grandchild immediately and asserts none survives (repeat 50×) |
| R-B3-3 | **macOS behaviour is unverified on this host** (process-group kill, `sandbox-exec` probe, APFS clone) | high | medium | CI `macos-14` runs the same tests; the probe rows are recorded per host; falsifier: a macOS job cancel that leaves a child |
| R-B3-4 | **Workflow DSL scope creep** (a visual builder, user-defined definitions, retries) turns a run record into a programming language | medium | medium | definitions are files, six executors, no loops/conditions in v2; a definition needing control flow is a missing executor, not a template trick; falsifier: a workflow request that needs an `if` |
| R-B3-5 | **Gate approval is bypassable or expires into a false success** | low | high | approval bound to definition/inputs/nonce, Tier-0 decision, deny requires note, TTL ends the run as `failed/workflow_gate_expired`; falsifier: an approved action whose bound hash differs from the run's |
| R-B3-6 | **Probe confidence**: a passing t2 badge is read as "contained" | medium | high | the UI prints backend+limitations next to the badge; `record` is explained; probe pass ≠ containment; falsifier: a user-facing string that says "sandboxed" without a tier |
| R-B3-7 | **Log volume/Defender** makes 500 KB flushes and 50k-file staging slow on Windows | medium | medium | coalesced 250 ms flush, byte-capped file, measured staging budgets in the gate; falsifier: >20 % budget miss |
| R-B3-8 | **Recovery marks a job `interrupted` while its child is still alive** (engine crash leaves the job object handle unreferenced, kill-on-close should kill the tree — but only if the handle is closed, which a crash does) | low | medium | the kernel closes handles on process death → job kill-on-close fires; test: kill the engine with `TerminateProcess` during a job and assert the child tree dies (old engine's behavior verified the same way) |
| R-B3-9 | **Apply crash mid-write** leaves backups and a mixed tree | low | medium | validate-all first reduces the window to rename operations; backups + `rollback_incomplete` report; a restart marks the row `stale`; falsifier: a kill -9 during apply with no recovery report |
| R-B3-10 | **Contract churn**: adding `interrupted` to a closed enum changes the generated TS union; a future alternate client (CLI/MCP) may not handle it | low | low | additive per the contract policy (new enum value with a revision); CLI/MCP are in-repo and regenerate; falsifier: an exhaustive match outside the repo |
| R-B3-11 | **`workspace_id`-scoped jobs but project/root kinds are new**: a workflow's `route` step may reference a root that closes mid-run | low | medium | every root use re-resolves at step start and fails with `root_unavailable`; the receipt records it; falsifier: a run that keeps writing after its root closed |
| R-B3-12 | **A staged copy is not a build environment** (skipped `node_modules`/`target`) — users expect `cargo check` in the stage to work | medium | low | documented and shown in the Changes banner; a "stage is for source edits" sentence; falsifier: a support report that reads as a bug rather than the documented limit |

---

## 13. B3 gates (each testable, in the repository's gate style)

*Jobs.*
1. **G-B3-1** `JobPhase` round-trips six values (incl. `interrupted`); an unknown phase fails closed;
   the contract golden and the DB `CHECK` both pin the set.
2. **G-B3-2** state-machine property test over random transition sequences: no terminal→non-terminal
   transition; `interrupted` is only reachable by recovery; `cancel_requested` never appears on a
   settled row.
3. **G-B3-3** `TerminateProcess` the engine during a running job → relaunch → the row is `interrupted`
   with `previous_phase:"running"`, the log file survives, retry is `409 job_not_retryable`, and the
   child tree is gone (job kill-on-close via kernel handle close).
4. **G-B3-4** cancel a real tree (`cmd → powershell` grandchild): cancel returns 202, the row settles
   `cancelled`, no descendant survives (checked by pid/marker), and the cancel flag was persisted
   before the kill (a crash between the two still recovers as `interrupted`).
5. **G-B3-5** log cap: a child writing 2 MB produces a 500 KB file with the truncation marker, a valid
   UTF-8 boundary, `truncated:1`, a 1,000-line-max tail, and retention pruning deletes the file with
   the row; an orphan log is deleted at startup.
6. **G-B3-6** redaction goldens: `--token x`, `--password=x`, `API_KEY=…`, `https://user:pass@host`,
   and a clean argv (kept verbatim → retry works); a redacted job is `retryable:false` with
   `job_argv_redacted`; no env value appears in any row/log/event.
7. **G-B3-7** concurrency: 10 queued jobs with `max_running=4` → at most 4 running, checks admitted
   ahead of workflows, FIFO within a class, no starvation beyond the cap; `/v1/health` counters match.
8. **G-B3-8** no-shell gate: a repo-wide grep for `sh -c`/`cmd /c` construction outside the documented
   `.cmd` shim; a job argv containing `;`/`&&` executes as a literal argument (fake program asserts).
9. **G-B3-9** Tier-0: kill the process immediately after a phase transition event is observed; reopen
   the DB and the phase is the one the event announced (no event without a committed row).

*Workflows.*
10. **G-B3-10** validation corpus: duplicate ids, `needs` cycle, forward template reference, unknown
    executor, bad timeout, absolute/`..` notify path, shell-looking argv, unknown field, missing
    `root` input, `tool` step with `needs_confirmation` — each yields its stable code and never loads.
11. **G-B3-11** template goldens: whole-string native type, embedded rendering (`true`/compact JSON),
    ancestor-only rule, strict failure with the reference path.
12. **G-B3-12** run state machine: success, failure (stops later steps), cancellation, optional-skip,
    gate-pause/approve/deny/expire; the receipt exists in every case and its `definition_sha256`
    matches the canonical definition bytes.
13. **G-B3-13** gate binding: approve with a hash that differs from the run's definition/inputs is
    refused; deny requires a note; a pending gate survives restart and resume re-enters it with the
    same nonce; a gate action appears in `audit_log`.
14. **G-B3-14** interrupted run → resume: all-safe definition resumes at the next step with prior
    results; a `command` step without `resume:"safe"` refuses with `workflow_resume_unsafe` and
    `unsafe_steps`; restart creates a new run linked by `resumed_from`.
15. **G-B3-15** executor confinement: a `command` `cwd` template resolving outside root/run is refused;
    a `route` id outside the allowlist is refused; a `notify` path with `..`/VCS/`.codedon` is refused;
    a `tool` missing on PATH is `skipped` when optional (receipt says so).
16. **G-B3-16** receipt goldens: success/failure/cancel/gate-deny; `safety{shell:false,argv_only:true,
    model_calls:0}`; artifact sha256 reproduce on a second run; timestamps/run id differ.

*Checks.*
17. **G-B3-17** rustc JSON parser goldens (error, warning, multi-span, non-UTF-8 path, 1,200 cap with
    truncation, dedupe) and libtest text goldens (pass/fail/ignored/filtered/build error); 1-based
    positions match cargo's output.
18. **G-B3-18** check timeout/cancel kills the cargo tree (a fake `cargo` script that sleeps); the row
    is `failed/timed_out`; the result carries the reason; 30 s cache returns `cached:true` and
    `?refresh=1` bypasses; `400 check_not_cargo` for a non-Cargo root.

*Sandbox.*
19. **G-B3-19** stage create: git-worktree + dirty overlay covers modified/added/deleted/renamed;
    copy stage honours excludes and caps (200 MiB/50k) and refuses with `413 stage_too_large` leaving
    nothing behind; symlinks are skipped/refused; `copy_mode` recorded; stage survives restart and is
    listable.
20. **G-B3-20** diff: git and copy patches parse to the same `FileDiff`/hunk shape (hunk ids stable),
    untracked/new/deleted/rename/binary/truncation rows are correct, and the caps report truncation.
21. **G-B3-21** apply: stale root (both hashes), secret file (rule id), binary, oversize, symlink leaf,
    VCS path, `..` path, dirty worktree, `turn_active`, concurrent apply — each refused **with nothing
    written**; a mid-write failure rolls back (backups restored, `stage_apply_rollback`); success
    updates baseline so a second apply is `unchanged`; `discard`/`DELETE` leave the root byte-identical
    (manifest hash before/after).
22. **G-B3-22** probe: each row produced by a real child; `outside_write_os` observed by file
    existence; `process_limit` is `record` (not `limited`) at t2; the tier is derived from the rows; a
    probe that fails `outside_write_engine` downgrades the badge; the network row never says `deny`
    without a backend that can deny and a working control connection; the session's limitations match
    the probe rows.
23. **G-B3-23** macOS: the same create/diff/apply/discard/cancel tests run on `macos-14`; the
    `sandbox-exec` probe row records availability and the t3 row stays `available:false`; process-group
    cancel leaves no child.

*UI.*
24. **G-B3-24** Vitest: view-model reducers/selectors for all four surfaces (phase/flag, log merge,
    gate binding payload, checks grouping, stage decisions, refusal mapping).
25. **G-B3-25** Playwright: aria snapshots + axe zero + keyboard journeys for Jobs, Problems, Workflows
    (with gate), Changes (with conflict); a pixel snapshot only for the log and diff panes; no
    framework imports in the new `src/lib/model/*` files.
26. **G-B3-26** V5 real app: job kill/relaunch → `interrupted`; gate pause→approve→resume; stage
    write→apply/discard with the root manifest unchanged by discard; the probe table matches the
    session tier.

*Performance/security.*
27. **G-B3-27** budgets recorded on both OSes: job start→running p95 ≤ 150 ms (measured 20.6–23.0 ms
    with the chosen guard; the 150 ms includes the DB transition), log tail p95 ≤ 30 ms for 256 KiB,
    stage create of the 2,000×64 KiB tree ≤ 3 s, apply of 200 MiB ≤ 2 s, check parse of 1,200
    diagnostics ≤ 50 ms.
28. **G-B3-28** security: the engine token's value appears in no job log/row/event/receipt; a
    `CODEDON_*` env cannot be passed by a workflow; cwd confinement refusals are tested; every mutation
    writes its audit row with the closed action names.

---

## 14. Proposed edits to PARITY / architecture / contract (proposed, **not applied**)

1. **PARITY.md** — expand the B3 row's detail: durable jobs (state machine, caps, logs, retry,
   redaction), workflow definitions/runs/gates/receipts, the check runner, staged workspaces with
   measured probes and preconditioned apply, and the four UI surfaces; record that **multi-language
   task detection stays B5** and that **t3/t4 remain step-12**. Add B3 to the no-cut ledger with the
   eight capture names from §8.2.
2. **Architecture §3.1/§3.3** — add `crates/jobs/` (`codedon-jobs`): jobs + workflows + checks, depends
   on `codedon-model` + `codedon-core`; the engine is the composition root (supplies `RouteInvoker`,
   persistence, events). Update the `codedon-core` "jobs · git · tasks" line to "…git; the job runner
   lives in `codedon-jobs`".
3. **Architecture §8.1** — add `<data-dir>/stages/<stage-id>/{tree,stage.json,backups}` and
   `<data-dir>/workflows/<run-id>/…` to the on-disk layout (both already implied by §8.1 but not
   listed), and state that `stage.json`/`receipt.json` are truth while rows are indexes (S2).
4. **Architecture §8.2** — extend the table list with `workflow_runs`, `workflow_run_steps`,
   `workflow_gates`, `checks` and `sandbox_stages` (the per-file baseline stays in `stage.json`); add
   job and workflow transitions to the Tier-0 list; add migration `0002`.
5. **Architecture §2.4** — extend the restart table row "engine restart, after" with: queued/running
   jobs and workflow runs → `interrupted`; running workflow steps → `interrupted`; pending gates stay
   pending and resume re-enters them; stage `applying` rows → `stale` with backups retained.
6. **Architecture §6.4** — replace the sandbox paragraph's "windows-job" wording with the measured
   t1/t2 truth: `win32job` kill-on-close + working-set only; `process_limit`/`memory_limit` are
   `record`; network open; the AppContainer helper is the step-12 route and no B3 claim depends on it.
7. **Architecture §12.1** — add `reflink-copy =0.1.33` (optional, MIT/Apache-2.0) and record
   `process-wrap 11.0.0` as evaluated-and-rejected with the measured +128 ms reason (so the next
   researcher does not re-add it), alongside `command-group`/`duct`/`xshell`.
8. **Architecture §14** — mark step 5b as *delivered by Phase B3* (the job runner was never built) and
   add the B3 gate reference in the phase list; note the job runner's measured guard choice.
9. **`crates/model`/`crates/api`** — add the B3 vocabulary (job detail/phase unchanged + `interrupted`,
   `CancelRequested` flag, workflow/run/step/gate/check/stage types) and contract revision 9; the
   route table gains the 5 job + 8 workflow/check + 9 stage routes; the event vocabulary gains six
   types; error vocabulary gains ~24 codes; the CHANGELOG gets the additive/enum-value notes.
10. **DECISIONS.md** — add a "Phase B3 component decision" paragraph: chosen guard (`tokio::process` +
    `win32job`/`rustix`), rejected `process-wrap` with the measurement, `workflow/2` JSON + DAG +
    gates/resume, the check runner and the staged-workspace apply algorithm.

---

## 15. Unverified and open items (each names where it is discharged)

1. **macOS process-group kill and APFS clone behaviour** — no macOS host in this session; discharged by
   the `macos-14` CI run of G-B3-3/19/23.
2. **`sandbox-exec` availability on macOS 26** — external sources say present/functional on Tahoe
   (26.4), Apple deprecated it in 2016 and does not document the profile format; discharged by the
   startup probe + the CI record (G-B3-23). B3 does not generate a profile.
3. **AppContainer empty-capability launch** — source-read (rappct 0.13.3) and old-repo measured, not
   re-run here (no helper built); discharged at step 12 with the old repo's measured probe as the
   acceptance test.
4. **The job-object assignment race rate** — not measured; discharged by G-B3-4's repeated cancel test
   and by recording `assignment_race:true` per job.
5. **`reflink-copy` support on this host's NTFS** — expected unsupported (NTFS has no block cloning;
   ReFS only); discharged by writing `copy_mode` in G-B3-19 and a macOS/ReFS measurement.
6. **Windows job object under a real `cargo test` tree** — the probe used `cmd`/`powershell`; discharged
   by G-B3-18's fake-cargo timeout test and the first real check run.
7. **UI performance numbers** (log tail, 1,200 diagnostics, 500-file diff) — discharged by G-B3-27/25.
8. **Tier-0 latency under job churn** (many transitions/second) — the storage step measured 1.5 ms p50
   per Tier-0 row; B3's job transitions are far below that rate; discharged by G-B3-9 and the health
   counters.
9. **The old product's 44 job/workflow tests** are not runnable here (read-only, different runtime);
   their assertions are the source for G-B3-2/4/5/8/12/14/16.
10. **`stage_sensitive_file` policy for content** — the stage apply content classifier runs over the
    staged bytes; a false positive refuses an apply (fail-closed by design); discharged by the
    step-5 false-positive corpus extended with stage cases.
11. **Gate approver identity** — single-user local product: `decided_by:"local"` only. A future hosted
   mode would add an identity; recorded as out of scope (P9).

---

## 16. Sources

**Governing/new-repo documents** (read 2026-12-02): `docs/PARITY.md`; `docs/DECISIONS.md`;
`docs/rebuild-core-architecture.md` §2.4, §2.6, §3.1–§3.5, §6.2–§6.4, §8.1–§8.7, §10, §12.1–§12.3,
§13, §14; `docs/rebuild-ui-foundation.md` §4–§5 (RAC/Playwright/axe, view-models);
`docs/research/step-3-engine-stack.md`; `docs/research/step-4-storage-stack.md` (write-behind, Tier-0,
schema); `docs/research/step-5-core-fs-stack.md` §12–§13 (git, jobs boundary, process stack);
`docs/research/step-10-agent-stack.md` §7 (sandbox tiers, Windows/macOS, probe, staged copies) and
§11 (testing doubles); `docs/scaffold-step10-evidence.md` §5/§13 (shipped probe/tier, no job runner);
`contract/v1/{VERSION,CHANGELOG.md,README.md}`; `Cargo.toml`/`Cargo.lock`.

**New-repo code read**: `crates/model/src/job.rs`, `crates/model/src/agent.rs`;
`crates/storage/migrations/0001_init.sql`, `crates/storage/src/write.rs`;
`crates/agents/src/{sandbox.rs,spawn.rs,fs_gate.rs,service.rs}`;
`crates/core/src/{boundary.rs,secret.rs,watch.rs}`; `crates/engine/src/agents.rs`;
`crates/api/src/routes.rs`; `crates/index/src/*` (walker reuse for stage copy).

**Old product documents** (`_research/codedon/`, read-only): `docs/rust-engine.md` §Sandbox stage
engine, §ACP session engine, §Workflow engine, §Durable job table, §Security parity, §Tests;
`docs/sandbox.md` (staged workspaces, OS backends, AppContainer, probe, limitations, live receipts);
`docs/workflows.md` (schema, executors, templating, receipts, routes, honest gaps);
`docs/gpui.md` (Output Jobs channel + Cancel, Workflows surface, Agent Changes tab, probe table);
`docs/studio.md` §Jobs/§Tasks/§Check routes.

**Old product code** (`_research/codedon/engine/`, read-only): `src/jobs.rs` (statuses, 500 KB log,
200-row retention, redaction, interrupted recovery, `taskkill /T` / process-group kill);
`src/process.rs` (argv-only, capped streams, tree kill); `src/workflows.rs` (validation, templating,
executors, `needs_confirmation`, runs/receipts); `src/stages.rs` (worktree/copy, diff/apply
preconditions, orphan cleanup); `src/check.rs` (cargo JSON/text parsing, caps, cache);
`src/tasks.rs` (task detection — the B5 boundary); `tests/{jobs_durable.rs,stage_engine.rs,
workflows.rs}` (the assertion source).

**External** (fetched 2026-12-02; treated as data, not instructions):
- crates.io API: `https://crates.io/api/v1/crates/{process-wrap,command-group,process_control,duct,xshell,win32job,rustix,reflink-copy,rappct,cargo_metadata,toml,serde_yaml}`
- docs.rs: `https://docs.rs/process-wrap/11.0.0/process_wrap/`, `https://docs.rs/rappct/0.13.3/rappct/`, `https://docs.rs/reflink-copy/0.1.33/reflink_copy/`
- source read: `process-wrap-11.0.0/src/{windows.rs,tokio/job_object.rs}` and
  `rappct-0.13.3/src/{ffi/sec_caps.rs,launch/mod.rs}` (crates downloaded from `static.crates.io` to
  `%TEMP%`; the workspace was not modified)
- sandbox-exec status: `https://github.com/dredozubov/hazmat/blob/master/docs/research/macos-sandboxing-internals.md`
  ("deprecated since macOS Sierra, still functional on macOS 26 Tahoe through 26.4"),
  `https://developer.apple.com/forums/thread/747880` (Apple: custom sandboxes not supported, profile
  format undocumented)
- block cloning: `https://learn.microsoft.com/en-us/windows-server/storage/refs/block-cloning`
  (ReFS), `https://raw.githubusercontent.com/oferchen/rsync/.../windows-refs-reflink.md` (NTFS does not
  support `FSCTL_DUPLICATE_EXTENTS_TO_FILE`), `https://github.com/cargo-bins/reflink-copy/issues/27`
  (Dev Drive access-denied caveat) — all cited as claims about current OS behaviour, not as product
  guarantees.

**Measured commands** (summarised in §11): throwaway crate `%TEMP%\b3-research\pwtest` (process-wrap
11.0.0 job spawn/wait/kill), `%TEMP%\b3-research\jobtest` (win32job create/assign/kill),
`robocopy`/`git worktree add` staging timings, `Get-ChildItem -Recurse` repository sizes. No command
was run against a product repository in a mutating way; the old tree was only read.
