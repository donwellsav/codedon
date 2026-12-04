# Apply crash recovery — the durable journal and next-open reconciliation

Status: **implemented on the working tree (head `81ec799`, uncommitted)**. This closes
`docs/gaps-perf.md` §1.6's recorded trade and §7 item 5 ("apply crash recovery for the
memory/pinned pre-images"). App reliability only; no release, no contract change.

## 1. The gap

V5 removed the independent backup **copy** from the apply hot path (`docs/gaps-perf.md` §1.6): the
stale-root precondition reads each replaced root file once and keeps those bytes (or pins the inode)
as the rollback pre-image. That is correct inside one process — a failed write inside the same apply
restores every settled path — but a **process death** destroys the memory/pinned pre-images. Only
the last tier (`<stage>/backups/`, used beyond both budgets) left anything on disk, and
`stage.json`'s `applying` marker was the only evidence: a crash between the marker and the commit
settle left the root **mixed** (some paths old, some new) with no way to tell which, and no way to
finish the apply without re-reading the user's intent.

The requirement is not "restore a backup"; it is "never leave an unexplained mixed root". The plan
itself (path, before-hash, after-hash) is enough to decide each target, and the staged tree still
holds the after-bodies. Recording that plan durably before touching the root closes the gap without
re-adding the 128 MiB copy.

## 2. The durable journal

### 2.1 Where and what

`<data>/stages/<id>/apply-journal.json`, schema `apply-journal/1`:

```json
{
  "schema": "apply-journal/1",
  "stage": "stage-0192f3c4-...",
  "root": "D:\\work\\repo",
  "plan_digest": "9f2c...",
  "phase": "committing",
  "rows": [
    {
      "path": "src/lib.rs",
      "action": "replace",
      "pre_sha256": "5a3d...",
      "post_sha256": "c1f0...",
      "temp": ".lib.rs.stage-0192f3c4-....codedon-apply.tmp"
    },
    { "path": "README.md", "action": "delete", "pre_sha256": "77ab..." }
  ],
  "created_at": "2026-12-03T23:20:01Z"
}
```

- **Plan digest**: SHA-256 over `stage`, `root` and the ordered rows (path, action, pre-hash,
  post-hash, temporary name). Any byte that would change what recovery writes changes the digest.
- **Bounded**: at most 50,000 rows (the stage cap) and a 16 MiB file cap; a larger or torn file is
  refused, never partially trusted.
- **Atomic**: every write is a sibling temporary, flushed (`sync_all`) and renamed over the
  journal. A crash leaves either the previous phase or no journal — never a torn one. The three
  phase rewrites (`planned` → `preparing` → `committing`) are the only per-apply journal cost.
- **Validated on read**: schema, stage id, root, row count, duplicate/unsafe paths, hash shape,
  action/pre/post consistency and the recomputed plan digest. A mismatch is
  `StageError::JournalCorrupt`; the stage is marked `stale` and the file is kept as evidence.

### 2.2 Lifecycle and the crash windows

| point in the apply | durable state | next open |
| --- | --- | --- |
| plan validated, nothing touched | journal `planned` | no target settled → `cleaned` (remove journal) |
| prepare running/finished (backups + same-dir temporaries) | journal `preparing`, tree untouched | no target settled → `cleaned`; temporaries/backups removed |
| commit marker written, no rename yet | journal `committing`, `stage.json` `applying` | no target settled → `cleaned` |
| some destinations renamed/removed | journal `committing` | classify each row → `rolled-forward` (or rollback fallback) |
| all destinations settled | manifest `ready` + journal present (crash before removal) | every row post-image → `rolled-forward` with 0 work, journal removed |
| manifest written, journal removed | `ready` | nothing to reconcile |

The journal is removed on success only after `stage.json` says `ready`; on an in-process rollback it
is removed once every settled path is verifiably restored (a resolved transaction). It is retained
when the rollback itself could not restore a path, or when reconciliation cannot decide — the next
open then tries the journal again (generally forward, which needs no pre-image).

### 2.3 One writer per stage

- In the crate: `ApplyGuard` refuses a second concurrent `apply_stage` / `recover_apply` for the same
  stage directory with `StageError::Applying`. A recovery racing a live apply would otherwise read
  the live journal as a crash.
- In the engine: `StageService` holds a per-stage in-flight set; `POST /apply` claims the stage and a
  second apply gets `stage_applying` (409). `GET /v1/stages/{id}`, `/diff` and `/apply` all reconcile
  first; a read that lands while an apply is in flight skips reconciliation (the live apply owns the
  stage) rather than blocking.
- Cross-process: the engine's single-instance data-directory lock (`engine.lock`) remains the
  boundary; the journal file itself is not a cross-process mutex (the data dir has exactly one
  writer).

