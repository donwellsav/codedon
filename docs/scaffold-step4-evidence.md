# Scaffold step 4 evidence — `codedon-storage` (schema, migrations, write-behind, crash-draft journal)

Status: **complete locally, 2026-12-02.** The implementation is the commit
`scaffold step 4: codedon-storage — SQLite schema, migrations, write-behind, crash-draft journal` on
`main` (the hash is recorded in the hand-off; a commit cannot contain its own hash).

This record covers §14 step 4 of [`rebuild-core-architecture.md`](rebuild-core-architecture.md):

> **Step 4 — `codedon-storage` (schema, migrations, journal).**
> DB open/create, WAL, migration runner, initial tables (§8.2), write-behind skeleton,
> single-writer lease, crash-draft journal file format.
> *Gate:* fresh-DB migration test; a "DB from a newer version refuses to open" test; a "modified
> applied migration refuses to stop" test; a migration fixture from the previous version applies and
> asserts rows; `PRAGMA journal_mode` returns `wal` after a reopen; a `PRAGMA compile_options`
> assertion that `ENABLE_FTS5` is present and a real `fts5` table round-trips; `VACUUM INTO`
> produces a snapshot that opens; a `TerminateProcess`/`kill -9` test proves a typed draft is
> recovered (and that a clean quit does not prompt); a non-local data dir is refused with
> `data_dir_not_local`.

The component decisions are [`research/step-4-storage-stack.md`](research/step-4-storage-stack.md)
(2026-12-02). This step follows its versions and pragma/journal decisions; the deviations are named
in "Deviations" below, and the architecture edits it required (E16–E19, E22–E25) are applied and
marked `*(updated by research E16)*` … in the architecture document.

## Environment

| | |
| --- | --- |
| Host | Windows 11 Home, `Microsoft Windows NT 10.0.26200.0`, x86_64 |
| Build toolchain | `cargo 1.99.0 (5f94df478 2026-08-27)`, `rustc 1.99.0 (b940084d7 2026-09-28)` (pinned by `rust-toolchain.toml`) |
| Toolchain path | `C:\Users\dwell\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin` (cargo is **not** on `PATH` by default) |
| MSRV toolchain | `1.98.0-x86_64-pc-windows-msvc` (the declared `rust-version`) |
| `cargo-deny` | `0.22.2` at `C:\Users\dwell\.cargo\bin\cargo-deny.exe` |
| Python | 3.12.10 (`python`) |
| Base commit | `395f473 docs: research the step-4 storage stack` |
| SQLite | **3.54.1** (3054001), bundled by `libsqlite3-sys` 0.40.0; `PRAGMA compile_options` includes `ENABLE_FTS5/RTREE/STAT4/DEFAULT_FOREIGN_KEYS/USE_URI/THREADSAFE` |

Reproduction preamble (PowerShell):

```powershell
cd "D:\ai projects\storytold\codedon"
$toolchain = "C:\Users\dwell\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin"
$env:PATH = "$toolchain;$env:USERPROFILE\.cargo\bin;$env:PATH"
$cargo = Join-Path $toolchain 'cargo.exe'
```

## Delivered

### Files

| area | files |
| --- | --- |
| crate | `crates/storage/Cargo.toml`; `src/lib.rs` (the `Storage` facade, `StorageOptions`, `ShutdownReport`, `checkpoint_if_idle`) |
| SQLite adapter | `src/db.rs` (writer/read-only connections, exact pragmas + readbacks, WAL/checkpoint/optimize, `VACUUM INTO`, immutable snapshot verification, features probe, `Inspection`, `Table`) |
| migrations | `src/migrations.rs`, `migrations/0001_init.sql` (embedded with `include_str!`), `src/clock.rs` |
| write-behind | `src/write.rs` (typed `Write` API for all 14 data tables, coalescing dirty map, bounded channel, writer std thread, Tier-0 `synchronous=FULL`, acks, backpressure, degraded state, checkpoint/snapshot/close commands) |
| crash-draft journal | `src/draft.rs` (`CDR2` encode/decode, atomic writes, recovery scan, truncate, caps, retention, privacy) |
| clean-shutdown marker | `src/clean.rs` |
| volume guard | `src/volume.rs` (UNC/network refusal) |
| gates | `tests/storage_gates.rs` (10), `tests/draft_crash.rs` (5, incl. a real `TerminateProcess`/`SIGKILL` recovery) |
| engine wiring | `crates/engine/src/serve.rs` (volume → lock → log → **storage** → token → bind → record → serve; ordered shutdown), `src/record.rs` (`schema.db_user_version`), `src/error.rs` (storage variant + stable `code()`), `src/doctor.rs` (7 storage checks), `src/cli.rs` (fatal code printed), `src/lib.rs` (module docs) |
| engine gates | `crates/engine/tests/storage.rs` (8 real-binary tests), `tests/support/mod.rs` (helpers), `tests/lifecycle.rs` (record schema assertion), `tests/profile.rs` (manifest tripwire) |
| workspace/policy | `Cargo.toml` (member, exact pins), `Cargo.lock`, `tools/check_dag.py` (storage rule + self-tests), `tools/gen_third_party.py` (`codedon-storage`), `THIRD_PARTY.md`, `LICENSES/README.md`, `LICENSES/Zlib.txt`, `.gitattributes` (`*.sql text eol=lf`), `README.md`, `crates/README.md`, `docs/DECISIONS.md`, architecture §8.1/§8.2/§8.7/§12.1/§14 |
| docs | this file |

