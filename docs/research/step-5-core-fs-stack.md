# Step 5 stack research — `codedon-core`: workspace registry, confined fs, watcher, event bus, SSE

*Research record. Written 2026-12-02. Scope: the component stack for **scaffold step 5**
(`codedon-core`: workspace registry, confined filesystem boundary, watcher, event bus, SSE
ring/replay, and the engine's `/v1/workspaces`, `/v1/files`, `/v1/events` routes) — with
[`../rebuild-core-architecture.md`](../rebuild-core-architecture.md) §2 (process model and the SSE
contract), §3.2–§3.3 (`codedon-core`/engine responsibilities, downward-only crate graph), §8.1
(files on disk), §11.1 #12 (the security-parity suite), §12 (dependency/licence policy) and §14
step 5 as the requirements. §5 (terminal) and §13 (superseded plans) are read for boundaries only:
step 5 must not absorb terminal or agent behaviour.*

**This document changes no application code.** It is a decision input: recommendations, exact
Cargo features, measured numbers, risks, and a numbered list of proposed edits to
`rebuild-core-architecture.md` (proposed, **not applied** — that document is the governing record
and an edit to it is a separate deliberate act).

It continues the numbering of [`step-3-engine-stack.md`](step-3-engine-stack.md) (E1–E15) and
[`step-4-storage-stack.md`](step-4-storage-stack.md) (E16–E25). Where it supersedes a step-3 or
step-4 finding, the difference is named in §17; where it fixes a *build* mistake in the
architecture's dependency table (the `notify` feature list), it is named in §4.8.

Evidence tags are the architecture document's own:

`[VERIFIED]` = checked against published metadata or a source file, and the check is named;
`[MEASURED]` = a number produced by a command on this machine, quoted with the command;
`[PAIR]` = read from a source document, cited; `[INFERENCE]` = engineering judgement;
`[PLANNED]` = decided but not yet true of any code; `[UNVERIFIED]` = assumed and **must be
discharged** at the named step.

**Reference convention.** An unqualified `§n.m` means `docs/rebuild-core-architecture.md`.
References that mean *this* document say "this §n.m". "the contract" means `crates/api` +
`contract/v1`.

---

## 0. The stack in one page

| layer | chosen | version (2026-12-02) | licence | why in one line |
| --- | --- | --- | --- | --- |
| directory traversal | **`ignore`** (`WalkBuilder` + `WalkParallel` + `IncrementalIgnore`) | `=0.4.35` | Unlicense OR MIT | one walker with real gitignore/hidden/type semantics, a parallel mode, and — new in 0.4.35 — a per-path matcher for watch events and one-level listings |
| watcher core | **`notify`** (ReadDirectoryChangesW / FSEvents) | `=9.0.0` | **CC0-1.0** | the maintained cross-platform primitive behind rust-analyzer/zed/watchexec; 9.0 names its rescan/overflow semantics as a `Flag::Rescan` event instead of hiding them |
| debouncing / rename stitching | **`notify-debouncer-full`** | `=0.8.0` | MIT OR Apache-2.0 | coalesces bursts (measured 300 writes → 21 events), stitches `From`/`To` renames into one `RenameMode::Both`, and exposes the `FileIdCache` seam we need to replace its expensive default |
| rename identity cache | **custom bounded `FileIdCache`** (via `notify_debouncer_full::file_id` re-export) | — | — | the recommended cache walks the whole tree inside `watch()` (**measured 531–619 ms / 10,123 files**) and follows symlinks; ours is lazy, bounded and symlink-inert |
| glob matching | **`globset`** (via `ignore`) for user globs; **`ignore`'s gitignore matcher** for ignore rules | `=0.4.22` / `=0.4.35` | Unlicense OR MIT | never hand-roll either dialect; `globset` needs `literal_separator(true)` to stop `*.rs` matching `a/b.rs` (measured) |
| file digest | **`sha2` SHA-256**, streaming 128 KiB chunks | `=0.11.3` | MIT OR Apache-2.0 | the wire contract's `FileDigest` **is** 64-hex SHA-256; measured 1.57 GiB/s and 0.44 ms per 1 MiB write — the blake3 win buys nothing here |
| atomic write | **`atomic-write-file`** (already the step-4 choice) | `=0.3.1` | BSD-3-Clause | temp in the destination directory (same volume by construction) → `sync_all` → rename; 64 KiB p50 2.18 ms, 1 MiB p50 2.77 ms |
| secret classification | **hand-rolled classifier** (~200 lines: filename classes, 12 provider prefixes, private-key header, entropy gate) | — | first-party | the policy is a security boundary and must be ours, versioned with the error codes; no candidate crate is both young/permissive *and* narrow enough |
| event ring | **one byte+count bounded ring of `Frame`s** (event | gap), `VecDeque` under a mutex | — | — | makes gaps replayable, so a reconnect after a watcher overflow is still honest; 512 × 64 KiB retained at the 32 MiB bound [MEASURED] |
| live fan-out | **`tokio::sync::broadcast`** (capacity 4096) + `tokio-stream::wrappers::BroadcastStream` | tokio `=1.54.1`, tokio-stream `=0.1.19` | MIT | already-in-tree primitive; `Lagged(n)` is exactly the `dropped` gap the contract promises |
| SSE | **`axum::response::sse`** (`Sse`, `KeepAlive`) | axum `=0.8.9` | MIT | first-class in the step-3 HTTP stack; no new transport crate |
| registry persistence | **`codedon-storage` write-behind, driven by the engine** (core owns the state machine and emits `RegistryCommand`s) | step-4 storage (landed) | — | core may not depend on the data layer (§3.2 rule 2, `tools/check_dag.py` allows only `codedon-model`); the engine persists `Write::UpsertWorkspace` / `Write::SetWorkspaceTrust` through the step-4 writer |
| path identity | **`std` canonicalize + model path algebra + a volume-traits probe** | — | — | Windows: case-insensitive, **Unicode-sensitive** (measured); macOS: case- and normalization-insensitive by default — the registry key must follow the volume, not the platform name |
| git | **argv-only `git` child** (no crate) | system git (measured 2.54.0) | — | the architecture's own rule (§11.1 #12); `git2` hides **GPL-2.0** libgit2 behind MIT/Apache metadata (verified), and `gix` is a 30-crate 0.x family for parity we would still not get |
| jobs/tasks | **deferred to step 5b**; stack recorded: `tokio::process` + platform tree-kill | tokio `=1.54.1` | MIT | not in step 5's architecture text or gate; decided now so the watcher/fs work is not designed around a missing runner |

**Five findings that change decisions rather than confirm them:**

1. **`notify-debouncer-full`'s default cache is a synchronous full-tree walk.**
   `Debouncer::watch()` calls `FileIdCache::add_path`, and the recommended `FileIdMap` implementation
   walks the path with `WalkDir::follow_links(true)`, hashing every entry's file id. Measured on a
   10,123-file tree: `watch()` **531–619 ms**, versus **0.21–0.41 ms** with `NoCache` [MEASURED].
   At monorepo scale that is seconds of blocked workspace-open, and it follows symlinks out of the
   workspace while doing it. Step 5 ships a small lazy cache instead (§4.3).
2. **`ignore` 0.4.35 grew `IncrementalIgnore`** — a per-path matcher over the same ignore files,
   explicitly built "to avoid the work of re-traversing an entire directory tree when only a few
   changes are detected" [VERIFIED source, `ignore-0.4.35/src/incremental.rs` docs]. One matcher can
   now serve the walker, the one-level listing and the watcher. But `Gitignore::matched()` alone
   **cannot** answer "is a file inside an ignored directory ignored" (measured:
   `target/x.o` → `matched=false`, `matched_path_or_any_parents=true`); the watcher must use
   `IncrementalIgnore::matched` or the `*_any_parents` form (§3.5).
3. **The SSE cursor is already an `EventId`, not a u64.** The step-2 contract's `SseEvent.id` is the
   envelope's `evt_<uuidv7>` and `EventsReplayQuery.after` is an `EventId`
   [PAIR `contract/v1/golden/SseEvent.json`, `crates/api/src/events.rs`], while step-3's research text
   says "monotonic `u64` per engine run". UUIDv7 ids survive restarts without collision and carry a
   timestamp, so gap classification gets *easier*: compare the requested id's timestamp with the
   engine start and the ring's oldest id (§9.2).
4. **A Windows junction is a real escape that only canonicalisation catches.** Created with
   `mklink /J`, Rust reports `symlink_metadata().file_type().is_symlink() == true` and both walkers
   (with `follow_links(false)`) refuse to descend [MEASURED] — but a plain `fs::read(root/link/secret)`
   succeeds and `fs::canonicalize` resolves **outside the workspace** [MEASURED]. Therefore the fs
   boundary must canonicalise the parent and containment-check it before *every* leaf access; a
   lexical `root.join(rel)` check is not enough.
5. **`notify = { default-features = false }` (as the architecture's dependency table says) does not
   build on macOS.** The FSEvents module is compiled on macOS whenever `macos_kqueue` is off, and it
   imports the `objc2-core-*` crates that only the `macos_fsevent` feature enables
   [VERIFIED source, `notify-9.0.0/src/lib.rs` + `Cargo.toml.orig`, `src/fsevent.rs`]. The feature list
   must be explicit: `default-features = false, features = ["macos_fsevent"]` (§4.8).

---

## 1. Method

1. Read `../rebuild-core-architecture.md` §2 (esp. §2.3's event row, §2.4, §2.6), §3.1–§3.4, §8.1,
   §11.1 #12, §12.1/§12.3, §13, §14 steps 4–6, §15; `../research/step-3-engine-stack.md` §5.2 (the
   SSE contract this step extends) and its §11.1 manifest; `../research/step-4-storage-stack.md`
   (the storage schema this step consumes, and its `notify` warning); `../scaffold-step1-evidence.md`
   (licence allow-list policy, open item #4), `../scaffold-step2-evidence.md` and
   `../scaffold-step3-evidence.md` (what a delivered step looks like).
2. Read the repository itself: `crates/model/src/{path/*,file.rs,event.rs,workspace.rs,job.rs,id.rs}`,
   `crates/api/src/{files,workspaces,events,routes,error}.rs`, the contract goldens and version policy,
   `crates/engine/src/http/{mod,routes,middleware}.rs`, `Cargo.toml`, `deny.toml`, `rust-toolchain.toml`.
   Step 4's `crates/storage` landed in the working tree during this pass (concurrently with this
   research); §10.3 and the registry persistence seam are written against its **actual** schema
   (`workspaces.root_path UNIQUE`, a separate `workspace_trust` row) and its actual
   `Write::UpsertWorkspace` / `Write::SetWorkspaceTrust` commands, not against the proposal in the
   step-4 research record.
   The point of this pass is to find where the *written* step-5 plan, the governing architecture text
   and the *already-committed* step-2/3 code disagree: the SSE cursor (step-3 text vs step-2
   contract), the `notify` feature list (architecture table vs source), the `types` query
   deserializer (contract type vs `serde_urlencoded`), the gate's §11.1 #12/#13 reference, and the
   missing gap frame/trust route (§0, §9, §11.6).
3. Queried the **crates.io API** on 2026-12-02 for every candidate: latest stable version, publication
   date, SPDX licence, `rust_version`, edition, feature map, dependency list, owners/downloads
   (`/api/v1/crates/<name>`, `/<name>/<version>`, `/<name>/<version>/dependencies`, `?q=` searches for
   the secret-detection survey). Every version in §2 is a transcript of those calls.
4. Read primary sources where behaviour decides: `ignore` 0.4.35 `walk.rs`/`gitignore.rs`/
   `incremental.rs`; `notify` 9.0.0 `lib.rs`/`config.rs`/`error.rs`/`windows.rs`/`inotify.rs`/
   `fsevent.rs`/`Cargo.toml.orig`; `notify-types` 2.3.1 `event.rs`; `notify-debouncer-full` 0.8.0
   `lib.rs`/`cache.rs`/`file_id_map.rs`; `notify-debouncer-mini` 0.8.0 `lib.rs`;
   `atomic-write-file` 0.3.1 `lib.rs`/`unix.rs`; `globset` 0.4.22 docs; `xxh3` 0.2.0 source;
   libgit2's `COPYING` (linking exception + GPL-2.0), git's ignore-matching behaviour via the real
   `git` binary.
5. **Wrote two probes and measured them** (this Windows host; `cargo 1.99.0`; raw release profile
   with `lto = false` for probes, `lto = "fat"` only for the size probe; raw outputs in §15):
   - **component probe** (`%TEMP%\codedon-step5\probe`): traversal (`ignore` 4 configurations,
     `walkdir`, `jwalk`), the incremental matcher, hashing (sha2/blake3/xxhash-rust/xxh3/crc32fast,
     streaming + small-file + 1 MiB), the watcher (raw `notify`, debouncer-full, debouncer-mini:
     latency, 500-file burst, file and directory rename), debouncer watch-startup cost with and
     without the recommended cache, atomic write latency, Windows long/verbatim paths, canonicalise,
     junction escape, volume case/normalisation traits, the ring + broadcast + SSE frame cost, globset
     and gitignore matching semantics, `file-id`/`same-file`/unicode-normalisation.
   - **dependency probe** (`%TEMP%\codedon-step5\min`): the exact chosen set, for closure count,
     build time, stripped binary size, and a `cargo deny check licenses` run against the repository's
     allow-list plus the proposed additions (and a run *without* them, to prove the gate bites).
   - **git probe**: a 6,082-file repository; `git status --porcelain=v2 -z`, `git diff --numstat`,
     `git rev-parse`, `git worktree add`, `git check-ignore` case behaviour, with a measured
     process-spawn baseline.
6. Did not inspect `../scraplibrary` beyond what the architecture document already cites; this pass is
   about current components and the code that exists in this repository.

Host: Windows 11 (NT 10.0.26200), Intel i9-12900KF (16C/24T), 68.5 GB RAM, NTFS on C:,
`rustc 1.99.0 (b940084d7 2026-09-28)`, `cargo 1.99.0 (5f94df478 2026-08-27)`, `cargo-deny 0.22.2`,
`git 2.54.0.windows.1`. Build-time numbers are comparable to each other, not to a cold CI cache.

**Not measured:** macOS (no Mac in this session) — FSEvents rename/rescan behaviour, APFS
case/normalisation probes, `fs::rename`/`sync_all` durability, and the `PollWatcher` fallback are
`[UNVERIFIED — step 5 CI on macos-14]`. Linux is out of scope for the shipped product and appears
only where a backend's semantics differ.

---

## 2. Version table (crates.io API, fetched 2026-12-02)

### 2.1 Chosen

| crate | latest stable | published | licence | MSRV | edition | role |
| --- | --- | --- | --- | --- | --- | --- |
| `ignore` | **0.4.35** | 2026-11-22 | Unlicense OR MIT | 1.88 | 2024 | walker, gitignore/hidden/type filters, `IncrementalIgnore` |
| `globset` (transitive of `ignore`) | **0.4.22** | 2026-11-22 | Unlicense OR MIT | 1.88 | 2024 | user glob patterns (search filters, task patterns) |
| `walkdir` (transitive of `ignore`/`notify`) | 2.5.1 | 2026-11-21 | Unlicense/MIT | — | 2018 | `ignore`'s directory iterator; `notify` PollWatcher |
| `same-file` (transitive) | 1.0.6 | 2020-01-11 | Unlicense/MIT | — | 2018 | symlink-loop detection inside `walkdir` |
| `notify` | **9.0.0** | 2026-11-21 | **CC0-1.0** | 1.91 | 2024 | OS notification backends (RDCW / FSEvents) |
| `notify-types` (transitive) | 2.3.1 | 2026-11-15 | MIT OR Apache-2.0 | 1.91 | 2024 | event vocabulary (`EventKind`, `Flag::Rescan`) |
| `notify-debouncer-full` | **0.8.0** | 2026-11-21 | MIT OR Apache-2.0 | 1.91 | 2024 | debounce, rename stitching, `FileIdCache` seam |
| `file-id` (transitive, re-exported) | 0.2.3 | 2025-08-03 | MIT OR Apache-2.0 | 1.77 | 2021 | volume+file identity for rename/registry collision |
| `xxhash-rust` (transitive of `notify`) | 0.8.21 | 2026-11-15 | **BSL-1.0** | — | 2018 | notify's internal event hash (not ours) |
| `sha2` | **0.11.3** | 2026-11-30 | MIT OR Apache-2.0 | 1.88 | 2024 | `FileDigest` = SHA-256, streaming |
| `digest` (transitive) | 0.11.3 | 2026-05-03 | MIT OR Apache-2.0 | 1.88 | 2024 | `sha2` traits |
| `unicode-normalization` (macOS only) | **0.1.26** | 2026-10-16 | (MIT OR Apache-2.0) AND Unicode-3.0 | 1.36 | 2018 | NFC/NFD registry keys on APFS/HFS+ |
| `tinyvec` (transitive) | 1.13.3 | — | MIT OR Apache-2.0 / Zlib | — | 2018 | `unicode-normalization` |
| `tokio-stream` | **0.1.19** (feature `sync`) | 2026-07-22 | MIT | 1.71 | 2021 | `BroadcastStream` for SSE fan-out |
| `futures-util` (already transitive) | 0.3.34 | 2026-08-11 | MIT OR Apache-2.0 | 1.71 | 2018 | stream combinators for the SSE stream |
| `atomic-write-file` (step-4 choice) | **0.3.1** | 2026-08-11 | BSD-3-Clause | 1.85 | 2024 | atomic replace for file writes and `workspace.json` |
| `tokio` (already in tree) | 1.54.1 | 2026-10-21 | MIT | 1.85 | 2021 | `broadcast`, `mpsc`, `fs`, (step 5b: `process`) |
| `axum` (already in tree) | 0.8.9 | 2026-04-14 | MIT | 1.80 | 2021 | `Sse`/`KeepAlive` |
| `tempfile` (dev-only, already) | 3.27.0 | 2026-03-11 | MIT OR Apache-2.0 | 1.63 | 2021 | fixture workspaces in tests |
| `cargo-deny` (dev tool, pinned) | 0.22.2 | — | — | — | — | licence/ban/source gate |

### 2.2 Evaluated and rejected (or deferred)

| crate | latest stable | published | licence | verdict |
| --- | --- | --- | --- | --- |
| `jwalk` | 0.9.0 | 2026-08-05 | MIT | **reject for v1; watch list for the index step.** Measured 2.6× faster at *raw* traversal (4.66 ms vs 12.7 ms / 10k files) but has no ignore/hidden/gitignore semantics, so step 5 would run two walkers and two path models. `ignore`'s parallel walker is 14.7 ms / 10k *with* the filters applied [MEASURED]; revisit at step 8 only if walk time shows up in a profile. |
| `walkdir` | 2.5.1 | 2026-11-21 | Unlicense/MIT | **reject as the product walker.** It is the right *primitive* (and stays transitive), but matching ripgrep/git ignore semantics on top of it means re-implementing `ignore`. |
| `notify`'s internal walker | — | — | — | never used for product traversal; it exists to register recursive watches and to fingerprint the debouncer cache. |
| `notify-debouncer-mini` | 0.8.0 | 2026-11-21 | MIT OR Apache-2.0 | **reject.** No rename stitching and no file-id tracker: measured 42 debounced events for the same 300-write burst where full produced 21, and it cannot give `file.renamed` its `old_path`. |
| `watchexec` | 8.4.4 | 2026-10-06 | Apache-2.0 | **reject.** It is a full "watch → filter → spawn command" framework (signals, process control, its own ignore filterers) layered on `notify`; we need events in the engine, not actions. Taking it for a filter layer we already have is more surface, not less. |
| `watchexec-events` | 6.1.3 | 2026-10-02 | Apache-2.0 OR MIT | not needed (its event types are its framework's). |
| `hotwatch` | 0.5.0 | 2023-06-01 | MIT OR Apache-2.0 | **reject.** No release in 3.5 years; a convenience wrapper over `notify` with less control. |
| `notify`'s `macos_kqueue` feature | — | — | — | **do not enable.** kqueue keeps an fd per watched file (`MaxFilesWatch` on large trees, notify docs); FSEvents is the macOS backend. |
| `wax` | 0.7.0 | 2026-01-29 | MIT | **reject.** A different glob dialect (not gitignore), `nom`-based, default feature pulls `walkdir`, and its manifest pins a **2021 placeholder `pori =0.0.0`** exactly [VERIFIED crates.io deps] — a build-fragility smell for a boundary we already cover with `globset`+`ignore`. |
| `glob` | 0.3.4 | 2026-07-21 | MIT OR Apache-2.0 | **reject.** No ignore-file semantics, no case control, no set pre-compilation; `globset` wins on every axis. |
| `globwalk` | 0.9.1 | 2024-01-06 | MIT | **reject.** Stale, thin wrapper over `globset`+`walkdir`; no maintainer signal. |
| `regex` (hand-rolled globs) | 1.13.2 | 2026-11-18 | MIT OR Apache-2.0 | **reject for matching.** A regex is not a glob (`**`, separator rules, gitignore negation) and would be a second, subtly different dialect. `regex` stays for search/replace, not for path matching. |
| `blake3` | 1.8.9 | 2026-12-01 | CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception | **reject for the wire digest.** 1.65× faster than SHA-256 (2,590 vs 1,569 MiB/s) but the contract's `FileDigest` *is* SHA-256 [PAIR `crates/model/src/file.rs`], a change would silently reinterpret stored digests, and it adds a `cc`/assembly build dependency and three licence branches (one with an SPDX exception id). Watch list if the index ever hashes multi-GB assets. |
| `xxhash-rust` / `xxh3` / `twox-hash` | 0.8.21 / 0.2.0 / 2.1.5 | — | BSL-1.0 / MIT OR Apache-2.0 / MIT | **reject for user-content identity.** Measured 4.4 GiB/s (streaming) and 17.8 GiB/s (one-shot) but **non-cryptographic**: an accidental or adversarial collision silently defeats save-conflict detection and "same file" dedupe. `xxhash-rust` is already in the graph through `notify`; `xxh3`'s one-shot-only API is also the wrong shape for streaming a large file. |
| `crc32fast` | 1.5.6 | 2026-11-24 | MIT OR Apache-2.0 | stays for the draft-journal CRC (step 4), not for file identity. |
| `ringbuf` | 0.6.0 | 2026-10-30 | MIT OR Apache-2.0 | **reject.** A lock-free SPSC ring for one producer/one consumer; the event ring has many producers and per-subscriber cursors, and a `Mutex<VecDeque>` measured 0.1 µs/push at 64 KiB. A lock-free ring here is complexity for a non-bottleneck. |
| `async-broadcast` | 0.7.2 | 2024-12-23 | MIT OR Apache-2.0 | **reject.** `tokio::sync::broadcast` is already in the tree and its `Lagged(n)` is the exact semantics the contract names. |
| `dunce` | 1.0.5 | 2024-08-04 | CC0-1.0 OR MIT-0 OR Apache-2.0 | **reject.** The model's `AbsolutePath` already strips `\\?\`/verbatim prefixes [PAIR `crates/model/src/path/absolute.rs`]; the reverse conversion is a 10-line function in `codedon-core`. No third licence branch needed. |
| `gix` | 0.91.0 | 2026-11-22 | MIT OR Apache-2.0 | **reject for v1; watch list.** MSRV 1.95, ~30 version-locked `gix-*` crates, a `default` feature set (`max-performance`, `extras`, `basic`…) that must be dismantled, and still not exact `git status` parity (filters/attributes, submodules, sparse checkout, hooks). The measured shell-out cost (§12.2) is acceptable. |
| `git2` | 0.21.0 | 2026-05-18 | MIT OR Apache-2.0 (crate metadata) | **reject.** `libgit2-sys` 0.18.8+1.9.7 bundles **libgit2 1.9.7, licensed GPL-2.0 with a linking exception** [VERIFIED libgit2 `COPYING`]. `cargo deny` sees only the crate metadata (`MIT OR Apache-2.0`) and therefore *cannot* see it — the licence gate is blind to this one, which is exactly why it must not enter the graph. |
| `command-group` | 5.0.1 | 2023-11-18 | Apache-2.0 OR MIT | **reject for the job runner.** Stale (winapi 0.3, 2023); process-tree kill belongs in `codedon-platform` (step 12) where OS calls already live. |
| `duct` / `xshell` | 1.1.2 / 0.2.7 | 2026-09-03 / 2024-11-16 | MIT / MIT OR Apache-2.0 | **reject.** `duct` is synchronous and has no tree-kill; `xshell` is a build-script DSL whose quoting hides argv mistakes. The job runner is argv-only `tokio::process` (§13). |
| `zxcvbn` | 3.1.2 | 2026-11-29 | MIT | **reject.** Password *strength* estimation, not secret detection; brings `fancy-regex`, `itertools`, `time`, wasm bindings. Entropy alone is one part of our classifier. |
| `secretshape` | 0.1.0 | 2026-07-14 | MIT OR Apache-2.0 | **watch list only.** The right shape (provider-prefix + structural checks, 2 deps) but 0.1.0 with ~559 recent downloads; a security boundary should not be a 0.1.0 dependency. Re-evaluate at 1.0 or if our ruleset drifts. |
| `secrets_scanner` / `secretscan` / `ripsecrets` / `rustleaks-core` | 0.2.3 / 0.2.5 / 0.1.11 / 0.3.0 | — | MIT (all four) | **reject.** Full scanners (Aho-Corasick + regex + entropy, gitleaks-compatible rulesets, CLI/redaction surface, 10–23 deps); we need a classifier with a *closed* false-positive policy inside an existing error-code boundary, not a scanner product (§7.6). |
| `memmap2` | — | — | — | already rejected in step 4 and still not needed: file reads are chunked `read`, not maps (no `unsafe`). |

### 2.3 What is *not* a version question

- **`notify`'s features are the build.** The default (and mandatory-on-macOS) feature is
  `macos_fsevent`; turning defaults off without re-adding it breaks the macOS build
  [VERIFIED source]. Pin `notify = { version = "=9.0.0", default-features = false, features =
  ["macos_fsevent"] }` so a future default change cannot silently remove FSEvents.
- **The debouncer and `notify` versions move together.** `notify-debouncer-full` 0.8.0 requires
  `notify ^9.0.0` and `notify-types ^2.3.1`; pin all three exactly at the workspace root (or use the
  re-exports) so a `cargo update` cannot produce a debouncer built against a different event shape.
- **`xxhash-rust` is not optional inside `notify`.** It is an unconditional dependency of `notify`
  9.0.0 [VERIFIED `Cargo.toml.orig`], so BSL-1.0 enters the graph with the watcher whether we use
  hashing or not — the allow-list change in §14.4 is *load-bearing*, not cosmetic.
- **`ignore`'s licence field on `walkdir`/`same-file` is non-SPDX** (`Unlicense/MIT`). `cargo-deny`
  0.22.2 parses it as a disjunction and accepts the MIT branch [MEASURED: 0 violations with the
  current allow-list + the two additions], but the pin on `cargo-deny` in CI is what keeps that
  parse stable.

---

## 3. Traversal: `ignore` 0.4.35 — two builder profiles and one matcher

### 3.1 Decision

`codedon-core` depends on `ignore = "=0.4.35"` and never walks with anything else. There are
**three consumers** of the same crate:

| consumer | API | configuration |
| --- | --- | --- |
| file tree (`GET /v1/files`, recursive walk for bulk ops) | `std::fs::read_dir` for one level + `IncrementalIgnore` for the `ignored` flag; `WalkBuilder::build_parallel` for recursive work | show hidden files, gitignore rules, no VCS internals, `.git` files not descended |
| index / search (step 8) | `WalkBuilder::build_parallel` | hide hidden, gitignore + global + exclude, `require_git(true)`, `parents(true)`, `max_filesize` |
| watcher event filter (§4) | `IncrementalIgnore::matched` | same filter set as the tree profile, rebuilt when an ignore file changes |

```toml
# crates/core/Cargo.toml
ignore = "=0.4.35"
```

### 3.2 Why — the semantics that would otherwise be re-implemented

`ignore` is the ripgrep walker. The relevant facts, from its source:

- `hidden` (default **on**) skips dotfiles; `parents` (default **on**) reads `.gitignore` from
  ancestor directories; `ignore` (default **on**) reads `.ignore` files with gitignore semantics;
  `git_ignore`/`git_global`/`git_exclude` (all default on) read the repo's three rule sources;
  `require_git` (default **off**) controls whether gitignore rules apply outside a repo;
  `ignore_case_insensitive` (default **off**) "process[es] ignore files case insensitively"
  [VERIFIED `ignore-0.4.35/src/walk.rs`].
- `build_parallel()` returns a `WalkParallel` driven by `ParallelVisitor` with N threads; measured
  14.7 ms vs 35.6 ms serial on 10k files [MEASURED §3.3].
- `follow_links(false)` is the default and the right setting: symlinks are reported as entries, not
  descended. `max_filesize`, `max_depth`, `same_file_system`, `sort_by_file_path`, `filter_entry`,
  `add_ignore` and `overrides` cover the rest of what a file tree and an index need.
- `overrides` (`OverrideBuilder`) is how step 8's user "search include/exclude" patterns should be
  expressed — same gitignore dialect as the rest, no second matcher.

The profiles this step uses:

```text
Tree (visible files, one level or recursive):
  hidden(false)                 # dotfiles are visible in an IDE tree
  git_ignore(true) git_global(true) git_exclude(true) ignore(true)
  parents(false)                # a registered root is the boundary; nothing above it applies
  require_git(true)             # gitignore is honoured only where git would honour it
  ignore_case_insensitive(volume_or_git_core_ignorecase)   # §5.2
  follow_links(false)
  filter_entry(not a VCS-internal directory: .git .hg .svn .bzr)

Index (step 8):
  hidden(true) parents(true) require_git(true) follow_links(false)
  max_filesize(Some(settings.index_max_file_bytes))        # default 4 MiB
```

**Why `require_git(true)` and `parents(false)` for the tree.** A stray `.gitignore` in a plain
folder is not git's rule and hiding files because of it is surprising; a workspace root that is a
*subdirectory* of a git repo, on the other hand, is exactly the case where `parents(true)` gives
git-parity. The tree is one directory level (the contract has no recursive-list route), so parent
rules matter less; the index profile takes `parents(true)` so search results match `git grep`.
Both choices are tests, not comments (§11.7).

### 3.3 Measured [MEASURED 2026-12-02, synthetic tree: 40 dirs × 152 entries + 4,000 ignored
build/ objects + `.git`, 10,166 entries on disk]

| configuration | entries returned | median | best |
| --- | --- | --- | --- |
| `ignore` parallel, tree profile (hidden shown, gitignore, VCS filter off) | 6,125 | **14.70 ms** | 13.84 ms |
| `ignore` **serial**, same | 6,125 | 35.55 ms | 32.05 ms |
| `ignore` parallel, index profile (hidden hidden) | 6,081 | **13.14 ms** | 12.87 ms |
| `ignore` parallel, no filters at all | 10,166 | 9.52 ms | 8.71 ms |
| `walkdir` (no filters) | 10,166 | 11.81 ms | 10.57 ms |
| `jwalk` (no filters) | 10,166 | **4.66 ms** | 4.20 ms |

Semantics verified in the same run: `build/` excluded (gitignore), `trace.log` excluded,
`keep.log` whitelisted by `!keep.log`, hidden `.hidden` present because hidden is shown,
`.git/HEAD` present because **hidden files are shown and no VCS filter was applied** — see §3.4.
Both serial and parallel `ignore` are fast enough that walk time is not step 5's problem; the index
can revisit `jwalk` only with a profile in hand.

### 3.4 The VCS-internals leak (measured) and the filter that closes it

Because the tree profile shows hidden files, `.git` is a visible directory and `ignore` does not
special-case it (it reads `.git/info/exclude`, it does not skip the directory). The measured entry
count included `.git/HEAD`. For an IDE that *refuses* VCS internals in its fs boundary, listing them
is a lie, and walking `.git/objects/pack` is a multi-hundred-megabyte waste. The tree profile adds:

```rust
builder.filter_entry(|entry| {
    let name = entry.file_name().to_string_lossy();
    !matches!(name.as_ref(), ".git" | ".hg" | ".svn" | ".bzr")
});
```

and the one-level listing skips the same names. This is the same set the fs boundary refuses
(§11.3), so "what you can see" and "what you can read" agree. A test asserts no `.git/` entry can
appear in a listing or walk.

### 3.5 `IncrementalIgnore` — the watcher's and listing's matcher

`ignore` 0.4.35 added `IncrementalIgnore` [VERIFIED source + docs]:

- built from a `WalkBuilder` via `build_matchers()`; one matcher per root; paths are **root-relative**;
- caches ignore files per directory and checks a single path against every relevant parent;
- applies hidden, min/max depth and max filesize, but not entry predicates (so our VCS filter is
  applied separately on the path components);
- is **a snapshot at directory granularity**: edits to an ignore file are not observed until a new
  matcher is built;
- the docs warn it is much slower per path than traversal and must not be used to walk.

Three consequences for step 5:

1. **Watcher events are filtered with `matched()`**, which resolves parent-directory rules. Measured
   on a real `.gitignore`, `Gitignore::matched("target/x.o")` is `false` while
   `matched_path_or_any_parents` is `true` [MEASURED]; a watcher built on the simple form would emit
   events for every build artifact. `IncrementalIgnore` treats ancestors correctly (its own probe:
   `build/` ignored, `build/o0001.o` ignored, `keep.log` whitelisted).
2. **When an event path *is* an ignore file** (`.gitignore`, `.ignore`, `.git/info/exclude`, a
   configured custom file), the workspace's matcher must be rebuilt before the next event is
   filtered, then the ignore file itself is still reported as `file.changed` (it is a visible file).
3. **One-level listings** use `std::fs::read_dir` + `matched()` for the per-entry `ignored` flag,
   instead of a walker per request. Measured: build + 6,040 matcher queries = 34.35 ms, i.e. ~5.6 µs
   per query including the first-call directory loads [MEASURED]; a listing of 500 entries is
   therefore sub-millisecond after the matcher is warm.

### 3.6 Windows and macOS specifics

- **Windows long paths.** `MAX_PATH_TEXT` in the model is 32,767 characters
  [PAIR `crates/model/src/path/rules.rs`]; the OS needs a `\\?\` (or `\\?\UNC\`) prefix to exceed
  `MAX_PATH`. Measured on this host: a 307-character directory and a 316-character file were created
  with the *plain* path (this machine has long-path support enabled), `\\?\` worked, and
  `std::fs::canonicalize` returns a verbatim `\\?\C:\...` path even for short paths [MEASURED]. Do
  **not** rely on the host setting: `codedon-core` converts model paths to an `FsPath` that (a)
  renders native separators, (b) prefixes `\\?\`/`\\?\UNC\` whenever the path exceeds ~240 UTF-16
  units **or** the volume's long-path support is unknown, and (c) never hands a verbatim path to
  `Display`/JSON (the model already strips the prefix when parsing; `crates/model/src/path/absolute.rs`
  handles `//?/` and `//?/UNC/`). The step-5 gate includes a >260-character workspace fixture on
  `windows-2025` with the default registry setting.
- **macOS Unicode.** APFS/HFS+ compare names normalization-insensitively (HFS+ stores NFD; APFS
  normalisation-insensitive but preserving). Two spellings of `é` name one file. The registry key
  must NFC-normalise on macOS (§10.4). `unicode-normalization` is a macOS-target dependency only,
  because on Windows it would be *wrong*: measured, this NTFS volume is
  `normalization_insensitive=false` — NFC and NFD names are two distinct files [MEASURED].
- **Case.** Measured `case_insensitive=true` on this NTFS volume; macOS default volumes are too, but
  APFS can be formatted case-sensitive. Probe per volume (§10.4), never assume from the OS name.
- **Junctions/reparse points.** §0 finding 4: `is_symlink()` returns true for a junction and walkers
  do not follow it, but a direct path access through it resolves outside the root. The walker can
  list it as `FileKind::Symlink`; every leaf access must containment-check a canonicalised parent
  (§11.3).
- **Network volumes.** A workspace root on SMB/NFS is allowed for opens but the watcher is not
  reliable there; the engine detects the volume (platform service, step 12; a temporary
  `GetDriveTypeW`/`statfs` check lives behind a trait until then) and uses a `PollWatcher`-backed
  debouncer with a 2 s interval, plus a `watcher_degraded` state surfaced in `/v1/health` (§4.5).

### 3.7 Rejected alternatives

`walkdir` (no filters), `jwalk` (no filters; watch list for step 8), `notify`'s registration walker
(not a product walker), `glob`/`globwalk`/`wax` (§5.4), a hand-rolled `read_dir` recursion (the
gitignore dialect is the hard part and `ignore` already owns it), and `gix`'s `dirwalk` (rejected with
`gix` in §12).

---

## 4. Watcher: `notify` 9.0.0 + `notify-debouncer-full` 0.8.0 + a custom identity cache

### 4.1 Decision

`codedon-core` owns **one watcher supervisor for the whole engine**, not one per workspace (§4.6).
It depends on:

```toml
notify = { version = "=9.0.0", default-features = false, features = ["macos_fsevent"] }
notify-debouncer-full = { version = "=0.8.0", default-features = false, features = ["macos_fsevent"] }
```

and uses the re-exports `notify_debouncer_full::{notify, file_id}` so the debouncer and the
event/id types cannot drift apart. The exact configuration:

| concern | setting | reason |
| --- | --- | --- |
| backend | `notify::RecommendedWatcher` (ReadDirectoryChangesW on Windows, FSEvents on macOS) | native, recursive, one kernel handle per root on Windows; FSEvents streams on macOS |
| backend fallback | `notify::PollWatcher` for network volumes only, `with_poll_interval(2 s)` | no native events on SMB/NFS; polling is the honest fallback (notify docs) |
| recursive? | `RecursiveMode::Recursive` for a root | the product watches the workspace, not a list of files |
| symlink following | `notify::Config::with_follow_symlinks(false)` | default is **true**; following links would watch outside the root and loop |
| event mask | `EventKindMask::CORE` (create/remove/all modify; excludes access) | access events are noise and can overflow queues; CORE still includes metadata and rename kinds |
| path separators | `WindowsPathSeparatorStyle::Slash` | the wire and the model are forward-slash; event paths arrive pre-normalised |
| debounce timeout | **200 ms** | measured 0.41 ms native latency leaves plenty; 300 writes over 20 files collapsed to 21 events at 200 ms [MEASURED]; shorter would emit more, longer hurts typing feedback |
| tick rate | **50 ms** (`Config::with_tick_rate`) | default is timeout/4 = 50 ms; explicit so a timeout change cannot make emission granularity coarse |
| cache | **custom bounded lazy `FileIdCache`** (§4.3) | the recommended cache walks the whole tree in `watch()` [MEASURED] |
| handler | a closure calling `tokio::sync::mpsc::Sender::try_send` | no `tokio` feature on the debouncer needed; `try_send` is callable from the debouncer thread |
| channel depth | 4,096 `DebounceEventResult` batches | bounded; overflow flips a flag that schedules a rescan (§4.7) |
| WSL / Docker-on-mac | documented non-goal for v1 (notify's own known-limits sections) | the product ships native Windows and macOS |

The bus-facing event mapping (debounced kinds → contract events) is in §11.3; the important
watcher-level decisions are below.

### 4.2 Measured [MEASURED 2026-12-02, NTFS, 24 logical cores]

| measurement | result | why it matters |
| --- | --- | --- |
| raw `notify` write→event latency, 40 sequential writes | **p50 0.41 ms, p95 0.66 ms** | the OS layer is not the latency budget; debounce dominates |
| raw 500-file burst | 1,553 raw events (≈3 per file: create + modify + directory modify) in 135.7 ms of writes | raw events are ~3× the operations; debouncing is required, not optional |
| debouncer-full, 300 writes over 20 files, 200 ms | **21 debounced events, 21 distinct paths** | per-path coalescing works; no duplicate `Modify` after `Create` |
| debouncer-mini, same burst | 42 events | full is materially better |
| file rename `a → b` (full) | one `Modify(Name(Both))` with **both paths** in order | gives `file.renamed.old_path` without heuristics |
| directory rename `dir-old → dir-new` (full) | one `Modify(Name(Both))` | directory entries are representable (`kind: directory`) |
| raw directory rename (no debouncer) | two events, `From` then `To` | pairing is the debouncer's job |
| debouncer-full `watch()` on 10,123 files, recommended cache | **531–619 ms** | unacceptable on the workspace-open path at scale |
| same with `NoCache` | **0.21–0.41 ms** | the kernel watch is cheap; the cache walk is the cost |

### 4.3 The recommended cache is not shippable — the custom `FileIdCache`

`Debouncer::watch()` calls `data.cache.add_path(path, recursive_mode)`; the trait's **default**
`add_path` walks with `WalkDir::new(path).follow_links(true)` and calls `add_single_path` for every
entry [VERIFIED `notify-debouncer-full-0.8.0/src/cache.rs`]. On Windows/macOS `RecommendedCache` is
`FileIdMap`, so this walk happens on every watch registration. Costs, measured and inferred:

- **531–619 ms per 10k files** [MEASURED] — seconds for a monorepo, on the UI's open path;
- the walk **follows symlinks**, so it fingerprints entries outside the workspace and can traverse a
  link farm or a cloud-sync placeholder tree;
- memory is O(files) (`FxHashMap<Arc<Path>, FileId>` + a children index), retained for the session.

`codedon-core` implements `FileIdCache` itself:

```text
BoundedLazyIdCache {
  ids:    FxHashMap<Arc<Path>, FileId>,   // cap 100k entries, evict oldest-inserted (FIFO) beyond it
  max:    usize,
}
impl FileIdCache for BoundedLazyIdCache {
  cached_file_id(path)  -> ids.get(path)                    // never touches disk
  add_single_path(path) -> file_id::get_file_id(path) into the map (if under cap)
  add_path(path, _)     -> add_single_path(path)            // OVERRIDE the trait default: never walk
  remove_path(path)     -> remove path and its children by prefix scan (bounded)
}
```

- Rename stitching then works for files the engine has already observed (created/modified while
  watched, or listed/read/statted — the fs boundary also feeds ids opportunistically).
- A rename of a file that predates the watch and was never observed may arrive as `From`+`To` without
  a shared tracker. On Windows RDCW the kernel reports old and new names in one event, so
  `RenameMode::Both` is still available; on macOS FSEvents it is not, and the honest fallback is
  delete+create. That trade is accepted and tested on hardware (§20 #2), because the alternative is a
  half-second tree walk on every open.
- `file-id` is **not** a direct dependency: `notify_debouncer_full::file_id` re-exports the exact
  version the debouncer uses.

### 4.4 Missed events are surfaced, not hidden

All three backends report a lapse as an event, not as silence:

| backend | native signal | notify 9 mapping | step-5 action |
| --- | --- | --- | --- |
| Windows RDCW | `ERROR_NOTIFY_ENUM_DIR` (buffer overflow) | `EventKind::Other` + `Flag::Rescan` (`emit_rescan`) [VERIFIED `windows.rs`] | schedule a rescan, emit gap |
| inotify | `IN_Q_OVERFLOW` | `EventKind::Other` + `Flag::Rescan` [VERIFIED `inotify.rs`] | (Linux not shipped; same handling) |
| FSEvents | `kFSEventStreamEventFlagMustScanSubDirs` with user/kernel drop | `EventKind::Other` + `Flag::Rescan`, `info = "rescan: user dropped"` / `"rescan: kernel dropped"` [VERIFIED `fsevent.rs`] | schedule a rescan, emit gap |
| debouncer-full | `event.need_rescan()` | rescans its cache, emits the event (and `DebouncedEventBatch::Rescan` in mini) [VERIFIED `lib.rs`] | **our** rescan + gap; do not treat as a file event |

The watcher adapter therefore treats a rescan event as: publish a replayable `gap{reason:"watcher_rescan"}`
frame (§9.6), then walk the affected workspace roots with the index profile and diff against a
size+mtime+digest cache to publish the changes it can prove. The rescan is **capped** (10,000
changes per root per rescan); beyond that it publishes `gap{reason:"rescan_required"}` and leaves the
rest to the client's next explicit list/search — an honest ceiling, never a silent partial diff.

### 4.5 Backend per volume

A network volume has no reliable native stream. The supervisor probes each root's volume at open
(the platform service, step 12, behind a `VolumeHost` trait until then):

- **local** (NTFS/APFS/HFS+): `RecommendedWatcher` + debouncer-full;
- **network**: `PollWatcher` + debouncer-full at 2 s, and `workspace.watcher = degraded` with the
  reason `network_volume_polling` in `/v1/health`;
- **unsupported/unknown**: PollWatcher at 5 s, degraded state.

Two debouncer instances (one per watcher type) are acceptable because they are both constructed once
at engine start; their events feed the same channel. This keeps the honest fallback visible in
`doctor` instead of pretending events work.

### 4.6 One supervisor for all roots

- **One debouncer per watcher backend**, with workspace roots registered through
  `Debouncer::watch` / notify's `update_paths` batch. On macOS, adding N independent FSEvents roots
  one call at a time rebuilds the stream O(N²) times; notify documents batching via `update_paths`
  [VERIFIED `notify` docs]. Step 5 registers/unregisters in one batch per engine operation.
- **Root attribution**: for each event path, the deepest registered workspace root that contains it
  wins (nested workspaces are allowed, §10.5). If no root matches, the event is dropped (a watch on a
  root that has since been removed).
- Each watcher thread is a named OS thread; core keeps a `WatcherHandle` per backend and stops the
  debouncer on `close`/shutdown. `Debouncer::stop()` is synchronous; shutdown waits ≤ 1 s.
- FSEvents limits are documented by notify: combined stream roots are capped at
  `floor(soft RLIMIT_NOFILE / 12)` per process (21 at the default 256) with `MaxFilesWatch` on
  overflow; step 5 treats `MaxFilesWatch` as `workspace.watcher = failed(reason)` + a banner, never
  as a crash. Raising the limit is a user/OS action, and the engine cannot do it for them.

### 4.7 Backpressure from the watcher

The debouncer calls our handler on its own thread. The handler is:

```rust
let sink: tokio::sync::mpsc::Sender<DebounceEventResult> = ...; // bounded 4,096
new_debouncer_opt(config, move |batch| {
    if sink.try_send(batch).is_err() {
        overflow_flag.store(true, Ordering::Release);   // coalesced, checked by the async pump
    }
}, cache)
```

- A full channel does **not** block the debouncer (blocking there would stall event delivery and the
  kernel buffers behind it). It sets an overflow flag.
- The async pump drains the channel; when it observes the flag, it discards the queued batches,
  performs one rescan (§4.4) and publishes `gap{reason:"watcher_overflow"}`. This is the same honest
  ceiling as a backend-level drop, with the count recorded.
- Digest computation for `file.changed` happens in the async pump, never in the debouncer thread, so
  a slow disk cannot stop coalescing.

### 4.8 The `notify` feature trap (breaks macOS if copied verbatim)

The architecture's §12.1 row says `notify` **9 (default-features off)**. Verified from source:
`notify-9.0.0/src/lib.rs` compiles `pub mod fsevent` on macOS whenever `macos_kqueue` is off, and
`fsevent.rs` begins with `use objc2_core_foundation as cf; use objc2_core_services as fs;` — those
crates are optional and only the `macos_fsevent` feature enables them
[VERIFIED `Cargo.toml.orig`: `macos_fsevent = ["objc2-core-foundation", "objc2-core-services"]`].
So `default-features = false` alone is a macOS **compile failure** (or, if a future version stubs the
module, a silent loss of FSEvents). The correct pin is the one in §4.1. The `macos_fsevent` feature is
also required on `notify-debouncer-full`, whose default does the same re-export.

### 4.9 Rejected watcher alternatives

`notify-debouncer-mini` (no rename stitching; measured worse coalescing), `watchexec` (an action
framework, not a watcher), `hotwatch` (stale), `macos_kqueue` (fd-per-file, `MaxFilesWatch`), raw
`notify` without a debouncer (3× event amplification measured), and a hand-rolled debouncer (the
rename-chain and overwrite-after-rename cases in debouncer-full's own test suite are the hard part).

---

## 5. Glob and ignore matching: `globset` for globs, `ignore` for ignore rules

### 5.1 Decision

- **Ignore rules:** only `ignore` (`WalkBuilder` filters, `Gitignore`/`IncrementalIgnore`). No second
  implementation, ever — the parent-directory rule alone rules out `globset` as a substitute.
- **User globs** (search include/exclude, task file patterns, file-type filters in later steps):
  `globset = "=0.4.22"` via the `ignore` dependency (add it directly when a route needs it; it is
  the same compiled set type `ignore` uses internally, so no duplicate matching engine).
- Glob construction policy:

```rust
GlobBuilder::new(pattern)
    .literal_separator(true)              // measured: default false lets `*.rs` match `src/main.rs`
    .case_insensitive(volume.case_insensitive || git_core_ignorecase)
    .backslash_escape(true)               // gitignore/git behaviour; UI normalises `\` → `/` first
    .build()
```

### 5.2 Case sensitivity — follow git and the volume, not the platform name

Two independent facts were measured:

1. `globset`'s **default is case-sensitive on Windows** (`SRC/MAIN.RS` does not match `**/*.rs`);
   case-insensitivity is explicit opt-in [MEASURED].
2. `git check-ignore` in a repository whose config has no `core.ignorecase` is **case-sensitive even
   on Windows** (`TRACE.LOG` does *not* match `*.log`); with `-c core.ignorecase=true` it does
   [MEASURED, git 2.54.0]. `git init` on this host did not set the flag.

Therefore the rule is: **read `core.ignorecase` from the repository config for git-backed
workspaces; otherwise use the probed volume trait** (§10.4, measured `case_insensitive=true` on this
NTFS volume). This is passed to `WalkBuilder::ignore_case_insensitive` and to `GlobBuilder`. A
non-git workspace on a case-insensitive volume gets case-insensitive ignore matching; a case-sensitive
volume gets git's default. One test per branch.

### 5.3 Measured matching [MEASURED 2026-12-02]

| check | result |
| --- | --- |
| `globset` `**/*.rs`: `src/main.rs` | match (case-sensitive build) |
| `globset` `**/*.rs`: `SRC/MAIN.RS` | **no match** default; match with `case_insensitive(true)` |
| `globset` `*.rs` (`literal_separator=false`, default): `src/main.rs` | **match** — the trap |
| `globset` `*.rs` (`literal_separator=true`): `src/main.rs` | no match (correct) |
| `globset` 10 patterns × 2,000 paths × 5 passes | **0.53 ms** total |
| `Gitignore::matched("target/x.o")` with `.gitignore` `target/` | **false** (wrong) |
| `matched_path_or_any_parents("target/x.o")` | **true** (correct) |
| `IncrementalIgnore`: `build/` dir, `build/o0001.o`, `keep.log` whitelist | ignored / ignored / whitelisted |

### 5.4 Rejected

`wax` (different dialect, placeholder dep, §2.2), `glob` (no ignore semantics), `globwalk` (stale),
`regex` as a glob engine (different dialect, catastrophic-backtracking surface), the `ignore` crate's
`overrides` for **ignore** rules (overrides are a different precedence; user include/exclude for
search belongs there, but the workspace's `.gitignore` semantics must stay with the gitignore
matcher).

---

## 6. File identity and hashing: SHA-256 (`sha2` 0.11.3)

### 6.1 Decision

`codedon-core` computes `FileDigest` with **SHA-256**, streaming in 128 KiB chunks, and depends on
`sha2 = "=0.11.3"` (already in the step-4 closure). The digest is `hex`-lowercase 64 characters,
exactly the model's type [PAIR `crates/model/src/file.rs`]:

- `stat`/`list`: no digest (hashing every listed file is IO a listing must not block on);
- `read`: digest of the **returned full content**; when the read is truncated, `meta.digest = None`
  (a prefix digest is not a file identity and would let a client overwrite with a stale base);
- `write`: digest computed over the exact bytes written (content ≤ 1 MiB, so one pass before the
  atomic write), returned in the response and carried on `file.changed`;
- `rename`: no digest computation; the entry is stat'ed after the rename (digest optional);
- save conflict: `base_digest` is compared with the digest of the file **read under the workspace
  write lock**, immediately before the atomic replace — closing the read-then-write TOCTOU at the
  engine's own writer, not at the client.

### 6.2 Measured [MEASURED 2026-12-02; 256 MiB file, single thread; 128 KiB chunks]

| algorithm | median | throughput | note |
| --- | --- | --- | --- |
| **sha2-256** | 163.19 ms | **1,569 MiB/s** | the chosen wire digest |
| blake3 | 98.83 ms | 2,590 MiB/s | 1.65× faster; rejected (§2.2) |
| xxhash-rust xxh3 (streaming) | 57.74 ms | 4,434 MiB/s | non-cryptographic |
| xxh3 crate (one-shot, whole file in memory) | 14.37 ms | 17,815 MiB/s | wrong shape for streaming; non-cryptographic |
| crc32fast | 49.33 ms | 5,189 MiB/s | for the draft journal, not identity |

| small-file / save-path measurement | result |
| --- | --- |
| 2,000 files × 7 bytes, sha2 vs blake3 (warm) | **0.077 ms vs 0.074 ms per file** — the cost is `open`+`read`, not the hash |
| 1 MiB in-memory digest | sha2 **p50 0.441 ms / p95 0.499 ms**; blake3 p50 0.224 ms |
| digest of empty file (SHA-256) | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |

The 1 MiB write cap means the digest adds **~0.45 ms** to a save; the 1,569 MiB/s streaming rate
means the step-7 large-file viewer can hash a 1 GiB file in ~0.65 s if it ever needs to, and the
index step should not hash every file unless the setting says so.

### 6.3 Why not blake3 (despite being faster) or xxhash (despite being much faster)

- **The algorithm is part of the contract.** `FileDigest` is documented as SHA-256 (64 lowercase hex)
  and appears in golden fixtures; clients send it back as `base_digest`. Switching algorithms is a
  silent semantic change to a client-visible identity, not an internal optimisation. If a faster hash
  is ever wanted, it is a new field/version, not a swap.
- **blake3 adds build and licence surface**: a `cc` build dependency (assembly), and its licence
  expression includes `Apache-2.0 WITH LLVM-exception` (an SPDX exception id the allow-list does not
  name today). Zero user-visible gain at 1 MiB.
- **xxhash is not collision-resistant.** Save conflict detection and "same content" checks are
  correctness properties; a non-cryptographic hash makes them probabilistic against accidental
  collisions and trivial to defeat maliciously. It stays where it already is: inside `notify`'s
  internal event hashing, invisible to the wire.

### 6.4 Streaming and bounds

- Reads stream in 128 KiB chunks, sink = digest + UTF-8 validation when a text body is requested.
- The hash never allocates the file; the route's text body does (cap below), so the digest of a
  large file is available without a large allocation — useful when step 7 adds a checksum-on-save
  for the large-file viewer.
- `FileDigest::parse` rejects anything but 64 hex characters, so a client cannot smuggle a different
  algorithm in a `base_digest`.

---

## 7. Secret detection: a small, explicit classifier with a written policy

### 7.1 Decision

`codedon-core` ships a hand-rolled `SecretClassifier` (~200 lines + rules table + tests), **not** a
secret-scanner crate (§7.6). It returns:

```text
SecretClass::None
SecretClass::Filename(Class)     // .env, private key file, cloud credential file, ...
SecretClass::Content(RuleId)     // provider prefix, private-key header, high-entropy assignment
```

The classifier is **pure** (`&str` path + `&[u8]` content → class) so it is unit-testable and
fuzzable, and every rule has a stable id (`aws_access_key_id`, `github_pat`, `pem_private_key`,
`env_file`, `ssh_private_key`, `high_entropy_assignment`, …) that appears in the error details and in
`audit_log`. The policy (what each class *does*) is §7.4, not the classifier.

### 7.2 Filename classes (directory-aware where git has a convention)

| class | matches (case-folded on case-insensitive volumes) | examples |
| --- | --- | --- |
| `env_file` | `.env`, `.env.*` | `.env`, `.env.local`, `.env.production` |
| `private_key` | `id_rsa`, `id_ed25519`, `id_ecdsa`, `*.pem`, `*.key`, `*.p12`, `*.pfx`, `*.jks`, `*.keystore`, `*.asc`, `*.gpg` | `id_ed25519`, `server.pem` |
| `ssh` | anything under `~/.ssh` **as a workspace path** only if the workspace root is there — normally the fs boundary's forbidden-root rule already refuses the home directory (§10.5) | `.ssh/config` |
| `cloud_credential` | `.aws/credentials`, `.config/gcloud/application_default_credentials.json`, `service-account*.json`, `.azure/*.json`, `.kube/config`, `.docker/config.json`, `.dockercfg` | `~/.aws/credentials` |
| `package_registry` | `.npmrc`, `.pypirc`, `.netrc`, `.gem/credentials`, `.cargo/credentials`, `.cargo/credentials.toml` | `.npmrc` with `//registry/:_authToken=` |
| `vcs_credential` | `.git-credentials`, `.git/config` (remote URLs may embed credentials), `.hg/hgrc` | `.git/config` |
| `password_store` | `*.kdbx`, `*.kdb`, `*.keychain`, `.htpasswd`, `shadow`, `passwd` only under forbidden roots | `vault.kdbx` |

Note what is **not** in the list: `.gitignore`, `Cargo.toml`, `*.lock`, `credentials.rs` (a source
file), `test_*key*` fixtures by name alone. Filename classes are cheap and high-precision; content
rules carry the rest.

### 7.3 Content rules (ordered; first match wins; each has a stable id)

| id | rule | false-positive guard |
| --- | --- | --- |
| `pem_private_key` | contains `-----BEGIN (RSA \| EC \| OPENSSH \| DSA \| PGP \| ENCRYPTED) PRIVATE KEY-----` | none needed; this is authoritative |
| `aws_access_key_id` | `AKIA[0-9A-Z]{16}` or `ASIA[0-9A-Z]{16}` as a whole token | requires a word boundary both sides |
| `github_token` | `gh[pousr]_[A-Za-z0-9]{36,}` / `github_pat_[A-Za-z0-9_]{40,}` | token boundary |
| `gitlab_token` | `glpat-[A-Za-z0-9_-]{20,}` | |
| `slack_token` | `xox[baprs]-[A-Za-z0-9-]{10,}` | |
| `stripe_key` | `sk_live_[0-9A-Za-z]{20,}`, `rk_live_…` | `sk_test_` only flagged as entropy, not as a live key |
| `anthropic_key` | `sk-ant-[A-Za-z0-9_-]{20,}` | |
| `openai_key` | `sk-[A-Za-z0-9]{20,}` only when it is a standalone token **and** the file is not a lockfile/fixture path | the weakest rule; see policy |
| `google_api_key` | `AIza[0-9A-Za-z_-]{35}` | |
| `google_oauth` | `ya29\.[0-9A-Za-z_-]{20,}` | |
| `npm_token` | `npm_[A-Za-z0-9]{36}` | |
| `jwt` | three base64url segments with a `{"alg":` header after decode | **classify as content, do not refuse** by default (JWTs are common in test fixtures) |
| `high_entropy_assignment` | assignment/mapping to a quoted value of length ≥ 24 whose Shannon entropy ≥ 4.0 bits/char over the value **and** the key/name matches `(secret\|token\|key\|password\|passwd\|api[_-]?key\|credential)` | only on lines whose key matches; a hex colour, a commit sha (40 hex), a UUID, a base64 image or a minified line is excluded by shape checks (`^[0-9a-f]{32,64}$` → hash, not secret; `image`/`data:`/`base64,` prefixes → skip) |

The entropy gate is deliberately **not** the primary signal (scanners that rely on entropy alone are
unusable on real code); it is a supplement for provider-less secrets with a suggestive key.

### 7.4 The policy matrix (the part that prevents both leaks and false-positive pain)

| surface | filename class | content hit |
| --- | --- | --- |
| **UI read** (`GET /v1/files/read`) | allowed; response marks the entry `sensitive` (§11.6) so the UI can warn | allowed; content is never logged |
| **UI write** (`PUT /v1/files/write`) | allowed (editing `.env` is a legitimate IDE action) | **allowed** — a user saving their own file is never blocked by a heuristic |
| **Agent fs gate** (step 10, `codedon-agents`) | **refused** (`file_secret_refused`) unless the session's policy explicitly allows that class | **refused** by default (`file_secret_refused`) with the rule id in `details`; the permission prompt can allow it |
| listing | listed (visible, flagged) | n/a |
| index/search (step 8) | excluded from the index; never returned | excluded; a search hit is redacted at minimum |
| logs / tracing | path allowed, never content | never content; rule id only |
| receipts | a path may appear as a material; content is never in a receipt | never |
| `audit_log` | `secret_refused{rule,path,policy}` | `secret_refused{rule,path,policy}` |

Rules of the policy:

1. **Never block a user's own save on content heuristics.** The false-positive rate on real code
   (test fixtures, sample configs, docs) is not worth a lost save; the danger is agents reading
   secrets out of the workspace, and agents go through a different gate.
2. **Refusals are typed and explanatory**: `file_secret_refused` (403) with `details {rule,
   class, policy}`; the agent/user can then ask, and the audit log records the attempt without the
   value.
3. **A refusal is never silent truncation or redaction of a write.** The write either happens
   verbatim or is refused; a redacted write would corrupt the user's file.
4. **Allowlists are explicit**: `.codedon/config.json` can list rule ids or paths to allow for
   agent writes (e.g. a repo that keeps a deliberately fake key fixture); the allow is recorded in
   `audit_log` on use.
5. **Tests own the false positives**: a fixture corpus of legitimate files (this repository's own
   sources, a Cargo.lock, a minified JS bundle, a test fixture with `AKIAIOSFODNN7EXAMPLE`, a JWT,
   a base64 PNG, a hex colour list) must produce **zero** content-class hits except the explicitly
   listed examples, with a per-rule budget in the test.

### 7.5 Why not a crate

The survey (crates.io, 2026-12-02) found active Rust scanners — `secretshape` 0.1.0 (MIT/Apache,
2 deps, provider-prefix + structural checks), `secrets_scanner` 0.2.3 (MIT, 23 deps, Aho-Corasick +
regex + entropy), `secretscan` 0.2.5 (MIT, 14 deps), `ripsecrets` 0.1.11 (MIT, 12 deps, last release
2025-05), `rustleaks-core` 0.3.0 (MIT/BSD/Apache, 10 deps), `secrets-le` 2.6.1, `leakhound` 0.3.0 —
but none is the right shape:

- they are **scanners** (walk a repo, print findings, often a CLI/redaction product), not a
  per-path/per-content classifier inside an existing error-code boundary;
- the ones closest to the right shape are **0.1.x with small adoption** (`secretshape`: ~559 recent
  downloads), which is the wrong foundation for a permission decision;
- the policy (what a hit *does* on each surface, §7.4) is ours either way, and rule/precision drift
  in a dependency would silently change what agents may read;
- the mature options bring 10–23 crates for rules we can name explicitly in ~200 lines, and a
  gitleaks-compatible ruleset would flag this repository's own fixtures.

`secretshape` and `secrets_scanner` stay on the watch list; the falsifier is "our rules table needs
more than ~30 provider rules or drifts from upstream gitleaks in a way users notice" — then adopt a
crate's ruleset as data (not as the policy).

### 7.6 Windows/macOS filename differences

- Windows is case-insensitive: compare with the volume trait (§10.4), not `to_ascii_lowercase`
  blindly (a case-sensitive volume exists in the wild).
- Windows reserved names/trailing dots are already unrepresentable in the model; a path that tries
  them never reaches the classifier.
- macOS NFD: classify after NFC normalisation (a `.env` typed with a combining sequence is still
  `.env`); use the same normalisation as the registry key (§10.4).
- Alternate data streams (`file.txt:secret`) are unrepresentable (colon invalid in the model), so a
  secret cannot hide in an ADS behind an innocent name through this API.

---

## 8. Atomic write and rename: `atomic-write-file` 0.3.1

### 8.1 Decision

Keep the step-4 choice. Every engine-originated file write and `workspace.json` write uses:

```rust
let mut file = atomic_write_file::AtomicWriteFile::open(&target)?; // temp in target's directory
file.write_all(bytes)?;
file.commit()?;                                                    // sync_all + rename
```

and `POST /v1/files/rename` uses `std::fs::rename` directly (no temp file; rename is the operation).
`tempfile` stays dev-only (fixtures), because `atomic-write-file` is the same mechanism with the
crash-handling and (Unix) permission-preservation already implemented and tested.

### 8.2 Same-volume by construction

The temporary file is created **in the destination directory**, so the temp→rename step can never
cross a volume (`EXDEV` impossible by construction, not by check). This is the property to preserve:
never refactor to a process-wide temp directory. On a workspace whose root spans volumes through a
mount point/junction, each individual write still lands on the volume of its own directory, so the
guarantee holds per file.

### 8.3 Per-OS mechanics and the limitations we must state

| aspect | Windows | macOS |
| --- | --- | --- |
| temp file | `create_new` in the destination directory | same |
| durability step | `sync_all` = `FlushFileBuffers` | `sync_all` = `fsync` (not `F_FULLFSYNC`) |
| replace | `fs::rename` (`MoveFileEx` with `MOVEFILE_REPLACE_EXISTING`), atomic in the namespace | `renameat`, atomic in the namespace |
| directory durability | no std equivalent of a directory fsync | `fsync` on the parent directory |
| metadata | **no ACL/attribute/timestamp preservation**; the new file takes the directory's inherited ACL | Unix mode preserved by default (`try_preserve_permissions`); **ACLs, xattrs (Finder tags/quarantine), SELinux contexts are not preserved** |

Consequences, stated as product limits:

- **Process kill is safe; power loss may lose the very last write** (a rename may not be durable
  before the directory fsync on macOS, and there is no directory fsync on Windows). The step-4 draft
  journal already has this exact wording; file saves inherit it. The file on disk is never a
  half-written mixture, which is the property that matters.
- **Do not use `ReplaceFileW`.** It preserves the target's ACLs/attributes and creates a backup, but
  Rust std has no binding, it needs `unsafe` or a new crate, and its failure modes
  (`ERROR_UNABLE_TO_MOVE_REPLACEMENT`) are more complex. `rename`-replace is atomic in the namespace
  and `atomic-write-file` makes the temp same-directory. Revisit only for a real ACL-preservation
  report; the platform crate (step 12) is where such a call would live.
- **macOS xattr loss is a recorded risk** (R5-8): saving a quarantined/downloaded file or a file with
  Finder tags loses them. Mitigation candidates: an `xattr` copy in the write path (safe API, MIT/
  Apache) if a real report appears; or a documented limitation. Not step-5 code.
- **Read-only file/dir** is a typed failure (`workspace_path_forbidden`/`file_not_found` depending on
  where the failure is detected), never a partial write.
- **Concurrent writers** are serialised per workspace by a `tokio::sync::Mutex` in the fs boundary;
  the engine is the only writer by design (§2.6 single-writer lease), and external writers are
  detected through `base_digest`, not prevented.

### 8.4 Measured [MEASURED 2026-12-02, NTFS, target existing]

| operation | result |
| --- | --- |
| `atomic-write-file` 64 KiB replace, n=200 | **p50 2.176 ms, p95 3.200 ms** |
| `atomic-write-file` 1 MiB replace, n=50 | **p50 2.769 ms, p95 3.872 ms** |
| `tempfile::NamedTempFile` + `sync_all` + `persist` 64 KiB, n=100 | p50 2.377 ms, p95 3.287 ms, 0 failures |
| leftover temp files after 300 commits | **0** |
| `fs::rename` over an existing file | works (content replaced) |

The cost is dominated by `sync_all` + rename metadata (1 MiB is barely slower than 64 KiB), so the
1 MiB write cap is cheap. A user-visible save is ~2–4 ms of engine work; the UI's debounce dominates.

### 8.5 Rejected

- **In-place truncate + write**: a crash leaves a truncated/partial file — the one outcome the
  product must not have.
- **`tempfile` as a product dependency**: same syscalls, but permission preservation and the crash
  tests are ours to get right; it stays dev-only.
- **`O_TMPFILE`/unnamed temp + `linkat`**: not portable to Windows, and `atomic-write-file`'s
  `unnamed-tmpfile` feature is Unix-only (not needed; the random-named sibling is acceptable and is
  cleaned by the recovery scan).
- **mmap-based writes**: rejected in step 4 (needs `unsafe`; no benefit).

---

## 9. SSE and the event bus: a ring of frames, an `EventId` cursor

### 9.1 Decision

`codedon-core` owns the bus; the engine owns only the HTTP stream into it.

```text
publishers (watcher pump, registry, routes, later jobs/agents)
    │  publish(Frame)
    ▼
EventBus {
    ring:  Mutex<VecDeque<Arc<RingEntry>>>,   // RingEntry { id, seq, bytes, frame }
    bytes: AtomicUsize,                       // current retained payload bytes
    next_seq: AtomicU64,                      // per engine run
    tx: broadcast::Sender<Arc<RingEntry>>,    // live fan-out, capacity 4096
}
```

- **One ring for all topics** (topic = filter, not ring), exactly as §2.3 decided: at most **4,096
  entries and 32 MiB of payload**, evicting the oldest on either bound. Measured: at 64 KiB payloads
  the byte bound binds first (512 entries retained, 32 MiB) and replaying the whole retained window
  costs 14.1 µs [MEASURED]; typical file events (~350–400 B) fill the count bound first (~3 MiB).
- **The ring stores frames, not just events**: an entry is either an `Event` (the `EventEnvelope` that
  goes in `data:`) or a `Gap` (see §9.6). This is what makes a watcher overflow replayable: a client
  that reconnects after a gap sees the gap in the replay and knows to resync.
- **SSE `id:` is the `EventId`** (`evt_<uuidv7>`) from the envelope, per the committed contract;
  `seq` stays inside the JSON `data:` for ordering, log dedupe and gap arithmetic. The step-3
  research text that says "id is a monotonic u64" is superseded (§17).
- **Gap frames are SSE frames with `event: gap`** and a JSON body:
  `{"reason": "<reason>", "oldest_id"?: evt, "newest_id"?: evt, "dropped"?: n, "detail"?: "..."}`.
  Because the ring holds frames, a gap frame **does** carry an `id:` (a minted EventId); it replays
  like any other entry. The reason vocabulary is closed: `replay_window_exceeded`, `engine_restarted`,
  `dropped`, `watcher_rescan`, `watcher_overflow`, `rescan_required`.
- **Payload bound at publish**: 64 KiB per entry (the envelope JSON, not the frame). A producer whose
  event exceeds it gets a typed `event_too_large` error and the event is not published — never
  truncated. Measured SSE frame render for a 370-byte frame: 0.10 µs, so the bound is not a
  performance concern, it is a memory bound.

### 9.2 Contract reconciliation (step-3 text vs step-2 code)

| source | says |
| --- | --- |
| step-3 research §5.2 | `id` = monotonic `u64` per engine run, exposed as `Last-Event-ID` |
| step-2 contract (`SseEvent`, `EventsReplayQuery.after`) | `id` = the envelope's `evt_<uuidv7>`; `after` is an `EventId`; `EventEnvelope.seq` is the per-run sequence |
| model `event.rs` doc | "replay resumes by sequence, logs deduplicate by id" |

The contract is the source of truth for the wire. Step 5 implements the **id cursor** and keeps
`seq` as the in-payload sequence. This is not just compliance; it is better:

- an `EventId` is unique across engine runs, so a stale `Last-Event-ID` from a previous run can never
  be mistaken for a sequence number that now means something else;
- UUIDv7 is time-ordered, so classification of a cursor not present in the ring is a timestamp
  comparison (§9.3) rather than a heuristic;
- `seq` remains the cheap ordering key for the ring and for `dropped = newest_seq - cursor_seq - n`.

### 9.3 Replay algorithm (on `GET /v1/events`)

```text
1. subscribe to the broadcast FIRST            (so no event can slip between snapshot and live)
2. parse Last-Event-ID header (or ?after=) into an EventId (malformed → event_cursor_invalid 400)
3. lock the ring; snapshot (a) the ordered entries after the cursor, or the gap classification,
   and (b) the newest seq at snapshot time; release
4. stream = replay entries (filtered by ?workspace/&types) → live broadcast entries with
   seq > snapshot_newest_seq (dedupe), filtering the same way
5. on broadcast Lagged(n) → emit a live gap frame {reason:"dropped", dropped:n} and continue
6. on root CancellationToken cancellation → emit one final event/gap and end the stream
```

Cursor classification when the id is **not** in the ring:

- id timestamp **older than the engine's `started_at`** → `gap{reason:"engine_restarted"}` (the ring
  is memory-only; replays cannot cross restarts by design, and the UI resyncs);
- id timestamp newer than the newest retained entry → `gap{reason:"event_cursor_invalid"}` 400 (a
  cursor that was never issued is a client bug);
- otherwise (id was issued this run but evicted) → `gap{reason:"replay_window_exceeded",
  oldest_id, newest_id}`.

`GET /v1/events/replay` (the JSON form) uses the same logic and additionally reports
`dropped: newest_seq - cursor_seq - events_returned` when the cursor was found, and `has_more`/`next`
paging with a server limit (default 500, max 4,096). It is the recovery path for a client that cannot
stream (and the contract test harness's way to assert replay without a live stream).

### 9.4 Live fan-out and the double-buffer race

- `broadcast::Sender<Arc<RingEntry>>` capacity **4,096**, one receiver per SSE connection.
- Subscribe **before** snapshotting the ring (step 1 above), then filter live entries by
  `seq > snapshot_newest_seq` — otherwise an event published between "snapshot" and "subscribe"
  would be lost, and one published between "subscribe" and "snapshot" would be duplicated. The seq
  filter makes both cases correct with no locking of the live path.
- The ring lock is held only for the snapshot copy (Arc clones) and for publish (push + evict);
  measured push at 64 KiB: 0.1 µs p95 [MEASURED].
- A `Lagged` receiver reports the exact number of missed broadcasts; that count is the `dropped`
  field of a live gap. It is not the same as ring eviction `dropped`, and the reason string
  distinguishes them.

### 9.5 Subscriber cap and shutdown

- **8 concurrent SSE subscribers** (§2.3/step-3 §7 decision). The 9th gets `503 unavailable` with a
  message naming the cap; `retryable: true`. A fork-bomb of subscribers cannot hold broadcast
  receivers forever.
- `GET /v1/events` must be **outside** the engine's `TimeoutLayer` (the current router applies a
  request deadline to every protected route; an SSE stream would be killed at the deadline). This is
  a concrete router change in step 5: split the protected router into `protected` and
  `protected_streaming` (events only, still behind host/token/contract/CSRF, no request timeout).
- On `POST /v1/shutdown` (or Ctrl-C): publish one final event-ish frame for the cause
  (`shutdown` gap/`server_shutdown`), then cancel the root token so every SSE stream ends; the
  graceful-shutdown deadline from step 3 then drains. The step-3 gate that proves an open SSE
  connection does not block shutdown extends to this change.
- Heartbeat: `KeepAlive::new().interval(15 s).text("ka")`; the first frame carries `retry: 3000`
  (step-3 contract). No compression was ever going to apply (the engine enables none).

### 9.6 Watcher gaps are replayable (the reason the ring holds frames)

If a watcher overflow or rescan produced no events for a range of changes, a client that reconnects
later would otherwise never learn. The busy knows two inputs: normal publishes, and gap injections
from the watcher supervisor. A gap injection:

1. mints an EventId (UUIDv7) and a seq, builds a `Gap` frame with the reason and detail;
2. stores it in the ring (subject to the same bounds; a gap is tiny) and broadcasts it;
3. the SSE renderer emits `id: <evt_…>\nevent: gap\ndata: {json}\n\n`.

Consequences: `Last-Event-ID` replay is uniform; the UI's resync rule is "on `gap`, resync the
affected workspace (or everything if the reason has no scope)"; gap frames are never allowed at more
than 1 per second per workspace (coalesced) so a pathological watcher cannot fill the ring with
gaps.

### 9.7 Measured [MEASURED 2026-12-02]

| measurement | result |
| --- | --- |
| ring push, 100,000 × 64 KiB payloads, count+byte eviction | p50 0.0 µs, p95 0.1 µs; retained 512 entries / 32 MiB |
| replay of the full retained window (512 entries) | 14.1 µs |
| SSE frame render (370-byte frame) | p50 0.10 µs |
| `tokio::sync::broadcast` capacity 4096, subscriber not read, 10,000 sends | exactly one `Lagged(5904)` reported, then delivery continues |
| bounded ring binding at 64 KiB payloads | bytes (512 < 4096) |

### 9.8 Tests (step-5 gate, §11.7 expands)

- subscribe → receive events 1..N with ids → drop → reconnect with `Last-Event-ID` of event N →
  assert replay continues at N+1 and no duplicates/gaps;
- publish more than the ring holds → reconnect with the oldest id → `gap{replay_window_exceeded}`
  with the correct `oldest_id`;
- restart simulation: a cursor from a previous run (`started_at` older) → `gap{engine_restarted}`;
- slow subscriber: stop reading its socket / receiver, publish 10,000 events → a `gap{dropped}`
  arrives, the publisher never blocks (publish p99 measured under that load);
- ring memory: publish 4,096 × 64 KiB → retained bytes ≤ 32 MiB (a heap/RSS assertion, and the
  `doctor` ring counters agree);
- gap injection ordering: watcher gap, event, gap → replay preserves order and the UI-visible frames
  are identical live and replayed;
- shutdown: open SSE, `POST /v1/shutdown`, assert the stream ends within 3 s and the process exits 0
  (extends the step-3 test);
- 9th subscriber → 503; malformed `Last-Event-ID` → 400 `event_cursor_invalid`; unknown `types`
  filter value → 400 `event_type_unknown`; `workspace` filter excludes other workspaces.

---

## 10. Workspace registry

### 10.1 Decision

`codedon-core` owns a **registry** keyed by `ws-<uuidv7>` (model `WorkspaceId`), persisted through
`codedon-storage` rows, and resolves every route's `(workspace, path)` from it. It also owns the
per-workspace open state and the watcher registration. Storage owns SQL; core owns semantics.

### 10.2 Identity: the id and the marker file

- **`WorkspaceId` = `ws-` + UUIDv7** [PAIR `crates/model/src/id.rs`]. Minted once at registration.
- **`<workspace>/.codedon/workspace.json`** (architecture §8.1) is the folder's own marker:

```json
{ "schema": 1, "id": "ws-…", "name": "project", "created_at": "…", "trusted_at": "…" }
```

  It exists so a folder keeps its identity if the data directory is lost, and so a second data-dir /
  reinstall adopts the same workspace id instead of creating a duplicate. Written atomically
  (`atomic-write-file`), best-effort: a read-only workspace can still be registered (the marker write
  fails with a warning and is retried on the next successful write).
- Adoption rule: if the marker names an id that the registry already maps to a **different root**,
  refuse `workspace_exists` with details naming both paths (never silently re-point an id). If the
  marker names an unknown id (fresh data dir), adopt it. If the marker is absent, mint a new id and
  write it.
- The `.codedon/` directory itself is ours (index, agent sessions, review) and is excluded from the
  tree by the VCS filter (it starts with a dot and is hidden; the tree profile shows hidden files, so
  add `.codedon` to the filter list alongside VCS internals — otherwise the index DB shows up in the
  file tree).

### 10.3 Persistence: core owns the state machine, the engine persists

`codedon-core` may depend on **`codedon-model` only** — that is the architecture's rule (§3.2 rule 2:
"only `src-tauri` and `engine` may depend on feature crates") and it is encoded today in
`tools/check_dag.py` (`ALLOWED_WORKSPACE_DEPS["codedon-core"] == {"codedon-model"}`;
`codedon-storage` is allowed only for `codedond`). The registry therefore splits:

- **`codedon-core`** owns the in-memory registry, the rules (keys, duplicates, trust semantics,
  limits, open state) and emits a small command list per mutation:

  ```text
  RegistryCommand::Upsert(WorkspaceRecord)      // id, name, canonical root, created_at
  RegistryCommand::SetTrust(WorkspaceTrustRecord)
  RegistryCommand::SetLastOpened(WorkspaceId, Timestamp)
  RegistryCommand::Remove(WorkspaceId)          // once the contract has a delete route
  ```

  The command payloads are **core-defined mirror structs** (same fields) because core cannot name
  storage's types; the engine converts them 1:1 to storage's `Write::UpsertWorkspace`,
  `Write::SetWorkspaceTrust`, … (`crates/storage/src/write.rs`). No trait object, no async trait, no
  storage type in core's public API.
- **`codedond` (the composition root)** loads `WorkspaceRecord`/`WorkspaceTrustRecord` rows at
  startup, feeds them to `Registry::load`, and queues every emitted command through
  `storage.writer().queue(...)`. Registry writes are `CoalesceClass::State` (250 ms window), except a
  trust grant, which is audit-worthy and queued as Tier-0 (step-4 §6).
- **Failure semantics follow step-4 §6**: a writer error flips the engine to `storage_degraded`
  (surfaced in `/v1/health`) and fails the pending acks — it does **not** roll back the in-memory
  registry, because the process is not a transactional participant twice over. On restart the DB is
  truth; a mutation whose ack failed is simply absent (and the audit log says why). A test asserts
  the reconcile-on-restart behaviour.
- **Duplicate detection on load**: all registrations are loaded at startup, so core can compare
  canonical roots and `(volume, file_index)` pairs across them before accepting a new one; a
  duplicate already in the DB (from an older build or a hand-edited DB) is reported by `doctor` as
  `registry_duplicate_root` and the newer row is refused, never silently merged.

Rejected alternative: **`codedon-core → codedon-storage`**. It would need a change to both §3.2 rule
2 and the DAG gate, it reverses the data-layer direction the step-4 record established, and it puts
SQL-owning types in core's public API. The command seam is ~40 lines on each side and keeps the
gate's guarantee intact. (If step 6's composition-root wiring proves the command seam awkward, the
fallback is a `RegistryStore` trait in core implemented by the engine — still no core→storage edge.)

### 10.4 Root keys: volume traits, case and Unicode

The registry must refuse the same folder twice and must answer "is this path this workspace?" without
platform-name assumptions. Measured facts:

- this NTFS volume is **case-insensitive** (`CaseProbe/mixed.txt` opens as `Mixed.TXT`) and
  **normalization-sensitive** (NFC `café` and NFD `cafe<U+0301>` are two distinct files) [MEASURED];
- APFS/HFS+ are normalization-insensitive, and default APFS is case-insensitive but a case-sensitive
  format exists [PAIR Apple filesystem docs + `platforms.md`; **UNVERIFIED on hardware** here].

So the key is computed per root from **probed volume traits**, cached per volume:

```text
VolumeTraits { case_insensitive: bool, normalization_insensitive: bool }

root_key(absolute_path, traits) =
    normalize_unicode(absolute_path, if traits.normalization_insensitive { NFC } else { Identity })
    .fold_case_if(traits.case_insensitive or git core.ignorecase)
```

- The probe is non-destructive: create a temp file with a mixed-case name in the root's volume, stat
  the flipped-case name (same file id → case-insensitive), and stat an NFC/NFD pair (same file id →
  normalization-insensitive); delete the temps. Cached **in memory per volume serial** (not in the
  DB — it is a host property, not a workspace property). `[PLANNED]`
- Duplicate detection has two layers. **Durable:** `workspaces.root_path TEXT NOT NULL UNIQUE` (the
  step-4 schema), fed the **canonical on-disk path** from `std::fs::canonicalize` — Windows returns
  the on-disk case, macOS the stored spelling, so two user spellings of the same folder collapse to
  one row. **In-memory exactness:** on every register/load, core also compares
  `(volume_serial, file_index)` from `file-id` across the known roots, which catches junctions/aliases
  to the same directory and any spelling the canonical text did not collapse (e.g. an NFD source name
  on an APFS volume). A duplicate found on load is `doctor`'s `registry_duplicate_root`; a duplicate
  registration is `workspace_exists` (409). **No migration is needed for step 5**; if a real alias
  escapes both layers, that is the falsifier for adding a `root_key` column in a later migration
  (the risk is R5-6, not a step-5 schema change).
- macOS: the comparison key NFC-normalises, so a finder-copied NFD folder and its NFC spelling are one
  workspace. Windows: **no** Unicode normalisation (it would alias two distinct files). The wire
  model's `AbsolutePath::comparison_key()` (ASCII-lowercase on Windows, exact on POSIX) is *wire*
  comparison and is deliberately **not** used for registry identity on macOS.
- Display: the **canonical on-disk path** (the case the filesystem reports via canonicalisation) is
  stored and displayed; the client-supplied string is used for logging only, never echoed as the
  workspace's path.

### 10.5 Forbidden roots, limits, nested workspaces

- **Forbidden roots** (`workspace_path_forbidden`, 403) — refuse to register:
  - a non-directory or a missing path (`workspace_path_missing` / `workspace_path_not_directory`);
  - a drive/filesystem root (`C:\`, `/`), and the platform's system trees on macOS
    (`/System`, `/Library`, `/Applications`, `/usr`, `/etc`, `/private`, `/var`, `/Volumes` root) and
    Windows (`%SystemRoot%`, `%ProgramFiles%`, `%ProgramData%`, `%SystemDrive%\Users` itself);
  - the user's home directory itself (a workspace must be a folder *inside* home or elsewhere;
    registering `C:\Users\me` would put `~/.ssh`, `.aws`, `.gitconfig` in scope);
  - the data directory or any ancestor of it (the engine's own state is not a workspace);
  - a path that is a symlink/junction at the root (the canonical target is what would be registered;
    if the canonical target is forbidden, refuse; otherwise store the canonical path).
- **Limits**: at most **64 registered** workspaces (`workspace_limit`, 409) and **8 open**
  concurrently (watchers running; the same error code with a limit field). Numbers are settings with
  defaults, tested.
- **Nested workspaces are allowed** (`/repo` and `/repo/packages/app`). Resolution is always by
  explicit id, so there is no ambiguity in routing; the watcher attributes an event to the
  **deepest** matching root (§4.6), and a test asserts a file under both roots produces exactly one
  event, attributed to the nested workspace.

### 10.6 Trust

- `trusted` is set at registration (`POST /v1/workspaces {trust: true}`) and persisted as a
  `workspace_trust` row (`trusted_at`, `note` — the step-4 schema deliberately keeps it a separate
  record, not a boolean). Moving a folder changes its canonical root, so trust does not carry over
  and the folder must be trusted again — the honest behaviour.
- Untrusted workspaces: **reads allowed** (the user opened it; the UI can show it), **writes, rename
  and jobs refused** with `workspace_not_trusted` (409 in the contract's status table). This is the
  boundary the agent policy (step 10) builds on.
- The model's `Workspace.trusted` is **derived** from the presence of the trust row, never stored on
  the `workspaces` row.
- The contract has **no route to grant trust after registration** (§11.6): step 5 proposes
  `POST /v1/workspaces/{id}/trust` (schema_revision 3). Until then, the UI's "trust" action is
  create-time only, which is not enough for the "open untrusted, then trust" flow.

### 10.7 Open/close, watcher lifecycle, startup

- `open` registers the root with the watcher supervisor (batch registration on macOS, §4.6), marks
  `last_opened_at`, publishes `workspace.opened`.
- `close` unregisters the watch, stops filtering its events, publishes `workspace.closed`; the
  registration and its data remain. A closed workspace with an active agent session cannot be closed
  (the shell must not offer it; the engine refuses with `workspace_not_open`? — no such code exists;
  use `invalid_request` with details until step 10 adds the constraint properly).
- On engine startup: registered workspaces are **not** auto-opened (the engine must not spend seconds
  walking/watching folders the user did not ask for). The UI re-opens from its own list. `doctor`
  prints registrations and open state.
- Engine restart (§2.4): open state is lost; the UI reconnects and re-opens; watcher gaps during the
  downtime are invisible by construction, and the UI's reconnect rule is "reload the tree after an
  engine restart" (the `engine_restarted` gap covers a stale SSE cursor).

### 10.8 The model/core boundary for paths

- `codedon-model` owns the wire algebra: `AbsolutePath` (canonical forward-slash text, comparison
  keys), `RootRelativePath` (no absolute, no `..`), `FileUri`, `FileEntry`, `FileKind`, `FileMeta`,
  `FileDigest`.
- `codedon-core` owns the **OS boundary**: `FsPath` (native separators, `\\?\` prefixing, UNC),
  volume probes, canonicalisation/containment, open flags, atomic writes. It never re-implements the
  model's normalisation; it converts. This keeps `codedon-model` deterministic across hosts (its
  `PathStyle` is syntax-driven: a `C:/…` string parses identically on macOS) and keeps OS-specific
  behaviour in a crate whose job is OS I/O.
- Case/normalisation comparison for the registry lives in core (it needs the volume probe); the
  model's `comparison_key()` (ASCII-lowercase on Windows, exact on POSIX) is *wire* comparison, not
  volume identity — do not use it for duplicate detection on macOS (§10.4). A test asserts the two
  keys differ where the volume says they should.

### 10.9 Tests (step-5 gate)

register/open/close/list/get; duplicate by case variant (Windows) and NFC/NFD (macOS); duplicate by
junction to the same folder; marker adopt/conflict/absent; `.codedon` not in listings; forbidden roots
(each platform's list, one test each); limits (registered/open); trust: read yes / write no /
after trust write yes / trust not carried on move; nested roots produce one event; canonical display
case; network root → degraded watcher state; restart → registrations persist, open state does not.

---

## 11. Engine wiring: the workspace and file routes

### 11.1 State and crate edges

- `crates/engine/Cargo.toml` adds `codedon-core` (it already depends on `codedon-storage` from
  step 4); `AppState` gains `core: Arc<codedon_core::Core>` (constructed in `serve.rs` after the
  storage writer is up and the registry is loaded, before the router binds).
- `codedon-core` does not depend on `codedon-api`, `codedon-storage` or `codedond` (the DAG gate's
  current rule): it returns model types, emits `RegistryCommand`s for the engine to persist (§10.3),
  and defines `CoreError`; the engine's HTTP layer maps `CoreError → ErrorCode` in one `match`
  (§11.2). This keeps the client crate free of the server (DAG rule 3) and the data layer out of the
  registry's public API.
- Fs handlers run in `tokio::task::spawn_blocking` (stat/read/write are blocking syscalls; the
  runtime must not stall on a slow disk); the step-3 64-request concurrency limit bounds how many
  blocking tasks can pile up. The watcher's event pump is a normal tokio task.

### 11.2 Error mapping (closed, mechanical)

| `CoreError` | `ErrorCode` | HTTP |
| --- | --- | --- |
| `UnknownWorkspace` | `WorkspaceNotFound` | 404 |
| `DuplicateRoot{..}` | `WorkspaceExists` | 409 |
| `RootMissing` / `RootNotDir` | `WorkspacePathMissing` / `WorkspacePathNotDirectory` | 400 |
| `RootForbidden{..}` | `WorkspacePathForbidden` | 403 |
| `WorkspaceNotTrusted` | `WorkspaceNotTrusted` | 409* |
| `Limit{..}` | `WorkspaceLimit` | 409 |
| `PathEscapes` (lexical or canonical) | `PathEscapesRoot` | 400 |
| `LeafIsSymlink` | `SymlinkRefused` | 400 |
| `VcsInternal` | `WorkspacePathForbidden` (details: `vcs_internal`) | 403 |
| `SecretRefused{rule}` | `FileSecretRefused` (details: rule) | 403 |
| `NotFound` | `FileNotFound` | 404 |
| `Exists` | `FileExists` | 409 |
| `IsDirectory` / `NotDirectory` | `FileIsDirectory` / `FileNotDirectory` | 400 |
| `DigestConflict` | `FileConflict` (details: current digest) | 409 |
| `TooLarge` | `FileTooLarge` | 413 |
| `Binary` / `EncodingUnsupported` | `FileBinary` / `FileEncodingUnsupported` | 422 |
| `Io` (anything else) | `Internal` (never with a path-bearing OS message in the body; log it) | 500 |

\* `WorkspaceNotTrusted` projects to 409 in the current vocabulary (a conflict with the resource's
state); the contract owns that mapping and step 5 must not invent a second status.

### 11.3 Route-by-route contract (the 14 routes; the 12 that are step 5's)

| route | handler behaviour |
| --- | --- |
| `GET /v1/workspaces` | registry list (most recently opened first), model `Workspace` summaries; never `null` |
| `POST /v1/workspaces` | validate root (exists/dir/forbidden), canonicalise, key+file-id duplicate check, mint id, write marker, insert row, return 201 `WorkspaceResponse`; `trust` recorded |
| `GET /v1/workspaces/{id}` | single registration or 404 |
| `POST /v1/workspaces/{id}/open` | register watcher(s), set `last_opened_at`, publish `workspace.opened`, return `WorkspaceOpenResponse` |
| `POST /v1/workspaces/{id}/close` | unregister watcher, drop open state, publish `workspace.closed`, return `WorkspaceCloseResponse` |
| `GET /v1/files` | one level: `read_dir`, per-entry classification (`symlink_metadata`, no follow), name-sorted, `ignored` from the incremental matcher, VCS/`.codedon` filtered, `max_entries` clamp (default 1,000, hard 5,000) + `truncated` |
| `GET /v1/files/stat` | `symlink_metadata` under the boundary; digest omitted |
| `GET /v1/files/read` | boundary check (canonical parent, leaf symlink refused), size cap (default 1 MiB, hard 4 MiB), binary sniff (NUL in first 8 KiB → `FileBinary`), UTF-8 validation (`FileEncodingUnsupported` until step 7's encoding detection), digest of the returned full content, `truncated` |
| `PUT /v1/files/write` | trust check; boundary check (parent canonical, leaf symlink refused); content ≤ 1 MiB; `base_digest` conflict check under the workspace write mutex; `create` semantics; no-op when content equals existing (`changed:false`, mtime kept); atomic write; digest; publish `file.created`/`file.changed`; response `FileWriteResponse` |
| `POST /v1/files/rename` | trust check; both endpoints boundary-checked; no empty path; VCS/secret policy; `overwrite=false` + target exists → `FileExists`; `std::fs::rename` (same volume by construction; `EXDEV` → `invalid_request` with `cross_device`); publish `file.renamed` with `old_path`; response |
| `GET /v1/events` | §9 (outside the request timeout; token/contract/CSRF still apply) |
| `GET /v1/events/replay` | §9.3 JSON replay |

Details that are decisions, not taste:

- **`GET /v1/files` lists ignored files** (visible, flagged) and **never lists VCS internals or
  `.codedon`**. The tree is not the index; hiding build artifacts from an IDE explorer is a UI
  choice the UI can make from the flag, whereas hiding them in the engine removes information.
- **`read` is text-only in step 5.** `codedon-document` (step 7) owns encoding detection; step 5
  refuses binary and non-UTF-8 with typed errors rather than half-implementing `encoding_rs`/`chardetng`.
- **`write` computes the digest before writing**; the atomic write makes "digest returned" and "bytes
  on disk" the same content by construction.
- **Rename never moves the workspace root** (empty `from`/`to` are unrepresentable as
  `RootRelativePath::root`? — the root is representable; the handler explicitly refuses it), and a
  directory rename that contains the open workspace's own root cannot happen (the root is never
  inside itself).
- **A directory entry is a valid `FileEntry`** (`kind: directory`), so `file.created`/`file.deleted`/
  `file.renamed` carry directories too; the UI treats them as tree mutations.
- **Watcher-originated and route-originated events are the same shape**, published through the same
  bus; a route that writes a file does not need to suppress the watcher event — the debouncer will
  emit it, and the bus's per-path dedupe (§11.4) collapses the duplicate within one tick.

### 11.4 Event mapping and dedupe

| debounced kind | event | payload |
| --- | --- | --- |
| `Create(File/Folder)` | `file.created` | path, `kind`, digest if cheap (file ≤ 1 MiB and readable) |
| `Modify(Data(_)/Any)` | `file.changed` | path, `kind`, digest if changed by content |
| `Modify(Metadata(_))` | **dropped** unless the content digest changed (chmod/touch noise) | — |
| `Remove(File/Folder)` | `file.deleted` | path, last known kind |
| `Modify(Name(Both))` | `file.renamed` | `old_path` + path, kind |
| `Modify(Name(From))`/`(To)` unpaired after the debounce window | delete+create pair (honest fallback) | — |
| `Flag::Rescan` / need_rescan | gap frame + rescan (§4.4) | — |

Per-path dedupe: the pump keeps a small `HashMap<RootRelativePath, (EventType, Instant)>` and drops a
same-path/same-kind event within 250 ms of the last one **when the digest is unchanged**; the map is
bounded (10k, cleared on rescan). This is what keeps a route write + the watcher echo from publishing
two identical `file.changed` events.

### 11.5 Body and query bounds

- Global request body cap 16 MiB (step 3); the write route adds a route-level
  `DefaultBodyLimit::max(4 MiB)` so a 1 MiB content field plus JSON escaping cannot exceed it, and the
  decoded content is then checked against 1 MiB (`FileTooLarge`). JSON escaping can inflate content
  (control characters up to 6×), which is why the route cap is 4× the content cap.
- Read response cap: default 1 MiB, hard 4 MiB (`max_bytes` clamped); the response body is not
  subject to the request body limit.
- `EventStreamQuery.types` / `EventsReplayQuery.types` are **comma-separated**, not repeated query
  parameters: `serde_urlencoded` (which axum's `Query` uses) cannot build a `Vec` from either a
  single value or repeated keys. The api crate needs a small custom deserializer
  (`types=file.changed,file.renamed`) and a contract test through the real route; this is an
  implementation fix, not a wire change (the golden fixture already shows an array in the JSON body).
- `max_entries` / `max_bytes` / `limit` are clamped server-side (`u32` → `usize` saturating); a
  request asking for absurd values gets the server cap, never an allocation of the requested size.

### 11.6 Contract gaps this step must surface (schema_revision 3)

The route table and types were fixed at step 2, before the event/watcher design had to be concrete.
Three additions are needed for step 5/6 to be typed end-to-end (all additive; the contract's own
policy requires a revision bump and re-bless):

1. **`SseGap` frame + `GapReason` enum** — the live stream and replay can emit `event: gap` frames
   (§9.1); the UI must not hand-parse them (W2: one error/event vocabulary). `GapReason` is a closed
   enum (`replay_window_exceeded`, `engine_restarted`, `dropped`, `watcher_rescan`,
   `watcher_overflow`, `rescan_required`); the frame carries `id`, `reason`, optional `oldest_id`,
   `newest_id`, `dropped`, `detail`.
2. **`POST /v1/workspaces/{id}/trust`** — the trust-grant flow (§10.6) has no route. Response
   `WorkspaceResponse` (the workspace with `trusted: true`); it is a state change and is audited.
3. **Two additive fields, if the UI wants them from step 6 rather than later**: `FileMeta.sensitive`
   (bool, default false — the secret classifier's verdict for the entry) and `FileEntry.ignored`
   (bool, default false — the incremental matcher's verdict for a listing row). Without them the UI
   either duplicates product rules in TS (forbidden by W1 rule 6) or shows secrets/ignored files
   without a warning/dim state. Recommended as part of revision 3.

### 11.7 Tests (the step-5 gate's route half)

- **The security suite is written first** (§14 step 5's own rule), ported from the previous
  repository's parity cases (§11.1 #12): traversal (`../`, absolute, `C:/`, `\\?\`, UNC, `~`, NUL,
  long path, reserved names, trailing dot/space), symlink leaf on write and read, **junction escape**
  (the measured §0 case), VCS internals, credential filenames/content, binary, oversize, read-only
  dir, untrusted workspace, duplicate root/case/normalisation.
- In-process `tower::ServiceExt::oneshot` tests for all 12 routes against a fixture workspace in a
  temp data dir: success shapes match the contract goldens; each refusal returns its documented code
  and status; no side effect happens on any refusal (marker file/mtime assertions).
- Real-binary integration: spawn `codedond`, register/open a fixture workspace, write/read/rename
  over the socket, subscribe to SSE, kill the engine, assert the `engine_restarted` gap on reconnect
  and that a second instance still exits 20 (step-3 invariants hold with the new routes mounted).
- Auth ordering is re-proven for the new routes: foreign `Host`/`Origin`, bad token, wrong contract
  header each refused **before** any registry/fs side effect; the token string appears in no new
  file/log; SSE is refused without a token; the 9th SSE subscriber gets 503.
- The contract goldens are re-blessed and `schema_revision` bumped; the shell (step 6) cannot compile
  its bindings without the new types (that is the drift gate working).

---

## 12. Git integration: argv-only `git`, no library

### 12.1 Decision

`codedon-core` (step 5b, §13) shells out to the user's `git` with **argv only** — never a shell, never
a command string — exactly as the architecture's security-parity rule says (§11.1 #12: "argv-only
git") and as §9.1 allows ("user-visible tools the user already owns (`git`, `cargo`)"). No `git2`,
no `gix`, no bundled git.

### 12.2 Measured [MEASURED 2026-12-02, 6,082-file repository, warm cache, Windows]

| command | total | minus the measured 28.2 ms process-spawn baseline |
| --- | --- | --- |
| `cmd /c exit` (spawn baseline) | 28.24 ms | — |
| `git --version` | 52.37 ms | ~24 ms git startup |
| `git status --porcelain=v2 -z --untracked-files=all` | **70.17 ms** | **~42 ms** |
| `git diff --numstat -z` | 68.27 ms | ~40 ms |
| `git rev-parse HEAD` | 55.96 ms | ~28 ms |
| `git worktree add --detach <dir> HEAD` (one-time) | 3.28 s | repo copy cost, not a polling path |

The cost is real but bounded and on *demand* paths (the SCM panel, a review action), not per
keystroke or per watcher event. Mitigations are part of the design: no `git status` per file event;
coalesce SCM refreshes at 250 ms and cache by `(worktree, HEAD, index mtime, dirty-set digest)`;
`--untracked-files=all` only when the panel asks for untracked files; `-z` output parsed as
NUL-separated bytes (no quoting surprises, no filename encoding loss on Windows).

### 12.3 Exact invocation policy

```text
resolver:  first `git` on PATH (which-like search, no shell); if absent → typed `git_unavailable`
           (the SCM surface is disabled with a banner, never a crash)
env:       GIT_TERMINAL_PROMPT=0, GIT_ASKPASS= (empty), SSH_ASKPASS= (empty),
           GIT_OPTIONAL_LOCKS=0, LC_ALL=C, GIT_CONFIG_NOSYSTEM=0 (respect the user's config),
           no inherited `CODEDON_*` token/secret env, no shell
args:      always argv, e.g. ["-C", <root>, "--no-optional-locks", "status", "--porcelain=v2",
           "-z", "--untracked-files=all"]; commit/checkout/etc. later; never `-c` from user input
cwd:       the workspace root (via -C so the child cannot inherit a different cwd by accident)
limits:    stdout/stderr caps (16 MiB combined, 500 KB kept in the job log), timeout 30 s
           (checkout/clone longer, bounded by the job runner's policy), process tree killed on cancel
parsing:   porcelain v2 is a closed vocabulary; unknown records are ignored, not guessed; paths are
           decoded from NUL-terminated bytes and converted through the model's path parser
worktrees: `git worktree list --porcelain` for the list; a workspace root that is a linked worktree
           is a normal root (its `.git` is a file, not a dir — the marker/filter logic must not
           assume a directory)
```

### 12.4 Why not `gix` or `git2`

- **`git2` is licence-blind at the metadata level.** The crate says `MIT OR Apache-2.0`, but its
  `libgit2-sys` 0.18.8+1.9.7 bundles libgit2 **1.9.7, which is GPL-2.0 with a linking exception**
  [VERIFIED libgit2 `COPYING`]. `cargo deny` cannot see this (it reads crate metadata), so it would
  pass the gate and violate §12.3's policy and the installer licence scan. **Decisive reject.**
- **`gix` is a moving 0.x family.** 0.91.0 (2026-11-22), MSRV 1.95, ~30 `gix-*` crates locked to each
  other, default features that must be dismantled (`max-performance`, `extras`, `basic`, encodings…),
  and still not exact `git status` parity (attributes/filters, submodules, sparse checkout, hooks,
  fsmonitor). Taking it means owning a second git object/pack/index implementation and its upgrade
  churn to get a subset of what the user's own `git` gives us exactly.
- **The user's git is the user's semantics.** Hooks, `core.autocrlf`, `.gitattributes` filters, LFS,
  credential helpers, worktrees and `.gitignore`/`core.ignorecase` behaviour all already behave the
  way the user expects; a library is a second dialect. The cost is one process per operation, measured
  at ~40 ms for a status on 6k files.

### 12.5 Rejected

`git2`/`libgit2` (licence + C dependency + build), `gix` (v1; watch list for a future index or
blame feature where in-process access is worth it), a bundled git binary (a second distribution and
update channel for a tool the user already has), and any `sh -c`/`cmd /c` composition (injection
surface; argv only).

---

## 13. Jobs and tasks: boundary decision and stack (step 5b)

### 13.1 Boundary

The architecture's step 5 text names **workspace registry, fs boundary, watcher, events** and its gate
names the same. It does *not* name the job runner, git or tasks — even though §3.3 gives
`codedon-core` "jobs · git · tasks" as eventual responsibilities and `model/job.rs` mentions
"step 5 / phase B3". Splitting is better: step 5 is already the largest fs-security surface, and the
job runner's design depends on the agent step's cancellation/approval needs. **Proposed: add step 5b
("core git helper + job runner") between step 5 and step 6**, because the shell (step 6) needs the SCM
panel and the update/restart gate needs "is a job running?" (§2.4). This document records the stack
decision now so step 5's watcher/fs code is not shaped around a missing runner.

### 13.2 Stack

| concern | choice | rejected |
| --- | --- | --- |
| spawn | `tokio::process::Command` (argv only), `kill_on_drop(true)`, `stdin` piped/null, `stdout`/`stderr` piped | `duct` (sync, no tree kill), `xshell` (build-script DSL), `std::process` (blocking in async), shell strings |
| Windows tree kill | `codedon-platform` creates a Job Object per job (kill-on-close) — the unsafe/Win32 lives in the platform crate, which already opts out of `unsafe_code = forbid` | `command-group` (stale winapi 0.3), `taskkill /T` (a second external process and a race) |
| Unix tree kill | `std::os::unix::process::CommandExt::process_group(0)` + `libc::kill(-pgid, SIGKILL)` in `codedon-platform` | letting grandchildren escape |
| cancellation | one `CancellationToken` per job; on cancel: close stdin, Job Object terminate (Windows) / process-group SIGTERM then SIGKILL (Unix), bounded wait, then mark `cancelled` | `Child::kill` only (leaves grandchildren) |
| caps | 500 KB stdout+stderr kept (old rule), 200-row job history, 16 MiB hard capture | unbounded logs |
| logging | `logs/jobs/<job-id>.log` (capped), argv **redacted** (never returned raw), env allowlist | logging env/secrets |
| phases | the model's `JobPhase` (`queued/running/succeeded/failed/cancelled`) + `interrupted` on restart (§2.4) | a second state machine |
| tasks | user-defined tasks are argv + cwd + env, stored in the workspace settings; a task is a job with a name/trigger | a shell task DSL (W3: no interpreted runtime) |

The job runner is **not** an HTTP-facing feature by itself in v1: it is core API for the engine's
git/LSP/agent adapters and for `codedon-mcp` later. Routes for jobs are a later contract addition.

---

## 14. Exact manifests

### 14.1 `crates/core` (`codedon-core`), step 5

```toml
[dependencies]
codedon-model = { workspace = true }
# NO codedon-storage / codedon-api / codedond edge: the DAG gate's rule is
# "codedon-core depends on codedon-model only" (§3.2 rule 2, tools/check_dag.py); the engine
# persists the registry through RegistryCommands (§10.3).

ignore = "=0.4.35"                                 # walker + IncrementalIgnore
globset = "=0.4.22"                                # user globs (same set type ignore uses)
notify = { version = "=9.0.0", default-features = false, features = ["macos_fsevent"] }
notify-debouncer-full = { version = "=0.8.0", default-features = false, features = ["macos_fsevent"] }
sha2 = "=0.11.3"                                   # FileDigest = SHA-256 (already in the step-4 tree)
atomic-write-file = "=0.3.1"                       # file writes + workspace.json (already in the tree)
tokio = { workspace = true }                       # sync (broadcast/mpsc/Mutex), fs, time
tokio-stream = { version = "=0.1.19", default-features = false, features = ["sync"] }
futures-util = "=0.3.34"
serde = { workspace = true }
serde_json = { workspace = true }
thiserror = { workspace = true }
tracing = "=0.1.44"
uuid = { workspace = true }                        # EventId minting for gap frames
hex = "=0.4.3"                                     # digest formatting (already in the step-4 tree)

[target.'cfg(target_os = "macos")'.dependencies]
unicode-normalization = "=0.1.26"                  # NFC registry keys; must NOT be used on Windows

[dev-dependencies]
tempfile = { workspace = true }
```

Deliberately absent: `jwalk`, `wax`, `glob`, `walkdir` (transitive), `dunce`, `gix`, `git2`,
`command-group`, `duct`, `xshell`, any secret-scanner crate, any async SQL driver.

### 14.2 `crates/engine` additions

```toml
codedon-core = { workspace = true }        # step 5
# codedon-storage is already a dependency from step 4 (the registry persists through it, §10.3)
# (route handlers use axum::response::sse — no new crate)
```

### 14.3 Workspace root additions

Only the entries step 5 actually adds are listed; `sha2`, `hex`, `atomic-write-file`, `crc32fast`,
`rusqlite` and the HTTP/runtime pins are already present from steps 3–4 (the step-4 landing added
`sha2 = "=0.11.3"`, `hex = "=0.4.3"`, `atomic-write-file = "=0.3.1"`).

```toml
[workspace.dependencies]
ignore = "=0.4.35"
globset = "=0.4.22"
notify = { version = "=9.0.0", default-features = false, features = ["macos_fsevent"] }
notify-debouncer-full = { version = "=0.8.0", default-features = false, features = ["macos_fsevent"] }
tokio-stream = { version = "=0.1.19", default-features = false, features = ["sync"] }
futures-util = "=0.3.34"
unicode-normalization = "=0.1.26"      # consumed only under cfg(target_os = "macos")
```

### 14.4 `deny.toml` (measured requirement, not a guess)

`cargo deny check licenses` on the full chosen closure with the repository's current allow-list
**fails on two crates** [MEASURED]:

```text
error[rejected]: notify v9.0.0            — CC0-1.0 - Creative Commons Zero v1.0 Universal
error[rejected]: xxhash-rust v0.8.21      — BSL-1.0 - Boost Software License 1.0
```

With `CC0-1.0`, `BSL-1.0`, `Unlicense` and `MIT-0` added it passes (`licenses ok`, all 106 registry
packages of the probe closure; the `MIT-0` branch exists because `dunce` is in the *candidate* set,
not the chosen one). `Unlicense` is
*not* needed today (every Unlicense crate in the closure is dual-licensed with MIT and the OR
expression is satisfied by the MIT branch, including the non-SPDX `Unlicense/MIT` spelling), but
§12's policy names it, so add it for policy alignment and future crates:

```toml
allow = [
    "MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Unicode-3.0", "Zlib",
    # §12 policy already allows these; the enforcement list was narrower than the policy.
    "CC0-1.0", "BSL-1.0", "Unlicense",
]
```

`THIRD_PARTY.md` gains one row per new crate (origin, version, copyright, licence, modifications:
none). The step-1 evidence's open item #4 ("`notify` CC0 + `xxhash-rust` BSL not in the allow-list
yet") is closed here with the measurement that proves which ids are load-bearing.

### 14.5 Measured cost [MEASURED 2026-12-02]

| closure | packages | build | probe binary |
| --- | --- | --- | --- |
| repository's current resolved graph (step 3 + step 4, storage landed) | 147 registry packages | — | engine release binary 1,009,152 B (the step-3 measurement, architecture §3.4) |
| step-5 minimal chosen crate (this §14.1 + the shared vocabulary deps) | **100 packages total (98 registry)** | **19.9 s** warm release build (`lto = "fat"`, `codegen-units = 1`) | **2,280,960 B** stripped (probe calls every API) |
| step-5 **addition** over the repository graph (union of targets) | **+33 packages** (10 real code crates + platform/`windows-sys` variants + `objc2` macOS-only metadata) | — | — |

Real additions that run on Windows: `ignore`, `globset`, `bstr`, `walkdir`, `same-file`,
`winapi-util`, `notify`, `notify-types`, `notify-debouncer-full`, `file-id`, `rustc-hash`,
`xxhash-rust`, `crossbeam-deque`, `crossbeam-epoch`, `tokio-stream`, `unicode-normalization`,
`tinyvec`, plus a second `windows-sys` version (0.60 vs the tree's 0.101 — `multiple-versions = "warn"`
covers it; both are MIT/Apache). The binary delta in the real crates will be well under the probe's
2.28 MB because LTO strips unused code; the exact number is a step-5 measurement on the built
`codedond` (the probe is an upper bound that links every API).

---

## 15. Measured summary (one place)

All `[MEASURED 2026-12-02, Windows 11 NT 10.0.26200, i9-12900KF, NTFS, rustc/cargo 1.99.0]`.
Probe sources and raw outputs: `%TEMP%\codedon-step5\{probe,min}` (not committed).

**Traversal** (10,166-entry synthetic tree; 40 dirs × 152 entries + 4,000 ignored objects + `.git`):
`ignore` parallel tree profile 14.70 ms (6,125 entries); serial 35.55 ms; index profile 13.14 ms
(6,081); no filters 9.52 ms (10,166); `walkdir` 11.81 ms; `jwalk` 4.66 ms. Semantics: gitignore
`build/` excluded, `*.log` excluded, `!keep.log` whitelisted, hidden shown, `.git/HEAD` walked
without the VCS filter. `IncrementalIgnore`: build + 6,040 queries 34.35 ms, correct ignore/whitelist
answers; `Gitignore::matched` wrong for a child of an ignored directory, `*_any_parents` correct.

**Watcher** (NTFS): raw write→event p50 0.41 ms / p95 0.66 ms; 500-file burst → 1,553 raw events in
135.7 ms of writes; debouncer-full 300 writes/20 files → 21 events; mini → 42 events; file rename →
`Modify(Name(Both))` with both paths; dir rename → `Both`; debouncer `watch()` on 10,123 files:
recommended cache **531–619 ms**, `NoCache` **0.21–0.41 ms**.

**Hashing** (256 MiB): sha2-256 163.19 ms (1,569 MiB/s), blake3 98.83 ms (2,590), xxhash-rust xxh3
streaming 57.74 ms (4,434), xxh3 one-shot 14.37 ms (17,815), crc32fast 49.33 ms (5,189). 2,000 ×
7-byte files: sha2 0.077 ms/file, blake3 0.074 ms/file. 1 MiB: sha2 p50 0.441 / p95 0.499 ms.

**Atomic write** (existing target): 64 KiB p50 2.176 / p95 3.200 ms; 1 MiB p50 2.769 / p95 3.872 ms;
`tempfile`+persist 64 KiB p50 2.377 / p95 3.287 ms; 0 leftover temp files after 300 commits; rename
over existing file works.

**Paths/safety**: plain long paths (307-char dir, 316-char file) work on this host; `\\?\` works;
`std::fs::canonicalize` returns verbatim `\\?\C:\…`; `dunce` strips; volume `case_insensitive=true`,
`normalization_insensitive=false`; junction `is_symlink=true`, not walked, but read through it
succeeds and canonicalises **outside the root**.

**Event bus**: ring push 64 KiB p50 0.0 / p95 0.1 µs; retained 512 entries / 32 MiB (byte bound
first); replay of 512 entries 14.1 µs; broadcast 10,000 sends past a stalled receiver → one
`Lagged(5904)`; SSE frame render (370 B) 0.10 µs.

**Dependencies/licences**: full probe closure 106 registry packages, 0 licence violations with
`CC0-1.0`+`BSL-1.0`+`Unlicense`+`MIT-0`; without the additions, 2 rejections (`notify` CC0,
`xxhash-rust` BSL). Minimal chosen closure 100 packages, 19.9 s warm release build, 2,280,960 B
stripped probe binary; +33 packages over the repository graph.

**Git**: 6,082 tracked files; `git status --porcelain=v2 -z` 70.17 ms total (~42 ms over the 28.2 ms
spawn baseline); `git diff --numstat` 68.27 ms; `git rev-parse` 55.96 ms; `git worktree add` 3.28 s;
ignore matching case-sensitive unless `core.ignorecase=true`.

**Host**: Windows 11 26200, i9-12900KF 16C/24T, 68.5 GB RAM, NTFS; `cargo 1.99.0`, `cargo-deny
0.22.2`, `git 2.54.0.windows.1`.

---

## 16. Risks

Ranked by (probability × cost). Each has a mitigation and a falsifier.

| # | risk | P | impact | mitigation | falsifier |
| --- | --- | --- | --- | --- | --- |
| R5-1 | **Debouncer tree-walk on open** (recommended cache: measured 0.5–0.6 s / 10k files, seconds on a monorepo, and it follows symlinks) | high if copied from the README | high (workspace open feels broken) | custom bounded lazy `FileIdCache` (§4.3); a test asserts `watch()` < 50 ms on the 10k fixture and that no code path constructs `RecommendedCache` | `watch()` > 50 ms on the 10k CI fixture, or a rename outside the root in cache diagnostics |
| R5-2 | **macOS rename pairing without the id cache** — a rename of an old file may arrive as delete+create | medium | medium (review/attribution UX) | accept the honest fallback for unobserved files; seed the cache from listing/read/stat; test on `macos-14` hardware; UUID/digest-based UI pairing as a view-model heuristic, never as engine truth | a macOS rename test that reports delete+create where Windows reports `renamed`, and users notice lost history |
| R5-3 | **Backend event loss / rescan storm** (FSEvents drops on bulk checkout, inotify overflow, RDCW buffer overflow) | medium | high (tree/search goes stale) | `Flag::Rescan` → rescan + replayable gap (§4.4/§9.6); rescan capped at 10k changes per root; `watch`/`fsmonitor` degrade visible in `/v1/health` | CPU spike after a `git checkout` of a large branch; a stale tree with no gap |
| R5-4 | **Network-volume workspace** (no reliable native events; SMB rename semantics) | medium | medium (stale tree, surprise "save lost") | detect volume; `PollWatcher` 2 s + degraded state; atomic write's same-dir temp keeps per-file safety; documented in the UI | events never arrive on a mapped drive and no degraded banner is shown |
| R5-5 | **Windows long-path support is host-dependent** (measured: works here with plain paths; a default registry on CI may not) | medium | medium (workspace won't open / file not found) | `FsPath` always prefixes `\\?\`/`\\?\UNC\` beyond ~240 UTF-16 units; >260-char fixture in the `windows-2025` gate; errors are typed | a >260 path fails in CI on a machine where the plain path was assumed to work |
| R5-6 | **Registry identity collisions** (Windows case variants, macOS NFC/NFD, junctions, 8.3 names) | medium | high (two ids for one folder; wrong events) | volume-trait probe + NFC-on-macOS-only + case fold + `(volume, file_index)` duplicate check (§10.4) | two registered workspaces resolving to the same directory, or one workspace appearing twice |
| R5-7 | **Symlink/junction escape through the fs boundary** (measured: read through a junction succeeds; only canonical containment catches it) | medium | **critical** (writes outside the workspace) | canonicalise the parent and containment-check before every leaf access; refuse symlink/junction leaves; the junction test is in the first security suite | any test write landing outside the root, or a path accepted whose canonical form is outside |
| R5-8 | **Atomic replace loses macOS xattrs/ACLs** (quarantine, Finder tags) | medium | low-medium (user surprise) | documented limitation; `xattr` copy in the write path if reported; never `ReplaceFileW` without a platform crate | a user reports lost Finder tags/quarantine on save |
| R5-9 | **`.git` / `.codedon` walked** when hidden files are shown (measured: `.git/HEAD` listed) | high without the filter | medium (huge walks, internal-state leak) | `filter_entry` for VCS internals + `.codedon`; test asserts neither appears | a listing containing `.git/objects` or `.codedon/index/code.db` |
| R5-10 | **SSE cursor semantics drift** (step-3 text says u64; contract says EventId) | high if not reconciled | medium (replay bugs) | implement the contract (EventId); fix the step-3 doc (§17); the replay test uses contract ids; §9.3 classification is tested | any client parsing `Last-Event-ID` as a number |
| R5-11 | **Double-buffer race** (subscribe/snapshot order) | medium | medium (duplicate/missing events) | subscribe first, snapshot, filter by seq; reconnect test asserts exactly-once delivery | a duplicate id or a missing id in the reconnect test |
| R5-12 | **Secret heuristics misfire** (blocks a legitimate agent write, or misses a real secret) | medium | medium (agents blocked; leak) | policy matrix (§7.4): never block user saves, typed refusals, per-rule ids, allowlists, false-positive corpus with per-rule budgets, fuzz the classifier | a false refusal on a fixture repo, or a real key format not in the rules table |
| R5-13 | **Watcher/debouncer crate churn** (debouncer-full 0.8 is a new major; notify 9 raised MSRV to 1.91) | medium | low-medium | exact pins; all `notify` types confined to `core::watch`; the step-5 gate suite is the upgrade test | a `notify 10`/debouncer 0.9 release requiring changes outside `core::watch` |
| R5-14 | **`notify` features break the macOS build** if the architecture's "default-features off" is copied | medium | high (macOS dead) | explicit `features = ["macos_fsevent"]`; macOS CI has the watcher test | the macOS CI job fails to compile `notify` |
| R5-15 | **Ring eviction under 64 KiB event payloads** (measured: only 512 entries fit) → more `replay_window_exceeded` | low-medium | low-medium | the 64 KiB publish bound and a `seq`-based `dropped`; the UI resyncs on gap; `doctor` shows ring usage | frequent `replay_window_exceeded` during normal agent sessions |
| R5-16 | **`EventStreamQuery.types` cannot deserialize** with axum's `Query`/serde_urlencoded | high (found in the code) | medium (route 400s/misparses) | custom comma-separated deserializer + route test (§11.5) | a `types=` query that returns 400 or silently ignores the filter |
| R5-17 | **Registry state ↔ storage rows diverge** when a write-behind command fails (the registry is in memory, the DB is truth) | medium | medium (a workspace "disappears" after restart) | command seam (§10.3) + `storage_degraded` surfaced + reconcile-on-restart test + `doctor` duplicate/gap report | a registration that exists in the UI session but not after restart, with no degraded banner |
| R5-18 | **git absent** on a user's machine | low | medium (SCM panel dead) | `git_unavailable` typed state + banner, everything else works; no bundled git | a user with no git sees a crash or a silent empty panel |
| R5-19 | **Contract revision churn** (gap frame, trust route, two fields) collides with step 6 bindings | medium | low-medium | one revision (3) that step 6 generates from; re-bless once; the shell cannot be built without the types | two revisions in the same week, or hand-written gap parsing in TS |

---

## 17. What changed since the architecture document

*Numbered findings of this pass, each either a version/behaviour fact the document could not know or
a decision it left open. The proposed edits in §18 carry these into the governing document.*

1. **§2.3's SSE contract is now concrete and differs from step-3's text.** The implemented contract
   uses an `EventId` (`evt_<uuidv7>`) as `Last-Event-ID`/`after`; the ring is a ring of **frames**
   (events + gaps) so gaps replay; gap reasons are a closed six-value vocabulary; the subscriber cap
   is 8; the events route must be outside the request-timeout layer. (E26)
2. **§3.2/§3.3: `codedon-core` keeps its model-only edge.** The registry is an in-memory state
   machine in core that emits `RegistryCommand`s; the engine (the only crate allowed to depend on the
   data layer, and already `codedond → codedon-storage`) persists them through the step-4 write-behind
   (`Write::UpsertWorkspace`, `Write::SetWorkspaceTrust`). Core defines `CoreError`; the engine maps it
   (core never depends on `codedon-api`). This needs **no change** to `tools/check_dag.py`, whose
   current rule is `codedon-core → codedon-model only`. (E27)
3. **The security-parity reference is wrong in §14 step 5**: the suite is §11.1 **#12**, not #13
   (#13 is the terminal restore record). The suite gains the **junction/reparse-point escape** case
   (measured) and the secret-classification cases. (E30)
4. **§12.1's `notify` row is a macOS build break** ("default-features off"): FSEvents is compiled on
   macOS regardless and needs `macos_fsevent`'s objc2 crates. The correct pin is
   `default-features = false, features = ["macos_fsevent"]`, and the same on
   `notify-debouncer-full`. (E31)
5. **`ignore` moves from "0.4" to `=0.4.35`**, and the step takes **`notify-debouncer-full`
   0.8.0**, **`tokio-stream` 0.1.19 (`sync`)**, **`sha2` 0.11.3**, and **`unicode-normalization`
   0.1.26 (macOS only)**. `globset` arrives through `ignore`. `walkdir`/`same-file`/`xxhash-rust`/
   `file-id` become transitive facts that the licence table must name. (E31/E39)
6. **The licence enforcement list was narrower than the §12 policy**: the step-5 closure needs
   **`CC0-1.0`** (`notify`) and **`BSL-1.0`** (`xxhash-rust`) added to `deny.toml`, measured to fail
   without them; `Unlicense` is added for policy alignment but is not load-bearing today. (E32)
7. **The watcher is one supervisor with a custom `FileIdCache`**, not one debouncer per workspace and
   not the recommended cache: measured 0.5–0.6 s/10k files for `watch()` otherwise, and the walk
   follows symlinks. FSEvents roots are registered in batches (`update_paths`) to avoid O(N²) stream
   rebuilds. (E28)
8. **`ignore` 0.4.35 supplies `IncrementalIgnore`**, so the watcher and one-level listings and the
   walker share one matcher; `Gitignore::matched` alone is wrong for children of ignored
   directories (measured). (E28)
9. **Traversal policy**: hidden files are *shown* in the tree (the IDE must show dotfiles), VCS
   internals and `.codedon` are filtered, `require_git(true)`/`parents(false)` for the tree,
   `parents(true)` for the index, and case-insensitivity comes from `git core.ignorecase` or the
   probed volume — never from the OS name. (E26/E28)
10. **Hashing stays SHA-256** because `FileDigest` is contractually SHA-256; blake3's 1.65× measured
    advantage is rejected with reasons (algorithm is wire-visible, `cc`/licence surface), and
    xxhash is rejected as non-cryptographic. (E33)
11. **Secrets are a hand-rolled classifier with a written policy matrix**, not a scanner crate; user
    saves are never blocked by content heuristics; agent writes are refused by rule id; the UI
    learns about a sensitive entry through a new optional field. (E34)
12. **Atomic write is `atomic-write-file`** (same-dir temp → `sync_all` → rename): same-volume by
    construction, no `ReplaceFileW`, macOS xattr/ACL loss is a recorded limitation. (E33)
13. **Git is argv-only `git`**; `git2` is rejected because its bundled libgit2 is GPL-2.0 (the
    metadata-level licence gate is blind to it), and `gix` is deferred. Measured status cost ~42 ms
    on 6k files. (E31)
14. **Jobs/tasks are not step 5**: propose **step 5b** (git helper + job runner) before step 6; the
    stack is `tokio::process` + platform tree-kill (Job Objects / process groups). (E35)
15. **The contract needs schema_revision 3**: a typed `SseGap`/`GapReason`, a trust route, and two
    additive file fields (§11.6). Without them the shell (step 6) would hand-parse gaps and duplicate
    product rules in TS. (E36)
16. **Workspace identity is volume-sensitive**, not platform-named: Windows is case-insensitive but
    **Unicode-sensitive** (measured), macOS is both case- and normalization-insensitive (probe per
    volume), and duplicate detection also uses `file-id` (volume+index) to catch junctions and 8.3
    spellings. Forbidden-root, limit and nested-workspace rules are now specified. (E37)
17. **The ring is byte-bound first at 64 KiB payloads** (512 entries retained, measured), and
    `doctor` must expose ring/watcher/subscriber counters so a support bundle can show them.
    (E26/E38)

---

## 18. Proposed edits to `rebuild-core-architecture.md`

Proposed, **not applied**. Numbering continues step-4's E16–E25.

**E26 — §2.3 (events row) and §14 step 5 (SSE sentence).** Replace the events row with:

> Bounded **single** event ring for all topics (a topic is a filter, not a ring per topic): at most
> 4,096 entries **and** at most 32 MiB total, evicting the oldest on either bound. The ring stores
> **frames** — `Event` (`EventEnvelope`) or `Gap` — so a loss is replayable. The SSE `id:` and the
> `Last-Event-ID`/`?after` cursor are the envelope's **`EventId` (UUIDv7)**, not a per-run integer;
> `seq` stays inside the envelope for ordering and dedupe. Replay: subscribe to the broadcast first,
> snapshot the ring, stream replay then live with `seq` dedupe. An id older than the engine's start
> yields `gap{reason:"engine_restarted"}`; an evicted id yields
> `gap{reason:"replay_window_exceeded",oldest_id,newest_id}`; a lagged receiver yields
> `gap{reason:"dropped",dropped:N}`; watcher overflow/rescan yields a **replayable**
> `gap{reason:"watcher_rescan"|"watcher_overflow"}`; never silence. 8 concurrent subscribers, the
> 9th is 503. `GET /v1/events` is outside the request-timeout layer, behind host/token/contract/CSRF;
> 15 s keep-alive; 64 KiB per published frame.

**E27 — §3.2 (crate graph) and §3.3 (crate table).** Record the composition-root seam (no new edge):

> `codedon-core` stays **model-only** (the §3.2 rule and `tools/check_dag.py`'s current
> `ALLOWED_WORKSPACE_DEPS`) and owns the registry state machine; it emits small
> `RegistryCommand::{Upsert, SetTrust, SetLastOpened, Remove}` values. `codedond` — already
> `codedond → codedon-storage` — loads the rows at startup, feeds them to the registry, and queues
> each command through the step-4 writer (`Write::UpsertWorkspace`, `Write::SetWorkspaceTrust`,
> `CoalesceClass::State`; a trust grant is Tier-0 and audited). A persistence failure degrades storage
> (`/v1/health`) and is reconciled on restart; it never rolls back visible registry state. Core exposes
> `CoreError` + model types; the engine maps `CoreError → ErrorCode` and holds `Arc<Core>` in
> `AppState`. No `core → storage`, `storage → core` or `api → core` edge is added; `tools/check_dag.py`
> needs no change.

**E28 — §3.3 (`codedon-core` row) + §14 step 5.** Replace the responsibility sentence with:

> workspace registry (ids, marker file, volume-sensitive root keys, trust, limits, open/close),
> confined fs boundary (canonical containment, symlink/junction refusal, VCS/secret policy, 1 MiB
> write / 4 MiB read caps, atomic writes, SHA-256 digests), **one watcher supervisor**
> (`notify` 9.0.0 + `notify-debouncer-full` 0.8.0, `EventKindMask::CORE`, follow-symlinks false,
> 200 ms/50 ms, custom bounded lazy `FileIdCache`, batched FSEvents root updates, PollWatcher for
> network volumes, `Flag::Rescan` → rescan + gap), event bus (ring of frames, broadcast fan-out,
> gap classification, `doctor` counters), and (step 5b) argv-only git + the job runner.

**E29 — §8.1 (files on disk).** Add the marker and the watcher note:

> `<workspace>/.codedon/workspace.json` = `{schema, id, name, created_at, trusted_at}` written
> atomically; it lets a folder keep its workspace id if the data directory is lost and is how a
> reinstall adopts an existing registration. `.codedon/` and VCS internals (`.git`, `.hg`, `.svn`,
> `.bzr`) are filtered from listings and walks. Watcher state is in memory + `/v1/health`, never on
> disk. `logs/jobs/` is step 5b.

**E30 — §11.1 #12 and §14 step 5 gate.** Correct and extend the security suite:

> "security-parity rules as a test suite (Host/Origin/token, root confinement, secret refusal,
> argv-only git)" is **#12** (the step-5 gate's "§11.1 #13" is a typo; #13 is the terminal restore
> record). Add the cases measured in step-5 research: **Windows junction/reparse-point escape**
> (a directory reparse point is `is_symlink() == true` and is not walked, but direct access through
> it resolves outside the root — the boundary must canonicalise the parent and refuse), VCS-internal
> and `.codedon` refusal, credential filename **and** content classification with the 7.4 policy, and
> the >260-character path fixture.

**E31 — §12.1 (dependency rows) and §12.2.** Add the step-5 rows and correct the two entries:

> `ignore` **0.4.35** (Unlicense OR MIT) — walker + `IncrementalIgnore`; `globset` **0.4.22**
> (transitive, Unlicense OR MIT) — user globs; `notify` **9.0.0** (CC0-1.0) with
> `default-features = false, features = ["macos_fsevent"]` — **not** "default-features off": on macOS
> the FSEvents module compiles unconditionally and needs that feature's objc2 crates;
> `notify-debouncer-full` **0.8.0** (MIT OR Apache-2.0) with the same feature; `sha2` **0.11.3**
> (MIT OR Apache-2.0) — `FileDigest`; `tokio-stream` **0.1.19** (`sync`; MIT) — SSE fan-out;
> `unicode-normalization` **0.1.26** (**macOS only**; (MIT OR Apache-2.0) AND Unicode-3.0) — NFC
> registry keys. Transitive and named for the licence table: `notify-types` 2.3.1, `file-id` 0.2.3,
> `walkdir` 2.5.1, `same-file` 1.0.6, `xxhash-rust` 0.8.21 (BSL-1.0), `bstr`, `aho-corasick`,
> `memchr`, `crossbeam-deque/epoch`, `rustc-hash`, `windows-sys` 0.60 (second version). Rejected and
> named: `jwalk`, `wax` (placeholder `pori =0.0.0`), `watchexec`, `hotwatch`, `notify-debouncer-mini`,
> `glob`, `globwalk`, `blake3`, `xxh3`, `ringbuf`, `async-broadcast`, `dunce`, `gix` (v1),
> `git2` (**bundled libgit2 is GPL-2.0 with a linking exception; the metadata-level gate cannot see
> it**), `command-group`, `duct`, `xshell`, `zxcvbn`, the Rust secret scanners.

**E32 — §12 (policy) and `deny.toml`.** Make the enforcement list match the policy:

> `deny.toml`'s allow-list gains **`CC0-1.0`**, **`BSL-1.0`** and **`Unlicense`**. Measured: the
> full candidate closure **fails** with only the current list — `notify` (CC0-1.0) and `xxhash-rust`
> (BSL-1.0) are rejected; with the additions it passes `cargo deny check licenses` across all 106
> registry packages of the probe closure. `cargo-deny` stays pinned at 0.22.2 because the non-SPDX
> `Unlicense/MIT` spelling is parsed as a disjunction there.

**E33 — §4/§8.2 (file digests and writes).** Add:

> File content identity is **SHA-256** (`sha2` 0.11.3, streaming 128 KiB; measured 1,569 MiB/s,
> 1 MiB p50 0.44 ms) — blake3 is faster (2,590 MiB/s) but `FileDigest` is contractually SHA-256 and
> the algorithm is client-visible; xxhash is non-cryptographic and never used for identity. A
> truncated read returns `meta.digest = None`. Writes are `atomic-write-file` 0.3.1 (temp in the
> destination directory → `sync_all` → rename; measured 64 KiB p50 2.18 ms, 1 MiB p50 2.77 ms);
> same-volume by construction; no `ReplaceFileW`; macOS xattrs/ACLs are **not** preserved (recorded
> limitation); process-kill safe, power-loss may lose the last write.

**E34 — new §8.8 or a §8.4 paragraph (secret classification).** Add the classifier and policy matrix
of this document §7: pure `SecretClassifier` returning `None | Filename(class) | Content(rule_id)`;
user reads/writes never blocked by content heuristics; agent writes refused by rule id with a typed
`file_secret_refused` and audit row; index/search excluded; a false-positive corpus with per-rule
budgets; a `.codedon` allowlist recorded on use; no scanner crate (watch list: `secretshape`).

**E35 — §14 (steps).** Insert step 5b and restate step 5's text/gate:

> **Step 5 — `codedon-core` (registry, fs boundary, watcher, events, SSE).** As this document §11/§14
> (fill in the step-1 `crates/core` skeleton; mount the 12 contract routes; contract revision 3 for
> the gap frame/trust route/file fields). *Gate:* the security suite of §11.1 #12 (with junction, VCS,
> secret, long-path cases) passes as the first tests; every route has an in-process + real-binary test
> with the contract codes/statuses; SSE replay/drop/overflow/shutdown tests pass; watcher tests pass on
> Windows **and** macOS with the measured budgets; registry identity tests (case/Unicode/junction/
> marker/limits/trust/nested); `cargo deny` green with the three new ids; ring memory ≤ 32 MiB; walk
> 10k ≤ 50 ms; watch() 10k ≤ 50 ms; `doctor` prints workspaces/watchers/ring/subscribers.
> **Step 5b — core git helper + job runner.** Argv-only `git` (status/diff/hunks/worktrees) and the
> argv job runner (process groups/Job Objects, caps, redacted argv, `interrupted` on restart).
> *Gate:* the measured git latency recorded; cancel kills grandchildren on both OSes; 500 KB log cap;
> an `interrupted` job on a killed engine; no shell string anywhere.

**E36 — §2.3/§W2 and `contract/v1`.** Add the schema_revision 3 list (this §11.6): `SseGap` frame +
closed `GapReason`; `POST /v1/workspaces/{id}/trust`; optional `FileMeta.sensitive` and
`FileEntry.ignored`; the TS bindings regenerate once. Note that the SSE id semantics are
`EventId`-based (E26) and that `EventsReplayQuery.types` is a comma-separated list on the wire.

**E37 — §2.6 (workspace tenancy) and §8.1.** Add the registry rules:

> Root identity is volume-sensitive: probe each volume once (in memory, keyed by volume serial) for
> case-insensitivity and Unicode normalisation-insensitivity; core computes a comparison key that is
> NFC-normalised only where the volume is normalisation-insensitive (macOS) and **never on Windows**
> (NFC/NFD are distinct files there), with case folding following `git core.ignorecase` or the volume.
> The durable duplicate guard stays the step-4 `workspaces.root_path UNIQUE` index over the
> **canonical on-disk path**; core additionally re-checks `(volume_serial, file_index)` from
> `file-id` on load and on register (junctions/aliases), so **step 5 needs no migration**. Registration
> refuses drive/filesystem roots, system trees, the home directory itself, the data directory and its
> ancestors, non-directories, and duplicate roots; limits are 64 registered / 8 open; nested
> workspaces are allowed with deepest-root event attribution; trust is set at registration (and by the
> new trust route) as a `workspace_trust` row and does not carry over when the folder moves; display
> uses the canonical on-disk case, never the client string. A duplicate found in the DB is reported by
> `doctor` and refused, never merged.

**E38 — §15 (risks) and §14 step 5 `doctor`.** Add the step-5 risk rows (this §16 R5-1…R5-19,
compressed) with their falsifiers; add ring/watcher/subscriber counters to `doctor --json`.

**E39 — §11.2 (reused dependencies).** Add `ignore`, `notify`, `notify-debouncer-full`,
`tokio-stream`, and note `sha2`/`atomic-write-file` are already in the step-4 set; keep `gix` out and
record the `git2` licence finding.

**E40 — §14 step 6 and §14 step 8.** Step 6: the shell consumes `SseGap`/`EventId` cursors from the
generated bindings, and the UI resync rule on `gap` is a view-model test. Step 8: the index walker is
the step-5 `ignore` profile with `parents(true)` and `max_filesize`; `jwalk` is re-weighed only with a
profile in hand.

---

## 19. Sources

Primary (fetched 2026-12-02 unless noted):

- crates.io API per crate: `https://crates.io/api/v1/crates/<name>`, `/<name>/<version>`,
  `/<name>/<version>/dependencies`, `?q=<query>&per_page=8` — versions, dates, SPDX licences, MSRVs,
  editions, feature maps, dependency lists, for: `ignore 0.4.35`, `globset 0.4.22`, `walkdir 2.5.1`,
  `same-file 1.0.6`, `notify 9.0.0`, `notify-types 2.3.1`, `notify-debouncer-full 0.8.0`,
  `notify-debouncer-mini 0.8.0`, `file-id 0.2.3`, `xxhash-rust 0.8.21`, `sha2 0.11.3`, `digest 0.11.3`,
  `unicode-normalization 0.1.26`, `tinyvec 1.13.3`, `tokio-stream 0.1.19`, `futures-util 0.3.34`,
  `atomic-write-file 0.3.1`, `tempfile 3.27.0`, `jwalk 0.9.0`, `wax 0.7.0` (+ its `pori =0.0.0`
  dependency and the `pori 0.0.0` placeholder), `watchexec 8.4.4`, `watchexec-events 6.1.3`,
  `hotwatch 0.5.0`, `glob 0.3.4`, `globwalk 0.9.1`, `regex 1.13.2`, `blake3 1.8.9`, `xxh3 0.2.0`,
  `twox-hash 2.1.5`, `crc32fast 1.5.6`, `ringbuf 0.6.0`, `async-broadcast 0.7.2`, `dunce 1.0.5`,
  `gix 0.91.0`, `git2 0.21.0`, `libgit2-sys 0.18.8+1.9.7`, `command-group 5.0.1`, `duct 1.1.2`,
  `xshell 0.2.7`, `zxcvbn 3.1.2`, `secretshape 0.1.0`, `secrets_scanner 0.2.3`, `secretscan 0.2.5`,
  `ripsecrets 0.1.11`, `rustleaks-core 0.3.0`, `secrets-le 2.6.1`, `leakhound 0.3.0`, `axum 0.8.9`,
  `tokio 1.54.1`.
- `ignore` 0.4.35 source: `src/walk.rs` (`WalkBuilder` option docs incl. `ignore_case_insensitive`,
  `hidden`, `parents`, `require_git`, `max_filesize`, `filter_entry`, `build_parallel`),
  `src/incremental.rs` (`IncrementalIgnore` docs, `matched`, `matched_path_or_any_parents`,
  snapshot-at-directory-granularity warning), `src/gitignore.rs`.
- `notify` 9.0.0 source: `src/lib.rs` (features, `RecommendedWatcher` cfgs, FSEvents root limit,
  watched-path change table, `update_paths` batching), `src/config.rs` (`follow_symlinks` default,
  event-kind mask, Windows separator style, poll interval/compare-contents), `src/error.rs`
  (`MaxFilesWatch`, `WatchStartFailed`), `src/windows.rs` (`BUF_SIZE`, `ERROR_NOTIFY_ENUM_DIR` →
  `emit_rescan`), `src/inotify.rs` (`Q_OVERFLOW` → `Flag::Rescan`), `src/fsevent.rs`
  (`MustScanSubDirs`/user/kernel dropped → `Flag::Rescan` + `info`), `Cargo.toml.orig`
  (`macos_fsevent = ["objc2-core-foundation", "objc2-core-services"]`, optional deps,
  `crossbeam-channel`/`flume`/`tokio` optional and not default).
- `notify-types` 2.3.1 source: `src/event.rs` (`EventKind` hierarchy, `EventKindMask::CORE`,
  `Flag::Rescan` docs and `info` strings, `Event::need_rescan`, `tracker`), `src/debouncer_full.rs`
  (`DebouncedEvent`).
- `notify-debouncer-full` 0.8.0 source: `src/lib.rs` (`Config` default timeout 500 ms / tick
  timeout/4, `new_debouncer_opt`, `watch()` → `add_root` → `cache.add_path`, `need_rescan` handling,
  rename stitching docs), `src/cache.rs` (`FileIdCache` trait, default `add_path` walks with
  `WalkDir::follow_links(true)`, `rescan`), `src/file_id_map.rs`.
- `notify-debouncer-mini` 0.8.0 source: `src/lib.rs` (`new_debouncer(timeout, handler)`,
  `DebouncedEventBatch::{Events,Rescan}`).
- `atomic-write-file` 0.3.1 source: `src/lib.rs` (temp-in-destination-directory, `sync_all` +
  rename, metadata-preservation notes: Unix permissions by default, **no ACLs/xattrs/SELinux on any
  platform**), `src/unix.rs` (`try_preserve_permissions` default true).
- `xxh3` 0.2.0 source: `src/lib.rs` (only `hash64_with_seed`/`hash128_with_seed`, no streaming
  API).
- libgit2 `COPYING`: <https://raw.githubusercontent.com/libgit2/libgit2/main/COPYING> (GPL-2.0
  with a linking exception; bundled PCRE2/OpenSSL/zlib/MIT components).
- Apple filesystem normalisation/case behaviour (APFS case-insensitive default, normalization-
  insensitive comparison; HFS+ NFD) — the platform notes the previous repository collected:
  `[PAIR ../scraplibrary/docs/platforms.md]`, and Apple's APFS/FSEvents documentation as cited by
  `notify`'s own docs.
- git behaviour: `git check-ignore` and `core.ignorecase` measured with `git 2.54.0.windows.1`;
  `git status --porcelain=v2`, `git worktree list --porcelain`, `git diff --numstat` invocation
  semantics from `git help status/diff/worktree`.

Repository sources:

- `docs/rebuild-core-architecture.md` §0 (P1/P2/W1/W2), §2.3–§2.6, §3.1–§3.4, §4.1 E4, §8.1,
  §11.1 #12, §12.1/§12.3, §13, §14 steps 4–6, §15.
- `docs/research/step-3-engine-stack.md` §5.1–§5.5 (SSE contract, binding rules), §6 (middleware
  order), §11.1 (tokio-stream/futures-util decision), §14 E3/E5.
- `docs/research/step-4-storage-stack.md` (storage schema this step consumes; the `notify`/`xxhash`
  allow-list warning that this step discharges).
- `docs/scaffold-step1-evidence.md` (licence allow-list, open item #4),
  `docs/scaffold-step2-evidence.md`, `docs/scaffold-step3-evidence.md` (step-record conventions,
  SSE/deadline findings).
- `crates/model/src/{id.rs,event.rs,file.rs,workspace.rs,job.rs,path/*}`,
  `crates/api/src/{files.rs,workspaces.rs,events.rs,routes.rs,error.rs}`,
  `contract/v1/{VERSION,README.md,CHANGELOG.md,golden/*}`, `crates/engine/src/http/*`,
  `Cargo.toml`, `deny.toml`, `rust-toolchain.toml`.
- Probe outputs (this session, `%TEMP%\codedon-step5\`): the component probe (8 subcommands), the
  minimal-dependency probe, the `cargo deny` runs, and the git timing script. Not committed.

## 20. Unverified and open items (each names the step that discharges it)

1. **macOS FSEvents behaviour on hardware**: rename pairing with the lazy cache, `Flag::Rescan`
   delivery, the FSEvents root limit, APFS case/normalisation probes, atomic rename/fsync durability,
   and the `PollWatcher` fallback for network volumes — `[UNVERIFIED — step 5 CI on macos-14]`.
2. **macOS rename fidelity without the recommended cache** (R5-2): whether FSEvents renames of
   never-observed files must degrade to delete+create; measure with a scripted rename matrix on a real
   Mac and decide whether the cache needs a cheap seed (initial asynchronous walk with a cap, off the
   open path) — `[UNVERIFIED — step 5]`.
3. **Windows long-path support on CI**: this host allowed a 307-character plain path; `windows-2025`
   may not. The gate must run with the default registry setting and prove the `\\?\` path is what
   makes long paths work — `[UNVERIFIED — step 5 gate]`.
4. **`ignore` hidden/`require_git`/`parents` product defaults**: the tree shows hidden files and the
   index hides them; user feedback may want a setting. The defaults are test-pinned, the setting is a
   step-7/8 UI task — `[PLANNED]`.
5. **Contract revision 3 timing**: the gap frame and trust route are needed by the shell (step 6);
   the two file fields could slip. Decide at step 5's start, re-bless once — `[PLANNED]`.
6. **`DELETE /v1/workspaces/{id}`**: the contract has no delete route; step 5's registry needs one
   eventually (the UI must forget a registration). Not required by the gate; propose for step 6/7
   alongside the trust route — `[PLANNED]`.
7. **Junction detection on older Rust**: `FileType::is_symlink()` returned true for a junction here
   (1.99); if the MSRV build (1.98) behaves differently, the boundary's reparse-point check must fall
   back to a Windows file-attribute read in `codedon-platform` — `[UNVERIFIED — step-5 MSRV CI]`.
8. **`xattr` preservation on save** (R5-8): no decision needed until a report; the candidate is the
   `xattr` crate (MIT/Apache, safe API) in `codedon-platform` — `[PLANNED phase 2]`.
9. **Ring payload mix in production**: the measured 512-entry retention at 64 KiB is a worst case;
   after step 10 (agents publish 64 KiB agent events) measure the real event-size distribution and
   decide whether the ring needs per-frame byte accounting or a larger byte budget — `[UNVERIFIED —
   step 10]`.
10. **The `secretshape` watch list**: re-evaluate at 1.0 or if the rule table exceeds ~30 provider
    rules; do not adopt below 1.0 — `[PLANNED]`.
11. **`git status` polling cadence**: the 250 ms coalescing and cache key are proposals; the shell's
    SCM panel (step 6) measures perceived latency and the real cost on larger repositories —
    `[UNVERIFIED — step 6]`.