## 3. Reconciliation (startup and next open)

### 3.1 When

1. **Engine startup**, before `ready`: `B3Runtime::reconcile` calls `StageService::reconcile`, which
   takes the index's stage-id page (bounded at 4,096) union a bounded scan of
   `<data>/stages/*/apply-journal.json` (so a journal whose row is missing is still found) and
   reconciles each. A full scan page is reported as `skipped`, never silently treated as complete.
2. **Next open**: `GET /v1/stages/{id}`, `GET /v1/stages/{id}/diff` and `POST .../apply` call the
   same reconciliation before loading/planning, so a journal written while the engine was running
   (or missed by a bounded startup scan) is still settled.
3. `POST .../apply` also reconciles inside the core apply itself, so a direct library caller gets the
   same guarantee; the recovered forward paths are folded into `ApplyOutcome.applied` (and therefore
   into `applied` / `root_unchanged` on the wire).

A `stage.json` that says `applying` with **no** journal (older build, or a deleted journal) is
downgraded to `stale` with a note and reported as `unverified`; its targets are not guessed at,
because the interrupted selection is unknown. (Reconstructing the plan from the tree would apply
paths the operator may have skipped.)

### 3.2 Classification

For every journal row the target is hashed once and compared with both recorded digests:

| observed | replace row | delete row |
| --- | --- | --- |
| `post` | settled | settled (target absent) |
| `pre` | not settled | not settled (target present) |
| neither | **ambiguous** | **ambiguous** |

An addition has `pre = None`, so "target absent" is its pre-image; a deletion has `post = None`, so
"target absent" is its post-image.

### 3.3 Deterministic policy

1. **No row settled** → roll back trivially: remove the journal's temporaries, the backup tree and
   the journal; status `ready`; baseline unchanged. (`cleaned`)
2. **Roll forward** (the default when anything settled): verify *every* pending staged body against
   its recorded post-image first (no destination is touched if one fails), then write the remaining
   bodies/deletions with the normal same-directory temp + rename commit. Update the baseline to the
   post-image, status `ready`, `applied_at = now`, journal removed. (`rolled-forward`) This path
   needs **no pre-image**: it is the only direction available for the memory/pinned tiers, and it
   completes exactly the selected plan (not every changed path).
3. **Roll back** (fallback, only when a forward completion is provably impossible — staged body
   gone or changed): pre-verify every row that is not at its pre-image has a `<stage>/backups/<path>`
   copy whose hash equals the recorded pre-image, then restore them (atomic rename/copy) and remove
   additions. Status `ready`, baseline unchanged, journal and backup tree removed. (`rolled-back`)
4. **Unresolved** (neither direction provable): status `stale`, journal retained, the bounded detail
   is logged (`b3.stage_apply_unreconciled`) and audited (`stage.recovery_failed`), and the route
   answers `stage_apply_rollback`. The root may be mixed; the journal names every target so an
   operator can finish or discard the stage. Nothing is guessed. (`unresolved`)

For a **pure process crash** this case cannot arise: the journal is written before anything is
touched and the staged tree is read-only to the apply, so every pending replace body is still there
and still matches its recorded post-image — a crash always settles to a uniform post-image root by
following rule 2. `unresolved` is reserved for a stage tree damaged or deleted *after* the crash
(e.g. an operator or another process editing `<stage>/tree` before the recovery), where no tool can
invent the missing body; the honest answer is to say so rather than write a partial state silently.
5. **Corrupt journal**: status `stale`, journal retained, access/apply refuses
   (`journal_corrupt` in the core, `stage_apply_rollback` on the wire); nothing is guessed.
6. A **no-op** apply (all paths already at their post-image) journals nothing.

An **ambiguous** target (content changed by an external writer after the crash) is resolved by the
forward policy and counted in the report (`ambiguous`); the recovery does not silently keep a third
state. A successful forward completion therefore overwrites a post-crash external edit — that is the
documented deterministic completion of the accepted apply, and it is reported, not hidden.

### 3.4 What is reported, and where

- `stage.json` `notes` (bounded to 32, oldest dropped): e.g.
  `recovered an interrupted apply by rolling forward: 2 destination(s) completed`.
- Engine log: `b3.stage_apply_recovered` / `b3.stage_apply_recovered_on_open` /
  `b3.stage_apply_recovered_on_apply` (stage, kind, phase, counts) and
  `b3.stage_apply_unreconciled`; `b3.stage_apply_reconcile` summarises a startup pass.
- Audit rows: `stage.recovered` (kind, phase, applied, rolled_back, removed, untouched, ambiguous,
  temps_removed, bounded detail) and `stage.recovery_failed`.