No `../scraplibrary` change, no UI/Tauri, no `codedon-config`/keychain code, no SSE/workspace
handlers (step 5).

### Dependencies (exact pins, `[workspace.dependencies]`)

`rusqlite = "=0.43.0"` (`bundled`, `backup`), `sha2 = "=0.11.3"`, `hex = "=0.4.3"`,
`crc32fast = "=1.5.6"`, `atomic-write-file = "=0.3.1"`; the crate reuses `serde`, `serde_json`,
`thiserror`, `tokio` (`sync` + `time`; dev adds `macros`, `rt-multi-thread`), `tracing` and the
workspace path dependency `codedon-model`. Dev-only: `tempfile`, `rusqlite` (fixtures), `tokio`
runtime for `#[tokio::test]`. Deliberately absent: any async SQL driver, any migration crate,
`memmap2`, any channel crate, any keyring/JSONC crate. The storage closure takes the shipped graph
from 104 to **132 registry components** (measured by `tools/gen_third_party.py`), and
`cargo deny check` passes **without a `deny.toml` change**; the only new licence text is
`LICENSES/Zlib.txt` (`foldhash` 0.2.0 via `hashbrown` → `libsqlite3-sys`), with `BSD-3-Clause`
already present for `atomic-write-file`/`subtle`.

## Schema (§8.2, migration `0001_init`)

All tables are `STRICT` (SQLite rejects a wrong storage class instead of coercing it); timestamps
are Unix milliseconds in `INTEGER` columns; immutable files are the truth and the DB is the index,
exactly as §8.1/§8.5/§8.6 say.

| table | purpose | tier / coalescing |
| --- | --- | --- |
| `schema_migrations` | migration ledger: `version, name, checksum, applied_at, duration_ms, binary` | written by the runner |
| `workspaces` | workspace registration (`root_path` unique) | state, 250 ms |
| `workspace_trust` | trust decision + note | state, 250 ms |
| `recent_files` | `(workspace_id, path)` recents, `opened_at` | state, 250 ms |
| `settings_kv` | settings cache only (JSONC files remain the truth) | state, 250 ms |
| `jobs` | durable job row (kind, phase, payload) | state, 250 ms |
| `job_logs_meta` | log path, bytes, truncated flag | documents, 500 ms |
| `agent_sessions` | session index (`events.jsonl` is truth) | state, 250 ms |
| `agent_turns` | turn index `(session_id, seq)` | documents, 500 ms |
| `agent_queue_items` | the prompt queue/outbox | **Tier-0** |
| `annotations` | workspace annotations | documents, 500 ms |
| `receipts_index` | queryable receipt projection; sealing is a durability event | **Tier-0** |
| `terminal_layouts` | saved layouts (JSON) | documents, 500 ms |
| `harness_registry` | detected agent harnesses | state, 250 ms |
| `audit_log` | append-only audit trail (`id INTEGER PRIMARY KEY AUTOINCREMENT`) | **Tier-0** |

Indexes: workspace recency, recent-file recency, job workspace, session recency, queue state,
annotation path, audit time. Foreign keys are declared with the documented cascade/set-null
semantics and `PRAGMA foreign_key_check` must be clean before any migration commits.

`PRAGMA user_version` mirrors `MAX(schema_migrations.version)`; the runner refuses a database where
the two disagree (`db_schema_inconsistent`).

## Migration policy

The runner is hand-rolled (about 540 lines including documentation; its tests live below that) because the product requires four things no
candidate crate does at once: **content checksums**, **refuse-newer**, a **pre-migration verified
snapshot**, and a **fixture per migration**. `rusqlite_migration` tracks state only in
`PRAGMA user_version` (an edited applied migration is undetectable) and `refinery` brings its own
table/model/deps; the licence question is closed for both (research §4).

Order of operations on `Storage::open`:

1. open the writer connection with the exact pragma set below (WAL verified, never assumed);
2. read `PRAGMA user_version` **and** `MAX(version)`; if either exceeds the binary's newest
   migration → `db_from_newer_version`, exit 1, no writes; if they disagree →
   `db_schema_inconsistent`;
3. verify every applied row's SHA-256 against the embedded SQL (`include_str!`), over
   **CRLF-normalised** bytes → `db_migration_modified` / `db_migration_missing`, exit 1;
4. if pending migrations exist and the database is not brand new: `VACUUM INTO
   backups/pre-v<N>-to-v<M>-<utc>.db`, verify it by opening read-only with `?immutable=1` and
   running `PRAGMA quick_check`, keep the newest **2**;
5. per pending migration, one `BEGIN IMMEDIATE` transaction:
   `PRAGMA defer_foreign_keys=ON`, execute the file, insert the ledger row, `PRAGMA
   user_version=<v>`, `PRAGMA foreign_key_check` (must be empty), `COMMIT`. Any error →
   `ROLLBACK` → `db_migration_failed{version,name,message}`, exit 1; never continue to the next
   migration;
6. record `duration_ms` after the commit (a metrics update must never fail the migration).

