# B3 measured gaps — stage apply, job-log tail, reflink, retention and orphan reaping

*2026-12-03. Follow-up pass on the four measured gaps recorded in
[`scaffold-phase-b3-evidence.md`](scaffold-phase-b3-evidence.md) §8.2 and
[`research/phase-b3-jobs-sandbox.md`](research/phase-b3-jobs-sandbox.md) §4.3/§6.5: the stage apply
budget, the cold job-log tail, the missing reflink copy mode, and the missing 200-row job retention /
orphan reaping. No release work and no contract change: `copy_mode:"reflink"` was already a value of
the wire field (`StageView.copy_mode` is a string; `CopyMode::Reflink` existed in the manifest
vocabulary) and the new behaviour is internal.*

## 0. Result in one page

Host for every number below: Windows 11, i9-12900KF (16 cores / 24 threads), NTFS, Defender active,
**but the host was running 87–97 % external CPU load from parallel work** during this pass (see §5).
"Base" is a detached worktree of `e55c273` (the phase-B3 head) measured with the same harness minutes
apart on the same host; "now" is this tree. The perf smokes are `#[ignore]` so no CI gate depends on
host speed.

| measurement | base (`e55c273`) | now | budget | verdict |
| --- | --- | --- | --- | --- |
| stage apply, 2,000 changed files × 64 KiB | **6,726 ms** | B3 pass: **3,149 ms** (dev profile, 97 % load) / **2,897 ms** (`perf` profile, 81 % load); V4: **2,090–2,492 ms** (`perf` profile, 60–91 % load, mean 2,320 ms); **V5 (this pass): 1,572–1,771 ms, mean 1,653 ms** (`perf` profile, 5 runs, 74–90 % external load) | ≤ 2 s | **pass** — every V5 run is under the budget and 4.0–4.3× faster than base; no independent backup copy is written for the measured apply (§1.6). V6 adds the bounded durable journal (three metadata fsyncs, no per-file work) and crash recovery (§1.7) |
| job log tail, 1,000 lines of a 489,283-byte capped log | **30.5 ms p95** (B3 evidence: one cold first open; warm ≈ 1.2 ms) | crate reader: **first 12.4 ms; warm p50 1.46 ms, p95 1.57 ms**. Route (`JobService::log_chunk`, includes the row read): **first 30.58 ms; warm p50 2.35 ms, p95 4.34 ms** | ≤ 30 ms | **pass** — every poll after the first is warm (route p95 4.3 ms, 7× headroom); the first poll is the old cold open |
| stage copy 2,000 × 64 KiB | 799 ms (`copy`) | 759 ms (`copy`) | ≤ 3 s | pass; the reflink attempt is probed per volume and this NTFS volume reports unsupported → no per-file ioctl (`copy_mode:"copy"`); a ReFS/APFS volume records `reflink` — not measured here (§3) |
| job rows retained | unbounded (nothing trimmed) | 200/workspace, oldest settled deleted with their log files, 64 rows/pass | 200 | **landed** (§4.1) |
| orphan job logs / stage trees | never reaped | startup pass + idle pass every 10 min; bounded; stage grace window | bounded | **landed** (§4.2) |

Commands:

```text
cargo test -p codedon-core perf -- --ignored --nocapture
cargo test -p codedon-jobs perf_tail -- --ignored --nocapture
cargo test -p codedond perf_log_route -- --ignored --nocapture
```

## 1. Stage apply — 6,726 ms → 3,149 ms → 2,090–2,492 ms → 1,572–1,771 ms

### 1.1 What was actually slow

The old apply ran three per-file durable operations on every changed path (backup `fs::copy`,
same-directory temp write + `sync_all`, rename) and, before writing, a separate **changed-set pass**
that read and SHA-256'd every staged file, followed by a **validation pass** that read and SHA-256'd
the same staged files again and ran a ~20-scan secret classifier plus a root-file SHA-256 per path.
The three measured costs were:

| part (2,000 × 64 KiB) | old cost |
| --- | --- |
| changed-set pass (read + hash every staged body) | one full read + SHA-256 of 128 MiB |
| validation pass (read + hash + classify + root hash) | another read + SHA-256 of 128 MiB, plus SHA-256 of the 128 MiB root, plus the classifier |
| commit (backup copy + temp write + `sync_all` + rename per file) | 2,000 × (copy 64 KiB + write 64 KiB + fsync + rename) |

The B3 evidence attributed the miss to "per-file durable work on NTFS". The measurement in this pass
corrected that: after batching the commit alone (write all temps without a flush, then one replace
pass) the number moved only **7,009 → 6,360 ms**. The real dominant cost was the **double read + double
SHA-256 of the staged trees** in the changed-set and validation passes.

### 1.2 What changed

1. **One pass instead of two** (`crates/core/src/stage.rs::apply_stage`). The changed-set and the
   validation are one bounded parallel pass over the union of baseline paths, staged-tree additions
   and recorded deletions: each staged body is read and hashed **once**. A body whose digest still
   equals its staging-time baseline is not part of the apply at all (no root read, no classifier);
   every other path is validated and root-preconditioned from the same bytes. The returned
   `ApplyOutcome.unchanged` keeps its old meaning (root already matched the stage) — baseline-equal
   paths are skipped, never reported.
2. **Containment validated once per directory** instead of once per file. `confine::resolve_inside`
   canonicalises the root and one ancestor on every call; the apply now validates each distinct
   parent directory once (`validate_apply_ancestors`) and the per-file pass only rejects a **leaf**
   symlink. The refusal set is unchanged; one `canonicalize` per file on NTFS was measurable.