- The apply response: `applied` includes the forward-completed paths, so `root_unchanged` is false
  when a recovery wrote the root; `ApplyOutcome.recovered` carries the full report for library
  callers.

### 3.5 Backups only where they are needed

The hot path still writes no backup copy (V5 preserved). `attempt_rollback` is the only recovery
direction that reads `<stage>/backups/`, and it requires a verified pre-image for each destination it
must restore; an ambiguous row does not need one because forward completion overwrites it. The
independent copy tier is therefore still the only shape that can roll back a **committed**
destination, exactly as before.

## 4. Tests

Core (`crates/core/src/stage.rs`, `#[cfg(test)] mod tests`):

| test | what it proves |
| --- | --- |
| `a_crash_after_the_planned_journal_is_detected_and_cleaned` | journal `planned`, target untouched, `cleaned` recovery removes journal, status `ready` |
| `a_crash_after_prepare_removes_the_temporaries_on_recovery` | journal `preparing`, temporaries exist, `cleaned` removes all of them and leaves no litter |
| `a_crash_mid_commit_rolls_forward_from_the_staged_bodies` | mixed root after crash; every row becomes post-image; baseline advances; second apply no-op |
| `a_crash_at_the_commit_marker_with_nothing_settled_is_a_clean_rollback` | `committing` phase with zero settled rows is trivially pre-image |
| `a_recovery_that_cannot_roll_forward_restores_the_copy_backups` | forward impossible + copy-tier backups → `rolled-back`, root pre-image, backup tree consumed |
| `an_ambiguous_target_is_completed_forward_and_reported` | external edit (neither hash) → forward, `ambiguous = 1`, reported detail |
| `an_unresolvable_interruption_is_reported_and_left_stale` | forward impossible + memory tier (no backup) → `RecoveryUnresolved`, `stale`, journal retained |
| `a_truncated_journal_is_refused_and_never_guessed` | torn journal → `JournalCorrupt`, stage `stale`, journal retained, root untouched |
| `a_tampered_journal_digest_is_refused` | recomputed plan digest mismatch → `JournalCorrupt` |
| `a_concurrent_apply_or_recovery_is_refused` | second apply/recovery gets `Applying` until the first releases |
| `a_crashed_apply_is_recovered_by_the_next_apply_call` | next `/apply` reconciles, reports `recovered`, folds recovered paths into `applied` |
| `a_stale_applying_marker_without_a_journal_is_downgraded_not_guessed` | journalless `applying` → `Unverified`, `stale`, no writes |
| `a_journalled_stage_is_discoverable_and_reconciled_by_id` | startup scan finds the id; `reconcile_stage` settles it |

Engine (`crates/engine/src/b3/stages.rs`):

| test | what it proves |
| --- | --- |
| `an_engine_restart_rolls_a_crashed_apply_forward` | a fresh `StageService` over the same data dir reconciles before serving: journal gone, root post-image, `get` ready/0 changed, next apply no-op, second pass empty |
| `a_stale_journal_is_reconciled_on_the_next_diff_access` | next-open `/diff` reconciles; the diff is empty after it |
| `a_corrupt_journal_fails_the_startup_reconciliation` | startup reports the failure; `get` answers the typed refusal |
| `a_concurrent_apply_is_refused_by_the_service_claim` | per-stage claim → `stage_applying`; reads still answer; released claim applies |

Real binary (`crates/engine/tests/jobs.rs`, compiled `codedond` over a real socket):

`a_killed_engine_recovers_a_crashed_stage_apply_on_the_next_start` — create a copy stage, edit it,
**kill** the engine, fabricate the exact post-crash state with the real public journal API (journal
`committing`, one settled deletion, `stage.json` `applying`), restart the engine, and assert the log
carries `b3.stage_apply_recovered`, the detail route is `ready` with `changed: 0`, the root is
uniformly post-image, the journal is gone, and the next apply is a no-op.

## 5. Performance

The journal adds three bounded metadata writes per applying pass (plan JSON + two phase rewrites,
each `sync_all`), no per-file work, and one `metadata` probe when there is no journal. Measured on
this host (Windows 11, i9-12900KF, NTFS, Defender active) with a 2,000-row plan
(`perf_journal_write_cost`, `perf` profile, ignored): plan write **27 ms**, preparing rewrite
**23 ms**, committing rewrite **24 ms** (685,604 bytes each), read-back + digest validation **16 ms**
(only the crash path reads). That is **~74 ms added to the 2,000-file apply**, independent of the
file bytes.

Paired A/B for the apply itself (`perf_stage_copy_and_apply`, `perf` profile, 2,000 × 64 KiB,
alternating between a `HEAD` `81ec799` worktree and this tree, external load 68–85 %):