Checksums are SHA-256 over `sql.replace("\r\n", "\n")`; `.gitattributes` pins `*.sql text eol=lf`;
a unit test hashes the same migration in CRLF and LF form and requires equality. A second open with
no pending migrations is a no-op. The fixture tests use a test-only second migration (inline) to
exercise upgrade, and a deliberately broken one to prove full rollback: the failed file's DDL, its
ledger row and its `user_version` bump all disappear, and the database reopens cleanly.

## Pragmas (writer connection, in this order)

```sql
PRAGMA busy_timeout       = 5000;      -- first: the WAL header rewrite can hit a lock
PRAGMA journal_mode       = WAL;       -- readback MUST be "wal"
PRAGMA synchronous        = NORMAL;    -- raised to FULL for a Tier-0 batch, restored after
PRAGMA foreign_keys       = ON;
PRAGMA wal_autocheckpoint = 1000;
PRAGMA journal_size_limit = 16777216;
PRAGMA temp_store         = MEMORY;
PRAGMA cache_size         = -16000;
PRAGMA mmap_size          = 0;         -- explicit: no memory-mapped I/O
PRAGMA trusted_schema     = OFF;
PRAGMA defensive          = ON;        -- write-only: effect tested, not readback
PRAGMA fullfsync          = ON;        -- macOS only (cfg(target_os = "macos"))
```

Measured readbacks on this host: `journal_mode=wal` (persists across reopen), `synchronous=1`,
`foreign_keys=1`, `busy_timeout=5000`, `wal_autocheckpoint=1000`, `journal_size_limit=16777216`,
`temp_store=2`, `cache_size=-16000`, `mmap_size=0`, `trusted_schema=0`. `defensive` returns no
rows; the gate proves its **effect** — an `INSERT` into an FTS5 shadow table (`search_data`) is
refused. Reader connections are `SQLITE_OPEN_READ_ONLY` + `query_only=ON`; the gate proves a reader
cannot write and that `query_only=1`.

## Write-behind

```text
async side (the engine)                     std writer thread ("codedon-storage-writer")
────────────────────────                    ─────────────────────────────────────────────
queue(write) → keyed dirty map          ──►  bounded tokio::sync::mpsc (1024)
  state     250 ms window                    Batch { ops, tier, ack }
  documents 500 ms window                    BEGIN IMMEDIATE; apply; COMMIT
  cap 10,000 keys → next tick forces all     (Tier-0: synchronous=FULL, restored after)
Tier-0 execute() → send().await, 2 s    ◄──  oneshot ack (Result<Ack, StorageError>)
flush() / flush_due() / snapshot() / checkpoint()
```

- **Coalescing is on the async side**, keyed by `(table, primary key)`; last write wins. The writer
  thread has no timers: it is a `blocking_recv` loop. The engine's `serve.rs` spawns a 100 ms tick
  that calls `flush_due()`, so the 250/500 ms windows are enforced by due times, and a full dirty
  map forces a flush even before they elapse.
- **Tier-0 is a kind, not a table list**: `agent_queue_items`, receipt sealing (`receipts_index`)
  and `audit_log`. The writer raises `synchronous=FULL` before the transaction, restores `NORMAL`
  after (even on failure), and only then acks — so an awaited ack means durable, which the gate
  proves by reading the row on an independent read-only connection *after* the ack.
- **Backpressure**: coalesced work never blocks the caller; if the channel is full the batch stays
  in the dirty map and the next tick retries. Tier-0 waits up to 2 s for queue space
  (`storage_busy` after that) and is never dropped. The unit gate parks the writer thread behind a
  gate, fills the capacity-1 channel and asserts the deadline path, then releases and proves the
  writer recovers.
- **Failure policy**: the first write error records `WriteStatus::Degraded{message}`, fails pending
  acks and refuses new Tier-0 work (`storage_degraded`); the thread stays alive to serve
  `flush`/`checkpoint`/`snapshot`/`close`, and a later successful batch clears the state. A
  degraded writer cannot silently lose a Tier-0 row.
- **No async SQL, no pool, no `Mutex<Connection>`**: one writable `Connection` on its own thread;
  reads use separate read-only connections. The four-connection read pool behind
  `spawn_blocking`+`Semaphore(4)` is deliberately not built until step 5 has real readers.
- Typed API: `Write` has one variant per initial data table, each carrying its row record
  (`WorkspaceRecord`, `Write::PutSetting(SettingRecord)`, `Write::AppendAudit(AuditRecord)`, …) with
  its table, tier and coalescing key derived from the type. A test asserts every initial table has a
  typed write and that the Tier-0 set is exactly the three documented variants.

Measured on this host (gate tests, `--nocapture`):

| measurement | result |
| --- | --- |
| 2,000 settings rows queued then flushed through the channel (one batch) | **15.6 ms**, all committed |
| Tier-0 single-row commits, n=20 (each with `synchronous=FULL`) | total 33.8 ms; **p50 1.53 ms, p95 2.40 ms** |
| whole storage unit suite (58 tests) | 0.41–0.44 s |
| engine clean shutdown (flush → checkpoint → marker → close) | WAL 0 B after stop; `storage.closed` before `engine_stopped` |
| release binary size | 5,305,344 B stripped (step 3: 3,194,880 B; +2,110,464 B / +66 % — bundled SQLite + storage) |