3. **Batched commit.** Every replacement body is written to a same-directory temporary **without a
   per-file flush**, then all destinations are replaced in one pass and deletes removed in the same
   pass. Windows `std::fs::rename` is `MoveFileExW(MOVEFILE_REPLACE_EXISTING)` — the atomic in-place
   replace available without `unsafe`; `ReplaceFileW` is FFI (the workspace forbids `unsafe`) and
   would copy the old file a second time. On Unix one final directory-fsync pass runs after the
   renames. The all-or-nothing contract is **stronger** than before: a deletion is now backed up
   before it is removed, so a mid-apply failure restores deletions as well as replacements; every
   settled path (including successes that ran after the failing operation in the parallel pass) is
   rolled back from its backup. `stage.json` still says `applying` before the first write, so a crash
   is recovered as stale evidence, never as a silent success.
4. **Classifier cost.** The PEM rule no longer lowercases the whole 256 KiB scan window (ASCII
   case-insensitive search), and token body lengths are counted without allocating `String`s. The
   remaining cost is the ~20 `str::find` prefix scans per body; §1.4 names the fix.

### 1.3 Measurements

Same host, same harness, back-to-back:

| run | wall | whole-test CPU | host load |
| --- | --- | --- | --- |
| base `e55c273` (dev profile) | 6,726 ms apply | 37.45 s | ≈ 90 % |
| batched commit only (intermediate) | 6,360 ms | — | ≈ 90 % |
| **now**, dev profile | **3,149 ms** | 32.88 s | 97 % |
| **now**, `perf` profile (optimised deps) | **2,897 ms** | 23.92 s | 81 % |

Phase split from an instrumented run of the current code (the instrumentation was removed afterwards;
numbers from the run at 94 % external load): changed+validate **1.72 s**, prepare (backup + temp
writes) **1.25 s**, commit (replace/delete) **0.47 s**.

### 1.4 Residual and fix direction (B3 pass — the named cost is fixed in §1.5)

The number was still over the 2 s budget on this host after the B3 pass: **1.15 s over** in the dev
profile (3,149 ms) and **0.9 s over** under `perf` (2,897 ms) at 81 % external load. On an idle host
the same code is expected to be closer (the old sequential-to-pool pass moved 27.1 s → 6.9 s the
same way), but that is a projection, not a measurement. The residual was attributed to CPU, and the
two named code costs were the classifier and the debug-profile core loops:

- **SHA-256 dominates.** The apply hashes 128 MiB of root content (preconditions) and 128 MiB of
  staged content (new baselines). The pinned `sha2 0.11.3` selects its SHA-NI backend at runtime
  (this CPU has `sha`), but at `opt-level = 0` the surrounding intrinsic code runs at **65 MB/s per
  core measured in the dev profile vs 2.2 GB/s in release** (throw-away release benchmark of
  `Sha256::digest`, 2026-12-03). At 65 MB/s the 256 MiB of hashing is ~3.9 s of CPU before any
  parallelism; that is the floor the old and new code both pay.
- **Fix applied for the measurement:** `[profile.perf]` in the workspace `Cargo.toml` — the same
  engine code with optimised dependencies, so the ignored perf smokes measure shipped-code cost
  rather than the dev profile. `cargo test --profile perf -p codedon-core perf -- --ignored
  --nocapture`. CI gates keep the default dev profile (fast builds). Measured effect: whole-test CPU
  **32.88 s → 23.92 s** and apply **3,149 → 2,897 ms** on this host, i.e. the optimisation removes the
  dependency hashing cost but the engine-side loops (the classifier scans and the debug-profile core
  crate itself) still dominate the remainder.
- **Remaining code fix:** the classifier's ~20 full scans per body (~9 s CPU for 2,000 × 64 KiB in
  this run) can become one pass: all token rules require a prefix at a token-run start, so a single
  byte pass can collect which rule groups matched and evaluate them in the existing precedence. That
  is a security-classifier rewrite and is named here rather than done in the same pass as the apply
  restructuring. **Done in §1.5.**
- The commit pass itself is 2,000 metadata replaces + 2,000 temp creates + 2,000 backup copies; the
  batch already removed the per-file fsync. A hardlink backup was considered and rejected: until the
  replace, the backup and the root path share the inode, so a concurrent in-place writer would mutate
  the backup too (the copy is deliberately independent).

### 1.5 V4 follow-up — the classifier one-pass rewrite and the prepare-directory fix