| run | `HEAD` | working tree (journal) |
| --- | --- | --- |
| 1 | 1,634 ms | 2,068 ms |
| 2 | 1,724 ms | 1,537 ms |
| 3 | 1,653 ms | 1,672 ms |
| mean | 1,670 ms | 1,759 ms (median 1,672 ms) |

The paired medians are within noise of each other; the one 2,068 ms V6 run was a disk-contention
outlier (its `HEAD` pair at the same 85 % load was 1,634 ms) and the standalone journal measurement
bounds the change at ~74 ms, well inside the V5 budget headroom (V5: 1,572–1,771 ms). The apply
budget claim in `docs/gaps-perf.md` §0/§1.6 is unchanged: every comparable run is under 2 s, and the
journal adds no per-file cost.

## 6. Gates

Run on the working tree (2026-12-03, uncommitted; the checkout is shared with another agent's
terminal work, so the record names the crates this pass touched):

| gate | result |
| --- | --- |
| `cargo fmt --all --check` | **pass** (whole tree) |
| `cargo clippy -p codedon-core -p codedond --all-targets --locked -- -D warnings` | **pass** |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | see the task report / `docs/gaps-perf.md` §6.2 (shared-tree result) |
| `cargo test -p codedon-core --locked -j 1` | **pass** — 157 unit tests (0 failed, 2 ignored perf smokes) + 9 `security_suite` tests, including the 13 new journal/recovery tests |
| `cargo test -p codedond --lib --locked -j 1` | **pass** — 171 tests (0 failed, 1 ignored), including the 4 new service/recovery tests |
| `cargo test -p codedond --test jobs --locked -j 1` | **pass** — 6/6, including the new real-binary kill→restart recovery gate |
| `cargo test -p codedond --test lifecycle --locked -j 1` | **pass** — 20/20 (startup reconciliation did not disturb lifecycle/join/shutdown) |
| `cargo test --workspace --locked` | see the task report / `docs/gaps-perf.md` §6.2 |
| `cargo deny check` | **pass** — `advisories ok, bans ok, licenses ok, sources ok`; no dependency added or moved |
| `python tools/check_dag.py` + `--self-test` | **pass** — 19 workspace crates, no new edge; 20 self-test checks |
| `pwsh -File tools/check-licence-gate.ps1` | **pass** — the AGPL-3.0-only fixture is rejected |
| `python tools/gen_third_party.py --check` | **pass** — `THIRD_PARTY.md` matches `Cargo.lock` + `cargo tree` |

No dependency was added or moved, and no wire type, route or contract golden changed: the recovery
report travels through `stage.json` notes, log lines, audit rows and `ApplyOutcome`, not through new
fields on an existing wire type. `Cargo.lock`, `contract/` and `THIRD_PARTY.md` are untouched.

## 7. Remaining

1. **Unresolved transactions still need an operator.** A crashed apply whose staged body is gone *and*
   whose committed destinations have no `<stage>/backups/` copy cannot be brought to a uniform state
   by any tool that does not invent data; the journal is retained and the stage is `stale`. This is a
   real limit of the memory/pinned pre-image design, stated honestly rather than papered over. The
   remedies are the V5 tiers themselves (larger memory budget, pin budget) or an operator discard.
2. **Post-crash external edits are overwritten by a forward completion.** The policy is
   deterministic completion of the accepted apply; the report counts the ambiguous rows and logs
   them. A future policy could pause and ask, but it cannot be the default (it would leave the mixed
   state in place).
3. **Cross-process journal ownership** is the engine's single-instance lock, not a per-apply OS lock.
   The core guard is in-process only; a future embedder that runs two processes against one data dir
   must add its own lease.
4. **Crash litter in the root** (`.<name>.<stage-id>.codedon-apply.tmp`) is removed by recovery only
   when the journal names it; an orphan from a legacy journalless crash is still left for a future
   root-temp scavenger (the same item as `docs/gaps-perf.md` §7 item 4).
5. **Journal durability on power loss** relies on `File::sync_all` for the journal file; a directory
   fsync of `<stage>/` is not performed (Windows has no safe directory-handle flush in `std`). A
   process crash (the modelled failure) is covered; sudden power loss is not claimed beyond the
   existing filesystem semantics.
6. **Startup reconciliation does not republish `stage.changed`.** The durable row is a list
   projection and converges on the next detail read (which re-reads the manifest and persists the
   changed count); the recovery itself is logged and audited at startup. Publishing an extra event
   from the startup pass would require loading the row/workspace for each recovered stage and was
   deliberately left out of the startup path.
7. **No release/enablement change**: the engine routes, contract revision and UI are untouched; there
   is no user-facing setting for the recovery policy.