## Crash-draft journal (`CDR2`)

Format v1, one small file per buffer, written atomically:

```text
magic "CDR2" | u16 version=1 | u16 flags=0
u32 header_len | u32 header_crc32
header (UTF-8 JSON): buffer_id, workspace_id, relative_path, base_mtime_ns, base_size,
                     saved_sha256_prefix, written_at
u32 text_len | u32 text_crc32 | text (UTF-8, typed verbatim)
```

Path: `<data-dir>/drafts/<workspace-id>/<buffer-id>.draft`. The buffer id is a new
`codedon-model` typed id (`buf_` + UUIDv7), deliberately **not** a hash of the path, so a rename
does not orphan a draft; the header's `relative_path` is metadata. A file may contain several
records (the layout is a record sequence; existing bytes are never rewritten in place) — v1 writes
exactly one; the reader keeps the **last complete** record and treats a torn tail as disposable,
which is also what `DraftJournal::truncate` repairs.

- **Atomicity**: `atomic-write-file 0.3.1` temp → `sync_all` → rename (Unix: `renameat` + dir
  `fsync`; Windows: `MoveFileEx`). A process kill is safe (old or new draft survives); a power loss
  may lose the last draft write because this is `fsync`, not `F_FULLFSYNC` — documented, and
  acceptable because the file on disk is truth.
- **Recovery**: a scan verifies magic/version/flags/CRCs and the header identity; a corrupt record
  is discarded whole (never partially restored), an unknown version is ignored (never prompted), an
  oversize file is discarded with `oversize`, and stale `atomic-write-file` temp siblings older
  than 24 h are pruned. `DraftJournal::recover(previous_shutdown_clean)` returns drafts only when
  the previous shutdown was **unclean**; after a clean shutdown the files are left to retention and
  `stale` is counted, so the product can never show a false "recovered unsaved changes" prompt.
- **Caps**: payload ≤ 4 MiB (over → `draft_oversize`, caller logs `draft_skipped_oversize`, never
  truncate silently), drafts directory ≤ 64 MiB (oldest pruned; `drafts_full` if even the new file
  cannot fit), retention 14 days. Unix drafts are `0600`; the recovery log line carries the buffer
  id and never the text (asserted by the engine gate).
- **Clean-shutdown marker**: `<data-dir>/clean-shutdown`, written atomically only after a successful
  flush+checkpoint, removed at the next successful open, absent after a kill. It is the single byte
  of state that decides both "prompt for drafts?" and "run `quick_check` at startup?".

Measured: the kill test (the test binary re-invokes itself, writes a draft, signals ready and is
killed by `Child::kill` → `TerminateProcess` on Windows / `SIGKILL` on Unix) reopens the real data
directory and recovers the exact text; all 5 journal integration tests (kill/recover, clean no-prompt,
CRC corruption discard, truncate repair, caps) run in ~0.1 s. Repeated writes leave exactly one
`.draft` file and no temp siblings. Snapshot verification detects a corrupted snapshot file.

## Engine wiring

### Startup order (`crates/engine/src/serve.rs`)

```text
1. volume::ensure_local(data_dir)      UNC/network path → exit 1 (code data_dir_not_local); nothing created
2. create the data directory
3. take engine.lock                    another engine → exit 20, nothing else touched
4. open the log (only the lock owner writes it)
5. Storage::open_with(...)             open_writer + pragmas (WAL verified) + marker take
                                       + quick_check if previous shutdown unclean
                                       + migrations (VACUUM INTO snapshot first)
                                       + draft recovery scan
                                       + start the writer thread
                                       any failure → exit 1 with a stable storage code
6. generate + write engine.token (0600)
7. bind 127.0.0.1:0
8. write engine.json atomically        carries schema.db_user_version
9. state = ready; serve; 100 ms coalescing tick drains write-behind windows
```

### Shutdown order

```text
cancel root token → stop accepting → drain in-flight responses (3 s deadline)
→ drain supervised tasks (signal watcher + write-behind tick; 3 s)
→ flush write-behind queue
→ PRAGMA wal_checkpoint(TRUNCATE) + PRAGMA optimize
→ write clean-shutdown marker (only if flush+checkpoint succeeded)
→ join the writer thread
→ remove engine.json → remove engine.token
→ flush log → release engine.lock (last)
```

The real-binary gate proves the order by finding `engine_shutdown_graceful` < `storage.closed` <
`engine_stopped` in `engine.log`, that `engine.json` is gone, and that the WAL sidecar is 0 bytes
after a clean stop.

### `engine.json`

The six step-3 fields plus:

```json
{"pid":94772,"port":59098,"token_path":"C:/.../engine.token","contract_version":"v1",
 "started_at":"2026-12-02T13:01:41.401Z","version":"0.1.0","schema":{"db_user_version":1}}
```

The record stays fail-closed (`deny_unknown_fields`); `schema.db_user_version` must be ≥ 1, and a
record written before step 4 (without the field) is refused rather than half-interpreted.

### Startup failure codes (all exit 1)