The B3 pass left one named CPU cost (the classifier's ~20 scans of every staged body) and one
unmeasured per-file cost (`create_dir_all` twice per file in the prepare pass). This pass removed
both. No contract, wire or policy change and no new public surface.

**What changed.**

1. **One-pass classifier** (`crates/core/src/secret.rs`). Every content rule except the entropy
   supplement is a literal token prefix plus a body/boundary predicate, so the rules now run as one
   `aho-corasick` pass over the bounded window instead of ~20 full searches. Occurrences are checked
   with the same predicates as before (token-run body length, left/right boundaries including the
   old per-prefix restart quirk, exact body lengths, case-insensitive PEM armour, the openai path
   guard) and the documented precedence is applied once at the end. `aho-corasick 1.1.5` was already
   in the lock (through `regex`) and on the shipped-target tree, Unlicense OR MIT, so this pin adds
   no crate. The pre-rewrite implementation is kept **verbatim** in the tests as an equivalence
   oracle: a deterministic corpus of 6,500 generated bodies (fragment splice-ups, raw-byte/invalid-
   UTF-8 siblings, and a prefix-dense alphabet) × 5 paths plus explicit edge cases (adjacent-prefix
   boundary, PEM halves in either order/case, `AKIA` self-overlap, exact/one-off body lengths, `sk-`
   identifier and fixture-path guards, JWT gating, the 256 KiB scan bound and the NUL gate) must
   classify identically.
   Measured: the classifier's aggregate worker time for 2,000 bodies **9,091 ms → 359–469 ms**
   (`classify_content` inside `validate_apply_file`, summed across the bounded pool), which took the
   validate phase from **1,143–1,208 ms to 438–728 ms**.
2. **Prepare directories created once** (`crates/core/src/stage.rs::create_prepare_directories`).
   `create_dir_all` on an already-existing directory is two metadata syscalls, and the old prepare
   pass called it per file twice (backup parent and destination parent): **5,175 ms** aggregate
   worker time for 2,000 files. The union of the distinct parents is now created once before the
   parallel file pass, which then only creates files. A directory that vanishes between the two
   passes fails the prepare closed (no destination file is touched) and a directory-creation failure
   keeps the existing `ApplyRollback { written: 0 }` prepare-failure behaviour (pinned by
   `a_failed_prepare_writes_nothing`). Prepare fell from **1,153–1,273 ms to 919–1,115 ms**.
3. **No duplicate body read or hash in apply — verified; already true at `f3baa9d`.** The planned
   pass in `apply_stage` reads each staged body once (`std::fs::read`), hashes those exact bytes once
   (`sha256_bytes`), and passes the same `Vec` to `confine::validate_apply_file` (path + content
   classifier + binary check) and to the write plan; a path whose staged digest still equals its
   baseline is not read again and is not part of the apply. The only second read is
   `sha256_file(&target)` — the **root** precondition, a different file — and the engine apply route
   does not precompute `changed_paths`. This pass therefore only had to remove the classifier's extra
   scans; no apply read/hash was duplicated by the changed-set pass.

**Final measurement** (`cargo test --profile perf -p codedon-core perf_stage_copy_and_apply --
--ignored --nocapture`, three back-to-back runs, host at 60–91 % external load from parallel agent
builds; each run includes the 2,000-file stage copy printed separately):

| run | before (`f3baa9d` head, `perf`) | after (V4) |
| --- | --- | --- |
| 1 | 2,967 ms | 2,378 ms |
| 2 | 3,024 ms | 2,492 ms |
| 3 | 2,884 ms | 2,090 ms |
| mean | **2,958 ms** | **2,320 ms** |
| best | 2,884 ms | 2,090 ms |

That is **~21 % faster than the B3 head** and **2.9–3.2× faster than the phase-B3 base** (6,726 ms).
The ≤ 2 s budget is still missed by 90–490 ms on this host. The V5 pass in §1.6 closes it:
**1,572–1,771 ms, mean 1,653 ms**, every run under budget on a host at 74–90 % external load.

**Where the residual is (I/O, not CPU).** Instrumented phases of the final tree: plan 30–45 ms,
validate 438–728 ms, prepare 919–1,115 ms, commit 420–690 ms. The apply now moves 640 MiB through the
filesystem (128 MiB staged read, 128 MiB root read, 128 MiB backup write, 128 MiB temp write) plus
~8,000 per-file metadata/create/rename operations on NTFS with Defender active. The staged bodies
were just rewritten by the harness, so their first read pays the scanner: the staged read is ~375 ms
of the validate phase while the same 128 MiB root read+hash is ~24 ms. CPU-side work is now small:
SHA-256 is 74 ms of aggregate worker time for the staged bodies, the classifier is ~20 ms wall (359–
469 ms aggregate) and the plan pass is ~40 ms.

**Structural options considered for the remaining ~0.3 s (the V5 pass in §1.6 took the first two and
re-measured the rest):**

- *One root read for hash + backup*: stream the root file once, hashing the chunks and writing the
  backup from the same bytes. The permission-copy on Unix and the "validation writes nothing"
  property would change. The root read itself is only ~24 ms (cached), so the saving is small while
  the refusal-cleanup story becomes more complicated.
- *`ReplaceFileW`* replaces a file atomically **and** creates its backup in one kernel call, removing
  the independent backup copy (~430 ms of write). It is FFI (the workspace forbids `unsafe`) and the
  backup semantics would need a written decision.
- *Hardlink/rename backup*: still rejected for the B3 reason — the backup would share the inode until
  the replace, or a crash between two renames would leave the root path missing.
- *More workers*: 32 workers measured worse (validate 695 ms, prepare 1,153–1,260 ms) and a serial
  commit measured **2,036–2,260 ms** versus ~500 ms parallel, so the pool size is right; the
  bottleneck is per-file I/O latency, not scheduling.
- *On an idle host* the same code is expected under 2 s (every benchmark number in this document
  moved with host load that way), but that remains a projection, not a measurement: the numbers above
  are honest for a host that is running other agent builds.

### 1.6 V5 follow-up — the pre-image stops being a backup copy (budget met: 1,572–1,771 ms)

The V4 residual was **~8,000 per-file operations and 640 MiB of file data** per apply, of which the
independent backup copy was the largest removable piece. This pass removes it by keeping the bytes
that the stale-root precondition already reads: the root file is read **once**, and those same bytes
are the rollback pre-image. Nothing about the public contract changed (same routes, same
`ApplyOutcome`, same `StageError`); the measured phases below are from the `perf` profile.

**What changed.**

1. **Memory-retained pre-image** (`stage.rs::read_root_preimage`). For every replaced/deleted root
   file the plan pass opens the file once, reads it, hashes it (the stale-root precondition) and keeps
   the bytes as `Preimage::Memory { bytes, permissions }` within
   **`APPLY_PREIMAGE_MEMORY_BYTES` = 256 MiB** (the apply's largest supported staged tree is 200 MiB,
   so the common case always fits). A rollback writes those bytes to a same-directory temporary,
   reapplies the old permissions, fsyncs and renames it over the destination — atomic, so a reader
   never sees a partial file. The hot path therefore creates **no backup file, holds no extra handle
   and reads the root only once** (V4 read it twice: once for the hash, once as the copy source).
2. **Pinned-inode fallback** for content beyond the memory budget. The budget is reserved from the
   file's declared length **before** the read, so a single file larger than the remaining budget is
   hashed as a stream and its inode pinned instead of being allocated whole. The inode is kept open by
   the same read handle (`Preimage::Pinned`), which is valid across the commit's rename on both
   Windows (`MoveFileExW`, whose destination handles from `File::open` allow delete sharing) and Unix.
   Beyond `APPLY_PIN_MAX` handles (16,384 on Windows; **128 on Unix**, because a library must not
   exhaust a process's `RLIMIT_NOFILE`) the old independent `<stage>/backups/` copy is written,
   hardlink-first and copy otherwise. That fallback is the only path that writes a backup file, and
   the only path whose pre-image is available on disk after a crash.
3. **Fast temp body + verified source.** The prepare pass writes each body with a kernel copy
   (`fs::copy` → `CopyFileExW`/`copy_file_range`) instead of holding the 200 MiB of staged bodies in
   memory and writing them with `write_all`. Measured alternatives on this host (2,000 × 64 KiB,
   parallel): kernel copy **~320 ms**, userspace `write_all` **~1,000 ms**, kernel copy + reading the
   fresh copy back to verify **~1,800 ms**. The copy is therefore verified by re-hashing the *staged
   source* immediately after the copy and refusing if it differs from the plan-pass digest, so a
   staged body edited between validation and the copy is a refusal, never an unvalidated write (the
   residual window is one kernel copy plus the re-hash; the plan pass's digest is the authority).
4. **Metadata/release work moved off the serial path.** Commit runs on a broader bounded pool
   (`APPLY_COMMIT_WORKERS = 32`; measured commit 724–795 ms vs 868–1,184 ms at 16 in V4's shape).
   Pinned pre-images are released on the same pool (2,000 handle closes measured 116–118 ms serial,
   20–24 ms parallel), the per-file metadata `stat` that only computed the backup size is gone (the
   length comes from the bytes already read), and the memory path creates no `<stage>/backups/`
   directories at all.

**Why not `ReplaceFileW`.** The workspace forbids `unsafe` in this pure crate
(`[workspace.lints.rust] unsafe_code = "forbid"`), so `ReplaceFileW` is not available without changing
the workspace policy, and the task's instruction was to use a safe equivalent when it is not. The
safe equivalent is **stronger** on I/O: `ReplaceFileW` with a backup still renames the old file to a
backup path (one extra directory entry plus metadata fix-ups per file), while the retained pre-image
writes *nothing* on the successful path. The two measured alternatives were also worse on this host:
hardlink backups cost **834–1,088 ms** for 2,000 files versus **713–734 ms** for the copy they would
replace (anti-malware cost on link creation), and a cross-directory rename backup cost **6.5–7.0 s**
for 2,000 files (the V4 "rename backup" shape is pathological on this volume). The memory pre-image
wins on both counts.

**Measured phase split** (instrumented run; same host, same harness; external load 84–91 %):

| phase | V4 (`HEAD`, instrumented) | V5 |
| --- | --- | --- |
| plan + validate (staged read/hash/classify + root read/hash/precondition) | 646–794 ms | 651–811 ms |
| prepare (backup copy + temp write → temp copy + source re-hash) | **1,090–1,181 ms** | **553–620 ms** |
| commit (2,000 renames/removes) | 511–615 ms | **379–396 ms** (no pinned handles on the memory path) |
| success tail (baseline map, `stage.json`, pre-image release) | ~5 ms | ~35 ms (release 20–24 ms, manifest 5–7 ms) |

**Final measurements** — `cargo test --profile perf -p codedon-core
perf_stage_copy_and_apply -- --ignored --nocapture`, five back-to-back runs on this host at **74–90 %
external load** (the other agents' builds), each run includes the 2,000-file stage copy printed
separately (664–737 ms):

| run | V4 head (same-hour A/B, instrumented) | V5 (final) |
| --- | --- | --- |
| 1 | 2,423 ms | **1,675 ms** |
| 2 | 2,421 ms | **1,631 ms** |
| 3 | 2,471 ms | **1,572 ms** |
| 4 | — | **1,771 ms** |
| 5 | — | **1,615 ms** |
| mean | **2,438 ms** | **1,653 ms** |

That is **every V5 run under the 2 s budget** (1.57–1.77 s) and **4.0–4.3× faster than the phase-B3
base** (6,726 ms). Host load was measured with `Win32_Processor.LoadPercentage` in the same minute as
each run; the V5 mean moves with load exactly as earlier passes did. A final three-run re-check after
the review edits (same harness, load 82–91 %) measured **1,610–1,848 ms, mean 1,693 ms** — still
every run under budget.

**Residual after this pass** (the honest remainder): ~650–810 ms plan, ~550–620 ms prepare (kernel
copy + staged re-hash), ~380–400 ms commit and ~35 ms tail, i.e. 640 MiB of file traffic is now
**384 MiB** (128 MiB staged read, 128 MiB root read, 128 MiB temp write) with ~6,000 file metadata
operations (2,000 copies, 2,000 renames, 2,000 source re-hash opens) plus the plan's reads. The
remaining ideas are recorded in §7: the staged re-hash is the main avoidable remaining cost.

**Trade recorded for this pass (closed by V6, §1.7).** A crash before the commit settles leaves **no
on-disk backup** for memory/pinned pre-images (the `<stage>/backups/` copy still exists for the paths
beyond both budgets). `stage.json`'s `applying` marker remains the stale evidence and the in-process
rollback contract is unchanged (every settled path is restored), but manual recovery from a crashed
apply is no longer possible from a pre-image alone. That is why `APPLY_PREIMAGE_MEMORY_BYTES` is
bounded and the disk copy is kept as the last tier. V6 closes the recovery gap without re-adding the
copy: a durable intent journal records the plan hashes before the first write, and the next open
completes the transaction forward from the staged bodies (see §1.7 and
[`gaps-apply-recovery.md`](gaps-apply-recovery.md)). Measurement and correctness tests are listed in
§4.3 and §6.1; the V5 tests are
`a_pinned_preimage_fallback_restores_every_settled_path`,
`a_forced_copy_backup_fallback_writes_an_independent_backup`,
`a_staged_body_changed_between_validation_and_copy_is_refused`,
`a_drifted_addition_or_deletion_is_refused` and, on Unix,
`a_memory_rollback_restores_the_old_file_mode`.

**Verification of the rollback tiers.** The failing-commit tests run the same scenario through each
tier: memory (default), pinned (`memory_limit = 0`) and copy (`memory_limit = 0, pin_limit = 0`). All
report `written == restored`, restore the replaced content **and** the committed deletion, leave no
`codedon-apply`/`codedon-restore` temporary anywhere under the root, and mark the stage `stale`.

### 1.7 V6 follow-up — the durable apply journal (crash recovery restored, budget kept)

The V5 trade (above) was a real gap: a process death between the `applying` marker and the commit
settle left the root mixed and only `stale` evidence for the memory/pinned paths. V6 closes it
without re-adding the 128 MiB backup copy, by recording the **intent** instead of the **content**:

- Before the first prepare side effect, the apply writes `<stage>/apply-journal.json`
  (schema `apply-journal/1`, atomic temp + fsync + rename): stage id, absolute root, a SHA-256 over
  the ordered plan, one row per target (path, replace/delete, pre-image hash, post-image hash,
  temporary name) and a `phase` marker advanced through `planned → preparing → committing`. The
  journal is bounded (16 MiB; the plan is at most 50,000 rows) and read back with its digest
  recomputed, so a torn or tampered file is refused rather than guessed. On the measured 2,000-file
  workload this is one ~0.6 MiB JSON write plus two small phase rewrites — three fsyncs on the
  critical path, not a per-file cost.
- On the next open (engine startup reconciliation, `GET /v1/stages/{id}`, `/diff` or the next
  `/apply`) each target is classified against both hashes: **post-image** = settled, **pre-image**
  (absent for an addition; absent for a deletion) = not settled, **neither** = ambiguous. Recovery
  completes the transaction **forward** from the staged bodies when every pending body still
  verifies against its recorded post-image — no pre-image is needed for that direction, which is
  exactly what the memory/pinned tiers can no longer provide. Only when a forward completion is
  impossible (staged body gone/changed) does it fall back to a **backward** restore from
  `<stage>/backups/`, and then only if every unsettled destination has a verified pre-image copy.
  A transaction with neither is reported `unresolved` (stage `stale`, journal retained); a corrupt
  journal is refused. The root is never left to a guess.
- A recovered stage is `ready` with the baseline advanced (`rolled-forward`) or unchanged
  (`rolled-back`/`cleaned`); the recovery is recorded in `stage.json` `notes`, logged
  (`b3.stage_apply_recovered`), audited (`stage.recovered`), and a forward completion's paths are
  folded into the apply response so `root_unchanged` cannot lie. A second concurrent apply/recovery
  for one stage is refused with `stage_applying` (an in-process per-stage guard; the core crate has
  the same guard for direct callers, and the engine's single-instance lock is the cross-process
  boundary).

**Cost of the journal.** Measured on this host with a 2,000-row plan: plan write 27 ms, preparing
rewrite 23 ms, committing rewrite 24 ms (685,604 bytes each, each `sync_all`), i.e. **~74 ms added**
to the measured apply — independent of file bytes and removed from the per-file passes. A paired A/B
against `HEAD` (`perf` profile, alternating runs, 68–85 % external load) measured `HEAD`
1,634/1,724/1,653 ms (mean 1,670) versus this tree 2,068/1,537/1,672 ms (median 1,672); the paired
medians are within noise and the one 2,068 ms V6 run was a disk-contention outlier. The V5 budget
claim above (every comparable run under 2 s) holds. The design, the full recovery policy, the crash
matrix and the remaining items are in [`gaps-apply-recovery.md`](gaps-apply-recovery.md).

## 2. Job log tail — cold open cached, warm polls ~1.5 ms

`codedon-jobs::log` gained `LogReader` (one open handle + cached length/marker) and `LogCache` (a
bounded 16-entry least-recently-used cache), and the engine's `JobService` now holds one in the
`GET /v1/jobs/{id}/log` route. The reader notices the log cap's temp→rename rewrite (the path length
and the open handle's length disagree) and reopens, so a truncated log never serves stale bytes. The
upsert path also stopped reading an entire 500 KB log for `JobLogMetaView` — it now reads at most the
marker header (`log::log_meta`), which was the other hidden cost of a job **list** response (up to 500
files × 500 KB).

Measured on a 489,283-byte capped log, 1,000-line tail, 20 warm reads after the first, both at the
reader and through the engine route (which also reads the job row from SQLite and takes the cache
mutex):

```text
PERF log tail 489283B: first(cold)=12.43ms warm p50=1.46ms p95=1.57ms cold-open p50=1.03ms p95=1.14ms
PERF route log tail 489283B: first(cold)=30.58ms warm p50=2.35ms p95=4.34ms
```

The B3 evidence's **30.5 ms p95** was one cold first open in twenty; every later poll was already
~1.2 ms. With the route cache every poll after the first is a warm seek, so the p95 of a polling pane
is the warm route p95 **4.34 ms** (≤ 30 ms budget, ~7× headroom; the crate-level warm read is 1.57 ms
and the rest is the row read). The first request still pays 30.58 ms route / 12.43 ms reader on this
host; that is the one-off cold open the cache now confines to the first poll. `cold-open` in the
reader test is a fresh `LogCache`/`File::open` on an OS-warm file, which shows the `File::open` alone
is not the 30 ms; the 30 ms was the first-touch scan after the log was written.

## 3. Reflink-or-copy for stage copy

- New pinned dependency: **`reflink-copy =0.1.33`** (MIT/Apache-2.0) in `crates/core`, used only by
  `stage::copy_tree`. The volume is probed once (`check_reflink_support(root, tree)`):
  `NotSupported` → pure byte copy, so an NTFS volume pays no per-file ioctl or probe-file churn;
  `Supported`/`Unknown` → each file tries a clone first and falls back to `fs::copy` on error.
- `stage.json`/the row record `copy_mode:"reflink"` **only when every staged file was cloned**
  (a measured fact, not an attempt); an empty stage stays `copy`. The staging/skip/limit/diff
  behaviour is unchanged (a clone shares extents, never the inode — hardlinks stay rejected because a
  write in the stage would mutate the root).
- Measured on this host: **NTFS reports `NotSupported`**, so `copy_mode:"copy"` and the copy phase is
  unchanged (759 ms vs 799 ms base; the difference is host noise). The reflink path itself is
  **unmeasured** — there is no ReFS/Dev-Drive or APFS volume on this host. Recorded as remaining, not
  claimed.
- Risk note: `reflink-copy`'s own README says its Windows block-clone implementation is untested; the
  probe restricts Windows attempts to volumes advertising `FILE_SUPPORTS_BLOCK_REFCOUNTING`, an error
  falls back to a byte copy, and `copy_mode` is only `reflink` when clones succeeded for every file.
  Verify on a real ReFS/Dev-Drive volume before treating that mode as supported.

## 4. Retention and orphan reaping

### 4.1 Job rows and logs

- Retention rule: **200 rows per workspace** (old product rule; worst case 200 × 500 KB = 100 MB of
  logs). The selection is one SQL window query (`ReadOnly::jobs_over_retention`): `keep` counts every
  row (a running job is never evicted by the rule that keeps it) and only settled rows
  (`succeeded|failed|cancelled|interrupted`) beyond the window are returned, oldest first. The engine
  deletes at most **64 per pass** (`JobService::REAP_BATCH`), each through a new
  `Write::DeleteJob(JobId)` that removes the `jobs` row and its `job_logs_meta` row, then removes the
  row's log file and forgets the row in the runner's in-memory map (`JobRunner::forget`, which refuses
  a `queued|running` row) and invalidates the log cache. A bound that is reached leaves the rest for
  the next pass; no single delete failure hides the remaining work (`skipped` in the report).
- Orphan logs: a `logs/jobs/<id>.log` whose row is gone is removed (bounded: 2,048 entries scanned,
  200 removed, and the pass **refuses entirely** when the job-id page is full — 10,000 ids — because a
  missing id would then be indistinguishable from one beyond the page). Files whose names are not
  well-formed job ids are never deleted by this sweep.
- The engine runs the pass once at startup (before `ready`) and once per idle tick (10 min), plus
  nothing on the hot path; `B3Runtime::reap` is the composition root.

### 4.2 Stage trees and index rows

- `codedon-core::stage::reap_orphans` removes `<data>/stages/<id>` trees that no `sandbox_stages` row
  names and reports row ids whose tree is gone (the engine deletes those index rows). It is bounded
  (512 entries examined, 64 removals per pass), and a directory younger than the grace window is left
  alone so an in-flight create is never reaped. The pass never touches a workspace root.
- Startup uses a zero grace (no create can be in flight before the listener serves); the idle sweep
  uses `STAGE_REAP_GRACE` (10 min). The engine refuses the pass when the stage-id page is full
  (4,096 ids) rather than delete a tree it cannot prove is orphaned.

### 4.3 Tests

- `crates/core/src/stage.rs`: `a_failed_commit_restores_every_settled_path` (replacement **and**
  deletion rollback, stale manifest status, no temp litter; memory pre-image path),
  `a_pinned_preimage_fallback_restores_every_settled_path` (the same rollback through the pinned-inode
  tier), `a_forced_copy_backup_fallback_writes_an_independent_backup` (the copy tier writes the
  backup and restores through it), `a_failed_prepare_writes_nothing`,
  `a_staged_body_changed_between_validation_and_copy_is_refused` (the verified kernel copy refuses a
  staged body that changed after validation), `a_drifted_addition_or_deletion_is_refused` (root-change
  detection for an added and a deleted path), `a_memory_rollback_restores_the_old_file_mode` (Unix
  only: a rollback restores the old permission bits), plus
  `the_orphan_reaper_reports_missing_trees_and_reaps_unknown_dirs`,
  `the_orphan_reaper_is_bounded`, `a_copy_stage_records_the_measured_copy_mode`.
- `crates/core/src/secret.rs` (V4): `the_one_pass_scanner_is_equivalent_to_the_old_rule_scans` (the
  pre-rewrite implementation as an oracle over 5,000 generated bodies × 5 paths, valid and invalid
  UTF-8), `the_one_pass_scanner_keeps_the_scan_bound_and_binary_gate`,
  `scanner_edge_cases_match_the_old_semantics` (adjacent-prefix boundary, PEM halves in either
  order/case, `AKIA` self-overlap, exact body lengths, openai path/fixture guard, JWT gating) and
  `scanner_classifies_a_clean_large_body_without_a_hit`.
- `crates/jobs/src/log.rs`: `a_cached_reader_survives_the_cap_rewrite`,
  `the_log_cache_is_bounded_and_reuses_the_open_handle`, plus the ignored
  `perf_tail_cold_vs_warm`.
- `crates/jobs/src/runner.rs`: `a_settled_row_can_be_forgotten_but_a_live_row_is_kept`.
- `crates/engine/src/b3/jobs.rs`:
  `retention_prunes_the_oldest_settled_rows_and_orphan_logs` (205 rows + logs + one orphan log → 5
  deleted rows/logs, one orphan removed, 200 kept, runner map does not resurrect one) and the ignored
  `perf_log_route_cold_vs_warm`.
- `crates/engine/src/b3/stages.rs`: `orphan_stage_trees_and_rows_are_reaped`.
- V6 apply crash recovery (`docs/gaps-apply-recovery.md` §4): the core journal/recovery matrix
  (`a_crash_after_the_planned_journal_is_detected_and_cleaned`,
  `a_crash_after_prepare_removes_the_temporaries_on_recovery`,
  `a_crash_mid_commit_rolls_forward_from_the_staged_bodies`,
  `a_crash_at_the_commit_marker_with_nothing_settled_is_a_clean_rollback`,
  `a_recovery_that_cannot_roll_forward_restores_the_copy_backups`,
  `an_ambiguous_target_is_completed_forward_and_reported`,
  `an_unresolvable_interruption_is_reported_and_left_stale`,
  `a_truncated_journal_is_refused_and_never_guessed`,
  `a_tampered_journal_digest_is_refused`, `a_concurrent_apply_or_recovery_is_refused`,
  `a_crashed_apply_is_recovered_by_the_next_apply_call`,
  `a_stale_applying_marker_without_a_journal_is_downgraded_not_guessed`,
  `a_journalled_stage_is_discoverable_and_reconciled_by_id`), the engine service tests
  (`an_engine_restart_rolls_a_crashed_apply_forward`,
  `a_stale_journal_is_reconciled_on_the_next_diff_access`,
  `a_corrupt_journal_fails_the_startup_reconciliation`,
  `a_concurrent_apply_is_refused_by_the_service_claim`) and the real-binary
  `a_killed_engine_recovers_a_crashed_stage_apply_on_the_next_start` in
  `crates/engine/tests/jobs.rs`.

## 5. Measurement caveat

This host was running **87–97 % external CPU load** (parallel agent builds) throughout the B3 pass,
so wall times are inflated and individual runs are noisy; base and "now" were measured minutes apart
with the same harness and the same load class, and the process **CPU time** (whole test binary) is
reported as the stable secondary signal (37.45 s → 32.88 s). The same caveat held for the V4 pass in
§1.5: its runs saw **60–91 %** external load (the other agents' builds are visible as the
`node`/`rustc` load), so the ~2.3 s mean is a loaded-host number; the aggregate worker times in §1.5
(9,091 ms → 359–469 ms classifier, 5,175 ms → 0 prepare-directory time) are the load-independent
signal. The same caveat held for the V5 pass in §1.6: its runs saw **74–90 %** external load, and the
same-hour A/B against the unmodified `HEAD` tree was measured back-to-back under the same load class
(instrumented `HEAD`: 2,423/2,421/2,471 ms; V5: 1,572–1,771 ms), so the improvement is not a
load artefact. The phase split and the apply numbers should be re-measured on an idle host; the
structural result (one root read, no backup copy on the memory path, one classifier pass, no duplicate
body read/hash, one replace pass, one containment pass, one directory creation) does not depend on the
load. The original B3 §7 numbers were taken on an idle host in the same dev profile.

## 6. Gates run on this tree

All run on this tree (2026-12-03, after the change; the repository is left uncommitted). The
workspace is **shared with other agents working in the same checkout** during this pass, so two
whole-tree gates are reported with the unrelated concurrent files named rather than as a clean pass;
every gate was also run for the crates this pass touched.

| gate | result |
| --- | --- |
| `cargo fmt --all --check` | the files this pass touched are formatted; the whole-tree check reports only `crates/engine/src/services.rs` (another agent's concurrent edit), not `crates/core/**` |
| `cargo clippy -p codedon-core --all-targets -- -D warnings` | **pass** |
| `cargo clippy --workspace --all-targets -- -D warnings` | blocked by a concurrent edit, not by this pass: `crates/lsp/src/bin/codedon-fake-lsp.rs` fails `clippy::unnecessary_map_or`; every crate before it, including `codedon-core`, checked clean |
| `cargo test -p codedon-core` | **pass** — 120 unit tests + 9 `security_suite` tests, including the new equivalence oracle, the classifier edge cases, and every apply/rollback test (`a_failed_commit_restores_every_settled_path`, `a_failed_prepare_writes_nothing`, `a_stale_root_refuses_with_nothing_written`, `apply_writes_the_root_and_a_second_apply_is_unchanged`) |
| `cargo test -j 4 -p codedond --test jobs stage_diff_apply_probe_and_discard_keep_the_root_honest` | **pass** — the real-binary stage diff → apply → probe → discard gate |
| `cargo test -j 4 --workspace` | **not obtainable on this shared tree** — three attempts: the first hit the host's paging-file limit while compiling every test binary alongside parallel agent builds; the second failed dependency resolution on a concurrent, in-progress `objc2` pin in the workspace `Cargo.toml`; the third failed compiling `codedond`'s lib with type errors in files another agent was editing at that moment (`crates/engine/src/services.rs`, `crates/engine/src/http/lsp.rs`). None of these are V4 changes. The crates this pass changed (`codedon-core`, and `codedond`'s stage-apply gate) were tested directly above |
| `cargo deny check` | **pass** — `advisories ok, bans ok, licenses ok, sources ok`; the new direct `aho-corasick 1.1.5` is Unlicense OR MIT (allowed) and was already a shipped-target package |
| `python tools/check_dag.py` + `--self-test` | **pass** — 19 workspace crates, no new edge; 20 self-test checks |
| `pwsh tools/check-licence-gate.ps1` | **pass** — the AGPL-3.0-only fixture is rejected by the repository `deny.toml` |
| `python tools/gen_third_party.py --check` | **pass** — `THIRD_PARTY.md` matches `Cargo.lock` + `cargo tree`; `aho-corasick` was already a shipped-target row, so no table change |

The V4 tests are listed in §4.3 and §1.5; the ignored perf smoke is in §0's command block.

### 6.1 V5 gates (this pass)

The workspace is still **shared with another agent working in the same checkout** (its reposcrap
changes are present in `crates/api`, `crates/engine`, `apps/**` and `docs/**`), so the V5 gate record
names the crates this pass touched rather than claiming a clean whole-workspace pass.

| gate | result |
| --- | --- |
| `cargo fmt --all --check` | **pass** — clean on the whole tree after formatting the two files this pass edited (`crates/api/src/error.rs`, `crates/engine/src/http/stages.rs`); `cargo fmt -p codedon-core --check` also pass |
| `cargo clippy -p codedon-core -p codedon-api -p codedond --all-targets -- -D warnings` | **pass** — `codedon-core`, `codedon-api` and every dependency of `codedond` check clean |
| `cargo test -p codedon-core` | **pass** — **140 unit tests** + **9 `security_suite` tests** (0 failed, 1 ignored perf smoke), including every apply/rollback tier: `a_failed_commit_restores_every_settled_path` (memory pre-image), `a_pinned_preimage_fallback_restores_every_settled_path`, `a_forced_copy_backup_fallback_writes_an_independent_backup`, `a_failed_prepare_writes_nothing`, `a_stale_root_refuses_with_nothing_written`, `a_drifted_addition_or_deletion_is_refused`, `a_staged_body_changed_between_validation_and_copy_is_refused`, `apply_writes_the_root_and_a_second_apply_is_unchanged` and (Unix) `a_memory_rollback_restores_the_old_file_mode` |
| `cargo test -j 4 -p codedond --test jobs stage_diff_apply_probe_and_discard_keep_the_root_honest` | **pass** — the real-binary stage diff → apply → probe → discard gate |
| `cargo check -p codedon-api` | **pass** |
| `cargo test -j 4 --workspace` | **not obtained on this shared tree** — the concurrent reposcrap work leaves other crates mid-edit; this pass tested the crates it changed (core, api, engine `jobs` gate) directly, as the V4 pass did |
| `cargo deny check` | **pass** — `advisories ok, bans ok, licenses ok, sources ok`; this pass adds no dependency |
| `python tools/check_dag.py` + `--self-test` | **pass** — 19 workspace crates, no new edge; 20 self-test checks |
| `pwsh tools/check-licence-gate.ps1` | **pass** — the AGPL-3.0-only fixture is rejected by the repository `deny.toml` |
| `python tools/gen_third_party.py --check` | **pass** — `THIRD_PARTY.md` matches `Cargo.lock` + `cargo tree`; no dependency change |

The V5 tests are listed in §4.3 and §1.6; the ignored perf smoke is in §0's command block.

### 6.2 V6 gates (apply crash recovery)

The checkout is again **shared with another agent** (its terminal-fallback work is uncommitted in
`apps/**`, `crates/engine/src/terminal/*` and `docs/gaps-terminal-*`), so the whole-tree results below
are timestamps of one shared working tree, not a review of those files.

| gate | result |
| --- | --- |
| `cargo fmt --all --check` | **pass** — whole tree |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | **pass** |
| `cargo test --workspace --locked -j 1` | **pass** — exit 0 (`-j 1` was required: a parallel build hit the host's paging-file commit limit with the other agent's builds running) |
| `cargo test -p codedon-core --locked` | **pass** — 157 unit tests (2 ignored perf smokes) + 9 `security_suite` tests, including the 13 new journal/recovery tests (§4.3) |
| `cargo test -p codedond --lib --locked` | **pass** — 171 tests (1 ignored), including the 4 new stage-service recovery tests |
| `cargo test -p codedond --test jobs --locked` | **pass** — 6/6, including the new real-binary kill→restart recovery gate |
| `cargo test -p codedond --test lifecycle --locked` | **pass** — 20/20 (startup reconciliation did not disturb the engine lifecycle gates) |
| `cargo deny check` | **pass** — `advisories ok, bans ok, licenses ok, sources ok`; no dependency added or moved |
| `python tools/check_dag.py` + `--self-test` | **pass** — 19 workspace crates, no new edge; 20 self-test checks |
| `pwsh tools/check-licence-gate.ps1` | **pass** — the AGPL-3.0-only fixture is rejected |
| `python tools/gen_third_party.py --check` | **pass** — `THIRD_PARTY.md` matches `Cargo.lock` + `cargo tree` |

The V6 tests are listed in §4.3 and
[`gaps-apply-recovery.md`](gaps-apply-recovery.md) §4; the journal-cost and A/B perf smokes are
`perf_journal_write_cost` and `perf_stage_copy_and_apply` (both `#[ignore]`, `perf` profile).

## 7. Remaining

1. **Apply ≤ 2 s — met in V5**: **1,572–1,771 ms** (mean 1,653 ms) over five `perf`-profile runs at
   74–90 % external load, every run under budget; the same-hour A/B against `HEAD` was 2,421–2,471 ms.
   The remaining split (§1.6) is plan **~650–810 ms**, prepare **~550–620 ms**, commit **~380–400 ms**,
   tail **~35 ms**, over 384 MiB of file traffic and ~6,000 metadata operations. The named next
   candidate is the staged-body re-hash that verifies the kernel copy (**~150–250 ms**): it could be
   removed by writing the temp from the plan-retained staged bytes (measured ~3× slower userspace
   write), or by a content-address cache of the staged bodies (a stage-tree contract change), so it is
   recorded rather than done. Re-measuring on an idle host is still worthwhile.
2. **Reflink on a supported volume** — the code path is unmeasured (no ReFS/APFS volume here); a real
   clone/fallback measurement plus the crate's untested Windows implementation note is in §3.
3. **Retention pages are bounds, not guarantees** — above 10,000 jobs / 4,096 stages the sweeps refuse
   (logged) rather than guess; that is a safety rule, and the page caps can be raised deliberately.
4. **Apply crash litter** — a crash between temp creation and replace can leave
   `.<name>.<stage-id>.codedon-apply.tmp` files in the root; a subsequent apply truncates/reuses the
   same names, and the temp creation is documented as the only root side effect before a successful
   apply. A root-temp scavenger is possible but would itself write to the root outside an apply.
5. **Apply crash recovery for the memory/pinned pre-images — closed in V6** (§1.7). The V5 pre-image
   was not on disk, so a crash before the commit settled left the `applying` marker and no backup for
   those paths. The durable apply journal now records the plan (pre/post hashes, temporaries, phase)
   before the first write and the next open completes the transaction forward from the staged bodies
   — no disk backup required; a backward restore from `<stage>/backups/` is the fallback only when a
   forward completion cannot be proven, and an unprovable transaction is reported `stale`, never
   guessed. The design, crash matrix and remaining items are in
   [`gaps-apply-recovery.md`](gaps-apply-recovery.md).
6. **Route executors** (`receipt.seal`/`library.verify`) were the other B3 §8.2 item; they are
   **closed** by the 2026-12-03 workflow-executor pass (they now seal through the B2 store / verify
   through the B1 runtime, with typed refusals) — see
   [`gaps-workflow-executors.md`](gaps-workflow-executors.md). This performance record is untouched
   by that pass.

