# codedon (rebuild)

A fresh foundation for codedon: an agentic coding IDE for **Windows and macOS**.

This repository is intentionally new. The previous implementation lives untouched in
`../scraplibrary` as the reference, the library, and the fallback; nothing here is copied
from it yet.

## Non-negotiables

- **Best for the product, not fastest to ship.** Foundations are chosen on product fit;
  schedule is a consequence.
- **Permissive licences only**: MIT, Apache-2.0, BSD, ISC. No AGPL, GPL, or FSL in the
  shipped tree or installer. Optional components count only if proven absent from the tree.
- **Windows and macOS first-class**, including accessibility, IME, signing/notarization and
  the platform permission models.
- **Evidence over claims**: model-level tests, headless snapshots, contract tests, and
  receipts for user-visible actions.

## Status

**Step 4 of 10 complete — `codedon-storage`: SQLite schema, migrations, write-behind and the
crash-draft journal (2026-12-02). Still no user-facing app yet**: no UI, no editor, no terminal and
no workspaces. The ten scaffold steps in §14 of the core document come first, and each one's gate
must be proven before the next starts.

- **`crates/storage` (package `codedon-storage`)** is the engine's storage layer: one SQLite
  database per data directory opened with the researched pragma set (`journal_mode=WAL` verified,
  `synchronous=NORMAL` raised to `FULL` for Tier-0 batches, `mmap_size=0`, `defensive`, macOS
  `fullfsync`), a hand-rolled forward-only migration runner (SHA-256 checksums over CRLF-normalised
  bytes, refuse-newer, refuse-modified, one `BEGIN IMMEDIATE` transaction per migration,
  `VACUUM INTO` pre-migration snapshots), the initial 15-table schema including
  `schema_migrations`, a single-writer lease (std writer thread + bounded `tokio::sync::mpsc` +
  `oneshot` acks, a keyed coalescing dirty map on the async side, backpressure and a degraded
  state), and the `CDR2` crash-draft journal (per-buffer snapshot, header+text CRC32s, atomic
  temp→fsync→rename, clean-shutdown marker, 4 MiB/64 MiB/14-day caps).
- **`codedond` is now durable**: it opens storage after the engine lock and before `engine.json`,
  records `schema.db_user_version` in the discovery file, runs draft recovery at startup, tick-drains
  coalesced writes, maps fatal storage refusals to **exit 1** with stable codes
  (`db_from_newer_version`, `db_migration_modified`, `data_dir_not_local`, …), and on shutdown
  flushes → `wal_checkpoint(TRUNCATE)` + `optimize` → writes the clean-shutdown marker → removes
  the record → releases the lock **last**. `doctor` reports the SQLite version/features, database
  schema and `quick_check`, WAL mode/size/checkpoint, backups, drafts and the marker.
- **Gates green locally:** fmt, clippy `-D warnings`, **312 tests** (311 passed, 1 ignored — the
  contract bless test), including 58 storage unit, 15 storage integration (one real
  `TerminateProcess`/`SIGKILL` draft-recovery test), 44 engine unit and 8 new real-binary storage
  integration tests; `cargo deny` (no config change); the DAG gate extended for
  `codedon-storage`; the AGPL licence fixture; a generated `THIRD_PARTY.md` drift check (132
  registry components, drift-free); and an MSRV `1.98.0` check.
- Evidence: [`docs/scaffold-step4-evidence.md`](docs/scaffold-step4-evidence.md) — the exact
  schema, the migration/journal policies, the startup/shutdown order, measured results and the
  step-5 starting point. Step 3's record remains at
  [`docs/scaffold-step3-evidence.md`](docs/scaffold-step3-evidence.md). **Known open items:** CI
  has still not been observed running (the repository has no remote), the macOS `fullfsync` code
  path is compiled only on macOS, and volume-type detection beyond UNC paths belongs to
  `codedon-platform`.
- **Next: step 5 — `codedon-core`** (workspace registry, confined fs boundary, `ignore` walker,
  `notify` watcher, SSE event bus with ring + `Last-Event-ID`).
  [`docs/scaffold-step4-evidence.md`](docs/scaffold-step4-evidence.md) ends with the starting-point
  list.

Foundation decisions (both recorded; the two documents are reconciled with each other):

- **UI platform: decided** — [`docs/rebuild-ui-foundation.md`](docs/rebuild-ui-foundation.md)
  (Tauri 2.12 + TypeScript web UI, CodeMirror 6, xterm.js; Rust for engine/PTY/LSP-DAP/computer use;
  Rune as the documented fallback).
- **Core architecture: decided** — [`docs/rebuild-core-architecture.md`](docs/rebuild-core-architecture.md)
  (two-hop IPC, 16 Rust crates + 1 vendored, the Rust/TS seam, document/save-conflict protocol,
  terminal daemon + xterm.js, ACP-only agents, computer use, storage, platform/packaging,
  verification, reuse audit, first 10 scaffold steps, risks). Index of the numbered decisions is §13.
- **Computer use: decided** inside the core document (`C1`–`C5`, §7): permissive-only native Rust
  driver; the Orca PowerShell helper is rejected as a shippable base after an AMSI/Defender finding;
  Cua Driver is not a base while its repository ships AGPL-3.0/FSL code.
- Summary of both: [`docs/DECISIONS.md`](docs/DECISIONS.md).

Application code starts with the ten scaffold steps in §14 of the core document; each has a gate
that must be proven (on Windows **and** macOS) before the next step.

## Layout

```
crates/         Rust workspace — 5 of the 16 planned crates exist; model/api/storage/engine are
                real, core is still its step-5 skeleton; see crates/README.md
contract/v1/    the /v1 wire contract: version stamp, canonical JSON goldens, schema-diff gate
tools/          gates: cargo-metadata DAG checker, licence-gate fixture, THIRD_PARTY generator
.github/        CI: fmt, clippy -D warnings, tests, cargo deny, licence gate, DAG gate, MSRV
docs/           decisions, research, scaffold evidence
vendor/         vendored crates (MIT, attributed) — step 9
apps/codedon/   Tauri app: src/ (TS web UI) + src-tauri/ (the only OS-facing Rust) — step 6
```

## Relationship to the old repo

`../scraplibrary` remains the source of the scrap library, the proven engine and the
terminal daemon. Components may be reused as dependencies or ported only after a licence
audit and an explicit decision record; this repo does not fork that history.