| code | meaning |
| --- | --- |
| `data_dir_not_local` | UNC/network data directory (checked before the lock) |
| `db_open_failed` / `db_sqlite_failed` | SQLite cannot open/read the database (e.g. corrupt file) |
| `db_pragma_failed` | a startup pragma did not take effect (e.g. WAL silently refused) |
| `db_corrupt` | `quick_check` after an unclean shutdown reported damage |
| `db_from_newer_version` | the database is newer than this binary |
| `db_schema_inconsistent` | `user_version` and `schema_migrations` disagree |
| `db_migration_modified` / `db_migration_missing` | an applied migration changed / was removed |
| `db_migration_failed` | a pending migration failed and rolled back |
| `db_snapshot_failed` | the pre-migration snapshot could not be produced or verified |

The CLI prints the code after the message (`codedond: … (code: db_from_newer_version)`), so a
support bundle can grep one vocabulary shared with the storage error enum.

### `doctor`

Seven storage checks were added to the flat check list (no restructure): `sqlite` (bundled 3.54.1,
FTS5, JSON), `database` (path, schema version, size, migration count; newer → fail, pending →
warn), `db_integrity` (`PRAGMA quick_check`), `db_journal` (`journal_mode`, WAL size, and a real
`checkpoint(TRUNCATE)` when the engine lock is free), `backups` (pre-migration snapshot count and
newest), `drafts` (files/workspaces/bytes; warns when an unclean exit left drafts to recover) and
`clean_shutdown` (marker present / absent-first-run / absent-crash). `doctor` never prints the token
and never includes draft text.

Real run (debug binary, this host):

```text
codedond doctor — engine 0.1.0, contract v1 (schema revision 2)
  ok    platform         windows x86_64 (Windows and macOS are the supported targets)
  ok    data_dir         C:/Users/.../codedon-step4-demo-96dc2a1d (source: --data-dir)
  ok    data_dir_writable writable
  ok    lock             held by a running engine (single instance is working)
  ok    record           .../engine.json (pid 94772, port 59098, engine 0.1.0, contract v1, schema db v1)
  ok    token            .../engine.token (per-user ACL (no POSIX mode))
  ok    health           127.0.0.1:59098 answered: state ready, uptime 1169 ms
  ok    contract         engine and codedond both speak v1 (schema revision 2)
  ok    sqlite           SQLite 3.54.1 (bundled), FTS5 yes, JSON yes
  ok    database         ...\codedon.db (schema v1, 4.0 KiB, 1 migration)
  ok    db_integrity     PRAGMA quick_check: ok
  ok    db_journal       journal_mode wal, WAL 165.0 KiB (the running engine checkpoints at shutdown)
  info  backups          .../backups (no pre-migration snapshots yet)
  ok    clean_shutdown   an engine is running (the marker is written at shutdown; absent after a kill)
  ok    drafts           0 draft file(s) in 0 workspace(s), 0 B
  ok    log              .../engine.log (bounded, rotating)
16 checks: 15 ok, 1 info, 0 warn, 0 failed
doctor exit: 0
```

After `codedond stop`: `db_journal  journal_mode wal, WAL 0 B; checkpoint(TRUNCATE) busy=0, log=0,
checkpointed=0`, `clean_shutdown  clean-shutdown marker present`, `database  schema v1, 160.0 KiB`,
`16 checks: 12 ok, 4 info, 0 warn, 0 failed`, exit 0.

### Contract

**No wire change in step 4.** `HealthResponse` is untouched; storage status is reported by
`doctor` and the logs. Adding a `storage` object to `/v1/health` (research E19's
`storage_degraded`) would be a schema revision 3 under the contract policy, and step 4 has no real
storage consumer on the wire yet, so it is correctly deferred to the step that introduces one (step
5's health/event work) rather than bumped speculatively. The brief explicitly allows this.

## Gate evidence

### Local gate table

| # | Command | Exit | Result |
| --- | --- | --- | --- |
| 1 | `cargo fmt --all --check` | 0 | clean |
| 2 | `cargo clippy --workspace --all-targets --locked -- -D warnings` | 0 | clean, no warnings |
| 3 | `cargo test --workspace --locked` | 0 | **312 tests: 311 passed, 0 failed, 1 ignored** (the contract bless test) |
| 4 | `cargo deny check` | 0 | `advisories ok, bans ok, licenses ok, sources ok` — **no `deny.toml` change** |
| 5 | `python tools/check_dag.py --self-test` | 0 | 14 checks, including `codedon-storage → codedon-api` and `codedon-storage → codedond` rejected |
| 6 | `python tools/check_dag.py` | 0 | 5 crates; `codedon-storage → codedon-model`, `codedond → api, model, storage` |
| 7 | `pwsh -NoProfile -File tools/check-licence-gate.ps1` | 0 | AGPL-3.0-only fixture rejected (cargo-deny exit 4) |
| 8 | `python tools/gen_third_party.py --check` | 0 | `THIRD_PARTY.md` matches `Cargo.lock` + `cargo tree`; 132 shipped-graph components |
| 9 | `rustup run 1.98.0 cargo check --workspace --all-targets --locked` | 0 | MSRV 1.98 builds |
| 10 | `cargo build --release -p codedond` | 0 | 54.8 s release build; stripped binary **5,305,344 B** (step 3: 3,194,880 B; +2,110,464 B / +66 %, the bundled SQLite amalgamation plus the storage layer) |

Test breakdown (all `--locked`):

| suite | tests |
| --- | --- |
| `codedon-model` unit + path algebra | 86 + 31 |
| `codedon-api` unit + contract | 38 + 8 (+1 ignored bless) |
| `codedon-core` skeleton | 2 |
| **`codedon-storage` unit** | **58** |
| **`codedon-storage` real crash-journal gate** | **5** |
| **`codedon-storage` storage gate** | **10** |
| **`codedond` unit** | **44** |
| `codedond` real-binary lifecycle (step 3) | 20 |
| **`codedond` real-binary storage (step 4)** | **8** |
| `codedond` config gates | 2 |
| total | **312** (311 passed, 1 ignored) |

### Step-4 gate coverage (each maps to a test)

| gate requirement | test |
| --- | --- |
| fresh DB: all tables, `user_version`, second open no-op | `storage_gates::a_fresh_database_is_created_wal_migrated_and_reopens_cleanly`, `migrations::tests::a_fresh_database_applies_every_migration` |
| newer DB refuses (`db_from_newer_version`, exit 1) | `storage_gates::a_database_from_a_newer_build_refuses_to_open`, `codedond::a_newer_database_refuses_to_start_with_exit_1_and_the_documented_code` |
| modified applied migration refuses | `storage_gates::an_edited_applied_migration_refuses_to_open`, `migrations::tests::an_edited_applied_migration_refuses_to_open` |
| removed migration refuses | `migrations::tests::a_removed_migration_refuses_to_open` |
| failed migration rolls back fully | `migrations::tests::a_failed_migration_rolls_back_completely` |
| previous-version fixture upgrades and keeps rows | `migrations::tests::a_previous_version_fixture_upgrades_and_keeps_its_rows` |
| pre-migration snapshot verified + retention 2 | `migrations::tests::a_pending_upgrade_takes_a_verified_snapshot_and_keeps_two` |
| CRLF/LF checksum stability | `migrations::tests::the_checksum_is_stable_across_line_endings` |
| `journal_mode` is `wal` after a reopen | storage gate + engine gate above |
| `ENABLE_FTS5` + real fts5 round-trip; JSON functions | `db::tests::the_bundled_sqlite_is_current_and_has_fts5_and_json`, `compile_options_include_fts5_and_the_flags_the_index_step_relies_on` |
| user_version/DDL transactionality | `a_failed_migration_rolls_back_completely` |
| reader cannot write; `query_only` | `db::tests::a_reader_connection_cannot_write` |
| `defensive=ON` observable effect | `db::tests::defensive_mode_blocks_shadow_table_writes` |
| `fullfsync` macOS-only code path compiles | `db::tests::fullfsync_is_enabled_only_on_macos` (`#[cfg]`; executes on `macos-14` CI) |
| 2,000 rows, coalescing, Tier-0 ack-before-callback, ordering, backpressure, dirty-map cap, shutdown flush | `write::tests::{two_thousand_rows_commit_in_one_flushed_batch, a_queued_key_coalesces_to_the_last_write, tier0_acks_only_after_the_commit_and_preserves_order, a_saturated_channel_times_out_tier0_without_busy_waiting, the_dirty_map_cap_refuses_new_keys_instead_of_blocking, flush_due_respects_the_windows_and_forces_past_the_cap, a_shutdown_flushes_queued_writes_and_checkpoints_the_wal, a_write_error_degrades_storage_and_refuses_new_tier0_work}` |
| draft `TerminateProcess`/`kill -9` recovery + clean no-prompt + CRC discard + truncate + caps | `draft_crash::{a_killed_process_leaves_a_recoverable_draft, a_clean_shutdown_never_prompts_for_a_draft, a_corrupt_draft_file_is_discarded_by_the_real_recovery_scan, the_journal_caps_are_enforced_on_a_real_write}`, `draft::tests::*` |
| `VACUUM INTO` snapshot opens and `integrity_check=ok` | `storage_gates::a_live_snapshot_is_vacuum_into_and_passes_integrity_check` |
| non-local data dir refused (`data_dir_not_local`) before lock | `volume::tests`, `codedon::a_network_data_directory_refuses_to_start_with_exit_1` (Windows), engine exit-1 gate |
| SQLite version/features measured | `db::tests`; `codedon doctor` shows `SQLite 3.54.1 (bundled), FTS5 yes, JSON yes` |
| engine startup/shutdown storage integration | `codedond/tests/storage.rs` (8 real-binary tests) |
| step-3 gate stays green | 20 lifecycle tests + 2 profile tests unchanged except the record-schema assertion |

### Raw lines from the runs

```text
### format        [exit code: 0]
### clippy        [exit code: 0]
### tests         test result: ok. 38 passed (api unit)
                  test result: ok. 8 passed; 1 ignored (api contract)
                  test result: ok. 2 passed (core)
                  test result: ok. 86 passed (model unit)
                  test result: ok. 31 passed (model path algebra)
                  test result: ok. 58 passed (storage unit)
                  test result: ok. 5 passed  (storage crash-journal integration)
                  test result: ok. 10 passed (storage integration)
                  test result: ok. 44 passed (engine unit)
                  test result: ok. 20 passed (engine lifecycle)
                  test result: ok. 2 passed  (engine config gates)
                  test result: ok. 8 passed  (engine storage integration)
### cargo deny    advisories ok, bans ok, licenses ok, sources ok
### dag self-test  14 checks (incl. codedon-storage -> codedon-api/codedond rejected)
### dag gate      codedon-storage -> codedon-model
                  codedond -> codedon-api, codedon-model, codedon-storage
                  DAG GATE PASSED: 5 workspace crates, every edge points down (3.2).
### licence gate  PASS: cargo-deny rejected the AGPL-3.0-only fixture (exit code 4).
### third party   THIRD-PARTY CHECK PASSED: 132 shipped-graph components, drift-free.
### msrv 1.98     Finished `dev` profile [exit code: 0]
### measured      [gate] write-behind: 2,000 settings rows through the channel in 15.6ms
                  [gate] tier0: 20 single-row commits in 33.8ms; p50 1.53ms, p95 2.40ms
```

## Deviations from the step-4 brief and from the research

1. **`CDR2` is a record sequence, and v1 still writes one atomic snapshot per buffer.** The brief
   calls the journal "append-only"; research §7 explicitly chooses *snapshot per buffer* for v1 and
   keeps append-only deltas as a measured falsifier. Both are satisfied honestly: the format is a
   sequence of self-delimiting `CDR2` records, existing bytes are never rewritten in place, v1
   writes exactly one record via `atomic-write-file` (temp→fsync→rename), and the reader /
   `truncate` handle multiple records and a torn tail so a future delta mode needs no migration.
   The unit test appends a second (torn) record to prove that path.
2. **Full volume-type detection is not in step 4.** `GetDriveTypeW`/`statfs` need `unsafe` FFI,
   which `[workspace.lints] unsafe_code = "forbid"` forbids in `codedon-storage`; that belongs to
   `codedon-platform` (its own scaffold step). Step 4 refuses the case the path itself proves — a
   UNC path is a network path by definition — **before** the lock or the database is touched, and
   the verified `journal_mode=WAL` readback is the second net for a silently-refused WAL. The
   remaining detection (mapped drive letters, cloud-sync folders) is recorded as an open item owned
   by `codedon-platform`.
3. **`/v1/health` is unchanged.** Research E19/task item 4 allow a storage status field only with a
   contract revision bump; step 4 has no wire consumer of storage state yet, so the degraded state
   is surfaced by `doctor` and the logs and a revision is not spent speculatively. The contract
   stays at `schema_revision 2`.
4. **No `codedon-config`, no keyring, no JSONC.** Step 4 is storage. Only the DB-backed
   `settings_kv` cache table exists; JSONC parsing/validation (`jsonc-parser`/`schemars`/
   `jsonschema`), keymaps and `keyring-core` arrive with the step whose gate needs them (the
   architecture still records their decisions; this step does not overreach).
5. **The snapshot is taken only for an existing database (`user_version > 0`).** A brand-new empty
   database has nothing to lose, and snapshotting it would add work to every first start/test.
   `VACUUM INTO` + immutable verification + retention-2 are all exercised by the fixture upgrade.
6. **`duration_ms` is recorded after the migration's commit.** A metrics update must never fail a
   migration; the ledger row already exists, so the tiny window where it reads 0 ms is harmless and
   the field is informational (research asked for it, not for transactional metrics).
7. **`doctor` runs a read-only `quick_check` while the engine is running**, and opens a writer
   connection for `wal_checkpoint(TRUNCATE)` only when the lock is free. The single-writer lease is
   what makes that safe; `quick_check` on a running database is read-only and concurrent with WAL.
   A TRUNCATE checkpoint with another reader in the same process cannot truncate (the gate drops its
   reader first); SQLite removes the sidecar when the last connection closes. A shutdown checkpoint
   that cannot truncate is reported as a warning, not a silent success.
8. **`defensive=ON` is proven by effect, not readback** — the FTS5 shadow-table write is refused on
   the pinned SQLite 3.54.1. This discharges research open item #3 for this engine version.
9. **The `test-util` feature idea was dropped.** Crate integration gates craft foreign databases
   with `rusqlite` as a *dev*-dependency (a fixture must not be produced by the code under test),
   so no test-only public API ships. The engine's startup-failure gate uses the same approach for a
   newer database and a corrupt file.
10. **`codedond` prints the stable startup code.** `StartupError::code()` returns the storage code for
    storage failures and step-3 names for lifecycle failures; the fatal line is
    `codedond: … (code: …)`. This is a diagnostic addition, not a wire change.
11. **`engine.json` gained `schema.db_user_version`**, as the step-3 hand-off required; it stays
    fail-closed, so a step-3 record (without the field) is refused rather than assumed.

## Discharged research open items (step-4 list §17)

| # | item | discharge |
| --- | --- | --- |
| 1 | macOS `fullfsync`/APFS behaviour | code path compiles under `cfg(macos)` with a macOS-only readback assertion; **not measured** (no Mac in this session) → CI `macos-14` is the gate, still open until CI runs |
| 3 | `PRAGMA defensive=ON` observable effect | discharged: FTS5 shadow-table write refused (`db::tests::defensive_mode_blocks_shadow_table_writes`) |
| 4 | exFAT/FAT32 data dirs | **open**: only UNC is detectable without a platform crate; owned by `codedon-platform` |
| 5 | `blocking_recv` shutdown race | discharged: gated-writer backpressure test + close/join under a full channel + "a shutdown flush" test |
| 9 | `VACUUM INTO` p95 on a realistically sized DB | **open** (step 5/6): step-4 DB is kilobytes; the snapshot primitive and verification are proven |

## Open items for later steps

- Step 5: build the read pool (`spawn_blocking` + `Semaphore(4)`, read-only connections) for real
  readers, and the `tokio::sync::watch`-driven settings reload once `codedon-config` exists.
- Step 5: add `notify` 9.0.0 (CC0-1.0) + `xxhash-rust` (BSL-1.0) to `deny.toml` with the watcher;
  step 4 deliberately adds no watcher.
- Step 5/6: `VACUUM INTO` p95 on a realistic database size; a user-facing export/restore CLI
  (`codedond restore` resolves the engine-stopped protocol; the `backup` feature is already on).
- `codedon-platform`: full volume-type detection (`GetDriveType`, `statfs`), filesystem-type warning
  for exFAT/FAT32.
- macOS: measure the `synchronous=FULL + fullfsync` Tier-0 latency on `macos-14`; CI has not been
  observed running (no remote), so this is the same CI-open item carried from step 3.
- `codedond doctor --deep` (full `integrity_check`) and `--bundle` remain unimplemented.
- Idle exit (research E7) is still deferred (needs connected-client tracking, step 5).

## How to re-run everything

```powershell
cd "D:\ai projects\storytold\codedon"
$toolchain = "C:\Users\dwell\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin"
$env:PATH = "$toolchain;$env:USERPROFILE\.cargo\bin;$env:PATH"

cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny check
python tools/check_dag.py --self-test
python tools/check_dag.py
python tools/gen_third_party.py --check
pwsh -NoProfile -File tools/check-licence-gate.ps1
rustup run 1.98.0 cargo check --workspace --all-targets --locked
cargo build --release -p codedond

# the step-4 gates alone:
cargo test -p codedon-storage
cargo test -p codedond --test storage
cargo test -p codedond --test lifecycle      # the step-3 gate must stay green

# the measured numbers (they print under --nocapture):
cargo test -p codedon-storage --lib write::tests::two_thousand -- --nocapture
cargo test -p codedon-storage --lib write::tests::tier0_acks -- --nocapture
```

## Step 5 starting point

Step 5 is `codedon-core` (§14 step 5): workspace registry, confined fs read/write/list, secret/VCS
refusal, 1 MiB write cap, `ignore`-based walk, `notify` watcher → events, and the SSE event bus with
ring + `Last-Event-ID`. It starts from these interfaces:

- **Crate:** `codedon-core` already exists (step-1 skeleton). The DAG rule is
  `codedon-core → codedon-model`; step 5 must add the allowed edge for `codedond → codedon-core` (and
  any core → storage edge it needs) **in the same change**, or the DAG gate will fail. If core needs
  the database, the deliberate decision is `codedon-core → codedon-storage` (storage is below core);
  the engine wires the `Storage` in and hands the pieces down — core never opens its own connection,
  because the single-writer lease is the engine's writer thread.
- **Storage API to build on:** `Storage::open_with(data_dir, &StorageOptions)` (already called by
  `serve.rs`), `storage.writer()` → `WriteHandle` (`queue`, `execute`, `flush`, `flush_due`,
  `checkpoint`, `snapshot`, `close`), `storage.journal()` → `DraftJournal` (`write`, `read`,
  `remove`, `truncate`, `recover`, `prune`, `stats`), `storage.recovery()` for the startup draft
  report, `codedon_storage::db::ReadOnly` for read paths (open one per task/worker; the pool is
  step 5's job), and `codedon_storage::db::inspect`/`features` for observability.
- **The ticker already exists:** `serve.rs` spawns `drain_coalesced_writes`, which calls
  `WriteHandle::flush_due()` every 100 ms and stops on the root cancellation token. Handlers can
  `queue(...)` freely; they must `execute(...)` only for Tier-0 work (it awaits the durable commit).
- **Schema rows:** all 15 tables exist and all 14 data tables have a typed `Write` variant. Step 5
  fills `workspaces`, `workspace_trust`, `recent_files`, and the agent tables; it should not edit
  `0001_init.sql` — new columns/tables are `0002_<name>.sql` with a fixture test and the CRLF test
  stays green.
- **Events:** the `audit_log` table (Tier-0 append) and the result of `storage.writer().status()`
  are the two observability feeds; the SSE ring lives in `codedon-core`, not storage. If a health
  field for storage state is added, it is a contract revision (bless flow, revision 3).
- **Errors:** map `StorageError::code()` into whatever the step-5 handler vocabulary needs; do not
  invent a second database error vocabulary.
- **Files/cleanup:** `Storage::shutdown()` is already called in the right place; do not reorder the
  shutdown (flush → checkpoint → marker → record removal → lock release last). Draft cleanup on
  save/discard/workspace-removal is the document layer's job (step 7) — step 4 exposes
  `DraftJournal::remove` for it.
- **Gate:** keep the step-3 and step-4 gates green; add the §14 step-5 security suite as the *first*
  tests written (traversal, absolute paths, drive prefixes, `~`, symlink leaf on write, VCS internals,
  credential filenames, credential-shaped content, binary, oversize) and the SSE replay test
  (subscribe, drop after event N, resume with `Last-Event-ID`, no gap; overflow → `dropped`).
