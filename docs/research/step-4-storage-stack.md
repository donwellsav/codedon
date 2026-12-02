# Step 4 stack research — `codedon-storage`, `codedon-config`, secrets, backups

*Research record. Written 2026-12-02. Scope: the component stack for **scaffold step 4**
(`codedon-storage`: SQLite schema, migrations, write-behind, single-writer lease, crash-draft journal)
and the adjacent config/secrets/backup decisions of
[`../rebuild-core-architecture.md`](../rebuild-core-architecture.md) §8, §14 step 4 — with §2.4 (crash
semantics), §3.3 (`codedon-storage` / `codedon-config` responsibilities) and §12 (dependency and licence
policy) as the requirements.*

**This document changes no application code.** It is a decision input: recommendation, exact Cargo
features, exact pragmas, measured numbers, risks, and a numbered list of proposed edits to
`rebuild-core-architecture.md` (proposed, **not applied** — that document is the governing record and an
edit to it is a separate deliberate act).

It continues the numbering of [`step-3-engine-stack.md`](step-3-engine-stack.md): that record covered
step 3 and the **storage surface** it already had to fix (`rusqlite 0.43.0` bundled, WAL, hand-rolled
migrations, no mmap draft journal). This record is the deeper pass over that surface plus the
config/secrets/backup pieces step 4 owns, and it supersedes the step-3 storage findings where they
disagree (the differences are named in §14).

Evidence tags are the architecture document's own, so this record reads under the same rules:
`[VERIFIED]` = checked against published metadata or a source file, and the check is named;
`[MEASURED]` = a number produced by a command on this machine, quoted with the command;
`[PAIR]` = read from a source document, cited; `[INFERENCE]` = engineering judgement;
`[PLANNED]` = decided but not yet true of any code; `[UNVERIFIED]` = assumed and **must be discharged** at
the named step.

**Reference convention.** An unqualified `§n.m` means `docs/rebuild-core-architecture.md`. References that
mean *this* document say "this §n.m".

---

## 0. The stack in one page

| layer | chosen | version (2026-12-02) | licence | why in one line |
| --- | --- | --- | --- | --- |
| SQLite wrapper | **`rusqlite`** | `=0.43.0` (bundled) | MIT (SQLite public domain) | one file, one writer, FTS5/JSON/RTREE/STAT4 compiled in from the amalgamation; identical on Windows and macOS |
| SQLite engine | bundled **3.54.1** via `libsqlite3-sys` 0.40.0 | 2026-11-11 | MIT | `sqlite_version()` measured `3.54.1`; current as of 2026-12-02 and carries the WAL-reset fix |
| migrations | **hand-rolled** runner (`PRAGMA user_version` + `schema_migrations` + SHA-256) | — | — | we need content checksums, refuse-newer, pre-migration snapshot, per-migration fixture tests — ~200 lines we can read |
| migration checksum | **`sha2`** + **`hex`** | `=0.11.3` / `=0.4.3` | MIT OR Apache-2.0 | SHA-256 of the normalised migration bytes, recorded per row |
| write-behind | **std writer thread + `tokio::sync::mpsc` (bounded 1024) + `oneshot` acks** | tokio `=1.54.1` (already in tree) | MIT | batches commit 31× faster than autocommit [MEASURED]; **zero new channel/crate dependencies** |
| single-writer lease | engine process + `fs4` lock (step 3) + exactly one `Connection` | `fs4 = 1.1.1` | MIT OR Apache-2.0 | no cross-process writer by construction; no pool, no async SQL driver |
| read connections | 4 read-only `rusqlite::Connection`s + `query_only=ON`, behind `spawn_blocking` + `Semaphore(4)` | — | — | WAL gives concurrent readers; readers can never write |
| crash-draft journal | **`atomic-write-file`** + **`crc32fast`**, hand-rolled `CDR2` format | `=0.3.1` / `=1.5.6` | BSD-3-Clause / MIT OR Apache-2.0 | temp→fsync→rename, 64 KiB draft writes p50 **2.3 ms** [MEASURED]; no mmap, no unsafe |
| JSONC parsing | **`jsonc-parser`** (`serde`, `cst`) | `=0.34.0` | MIT | parses JSONC **and** preserves comments for settings writes via its CST; its defaults are JSON5-loose, so the policy is ours |
| settings schema | **`schemars`** | `=1.2.3` | MIT | schema generated from the typed settings model; exported to `contract/` as a CI drift gate |
| schema validation | **`jsonschema`** | `=0.64.1`, `default-features = false` | MIT | reports **every** bad key with a JSON Pointer at once [MEASURED: 7 errors from one file]; default features would pull reqwest+rustls — disabled |
| keymap model | **`keyboard-types`** (`serde`) | `=0.8.3` | MIT OR Apache-2.0 | W3C `KeyboardEvent.code` enum, so the webview's key names validate instead of being free strings |
| secrets | **`keyring-core` + per-OS store crates** | `=1.1.0` / `windows-native-keyring-store 1.1.0` / `apple-native-keyring-store 1.0.3` | MIT OR Apache-2.0 | Credential Manager / Keychain, no Linux DBus stores compiled into a Windows/macOS product; mock store for tests |
| backups/export | **`VACUUM INTO`** (single SQL statement) | SQLite 3.54.1 | — | produced a `delete`-journal, vacuumed, sidecar-free snapshot that opened read-only with `?immutable=1` and passed `integrity_check` [MEASURED] |
| watch/reload | **none in step 4** — reuse the step-5 `notify` watcher; swap `Arc<Settings>` through `tokio::sync::watch` | — | — | one watcher in the product, not two; `tokio::sync` is already in the tree |

**Three findings that change decisions rather than confirm them:**

1. **`keyring` 4.2.0 is now a facade, and it is the wrong dependency for this product.**
   The crates.io metadata and README show `keyring 4.2.0` = `keyring-core` + *all* platform store crates,
   whose default `v1` feature enables `apple-native-keyring-store`, `windows-native-keyring-store`
   **and** `zbus-secret-service-keyring-store` (the Linux store). A Windows/macOS product that takes
   `keyring` gets the Linux DBus stack in its feature graph and has its store choice hidden behind a
   convention. Depend on `keyring-core` and exactly the two target-specific stores instead (§9).
2. **JSONC is not a crate, it is a policy — and `jsonc-parser` 0.34's defaults are JSON5.**
   `ParseOptions::default()` enables comments, trailing commas, **missing commas**, unquoted keys, single
   quotes, hex numbers, unary plus, non-finite numbers and extended escapes [VERIFIED source,
   `jsonc-parser-0.34.0/src/parse_to_ast.rs`]. It also **rejects a UTF-8 BOM** and silently last-wins
   duplicate keys [MEASURED]. So step 4 must ship an explicit `ParseOptions`, a BOM strip, and a
   duplicate-key check; and because the crate has a `cst` feature that preserves comments on edit, the
   settings UI can write user files without destroying them (§8).
3. **`VACUUM INTO`, not the SQLite backup API, is the snapshot primitive for step 4.**
   Measured: the backup API works (`Backup::new(...).run_to_completion(...)`) but its snapshot inherits
   `journal_mode=wal`, so verifying it read-only needs `-wal`/`-shm` handling or `?immutable=1`;
   `VACUUM INTO` produced a `journal_mode=delete`, vacuumed, sidecar-free file that opened read-only with
   `?immutable=1` and passed `integrity_check` in **7 ms** [MEASURED]. One statement, no separate feature
   required for snapshots, and the file is exactly what a user can archive (§10).

---

## 1. Method

1. Read §2.4, §3.3, §8.1–§8.7, §12, §13 (S1–S4), §14 step 4, §15 R10 of
   `../rebuild-core-architecture.md`, and `../research/step-3-engine-stack.md` §8 (the storage surface
   already fixed there). Read `docs/scaffold-step1-evidence.md` (licence allow-list rules) and
   `docs/scaffold-step2-evidence.md` (what a step record looks like) and the repository `deny.toml`.
2. Queried the **crates.io API** on 2026-12-02 for each candidate: latest stable version, publication
   date, SPDX licence, `rust_version`, features, dependency ranges, recent download count
   (`/api/v1/crates/<name>`, `/<name>/<version>`, `/<name>/<version>/dependencies`). Every version in §2
   is a transcript of those calls.
3. Read primary sources where the decision hinges on behaviour: `rusqlite` release notes for
   0.40.0–0.43.0, `libsqlite3-sys` `build.rs` (bundled compile flags), `atomic-write-file` 0.3.1 source
   (`imp/generic.rs` and `imp/unix/mod.rs` — what "atomic" means on Windows vs Unix), `keyring-core`
   1.1.0 source (`mock`, `error`, `api`), `windows-native-keyring-store` source (Credential Manager
   limits and mapping), `jsonc-parser` 0.34 API (`ParseOptions`, `parse_to_ast`, `cst`), `refinery`
   README (checksums/divergent/missing), `rusqlite_migration` changelog and README (user_version only),
   `jsonschema` 0.64.1 feature list (default features include HTTP resolution + TLS!), SQLite
   `news.html` (release history and the WAL-reset bug fix), and `atomic-write-file`'s documented crash
   tests.
4. **Wrote four probes and measured them** (this Windows host, `cargo 1.99.0`, release profile with
   default LTO off unless stated; commands and raw outputs in §12):
   - SQLite surface (39 assertions): version/compile options, pragma readbacks, FK enforcement, FTS5,
     JSON1, user_version + DDL transactionality, SHA-256 checksum, backup API, `VACUUM INTO`,
     `integrity_check`, `wal_checkpoint(TRUNCATE)`, read-only readers, write-behind thread, batched vs
     autocommit cost, Tier-0 `synchronous=FULL` latency, draft-journal write latency and corruption
     detection.
   - Config (19-document parse matrix across `jsonc-parser`/`json5`/`serde_json5`/`serde_json`, CST edit,
     `schemars` schema generation, `jsonschema` multi-error output, `serde_path_to_error`,
     `serde_ignored`).
   - Secrets (`keyring-core` mock store incl. injected errors; **real Windows Credential Manager**
     set/get/delete/absent-read and persistence attribute; error taxonomy).
   - Dependency closures (package counts, release build time, binary size, licence audit against
     `deny.toml`'s allow-list) for a step-3 baseline and the step-4 addition, and for the minimal vs
     chosen config closures.
5. Did not inspect `../scraplibrary` again except where the architecture document already cites it; this
   pass is about current components, not the previous implementation.

Host: Windows 11 (NT 10.0.26200), `cargo 1.99.0 (5f94df478 2026-08-27)`, `rustc 1.99.0 (b940084d7
2026-09-28)`, fresh `target/` directories with a warm registry cache. Build-time numbers are comparable
to each other, not to a cold CI cache.

**Not measured:** macOS (no Mac in this session) — fullfsync cost, APFS rename/fsync behaviour and the
Apple keychain backend are `[UNVERIFIED — step 4 CI on macos-14]`. Linux is out of scope for the shipped
product and only appears in rejections.

---

## 2. Version table (crates.io API, fetched 2026-12-02)

### 2.1 Chosen

| crate | latest stable | published | licence | MSRV | role |
| --- | --- | --- | --- | --- | --- |
| `rusqlite` | **0.43.0** | 2026-11-15 | MIT | 1.89.0 | SQLite wrapper (SQLite itself: public domain) |
| `libsqlite3-sys` (transitive) | **0.40.0** | 2026-11-11 | MIT | 1.88.0 | bundles **SQLite 3.54.1** (measured `sqlite_version()` = `3.54.1`) |
| `sha2` | **0.11.3** | 2026-11-30 | MIT OR Apache-2.0 | 1.88.0 | migration-file checksums |
| `hex` | **0.4.3** | 2021-03-03 | MIT OR Apache-2.0 | — | checksum encoding in `schema_migrations` |
| `crc32fast` | **1.5.6** | 2026-11-24 | MIT OR Apache-2.0 | 1.63.0 | draft-journal payload checksum |
| `atomic-write-file` | **0.3.1** | 2026-08-11 | **BSD-3-Clause** | 1.85.0 | draft/settings/engine.json atomic replace |
| `jsonc-parser` | **0.34.0** | 2026-09-27 | MIT | — | JSONC parse + comment-preserving CST |
| `schemars` | **1.2.3** | 2026-10-12 | MIT | 1.74.0 | settings JSON Schema from the Rust model |
| `jsonschema` | **0.64.1** | **2026-12-02** | MIT | 1.85.0 | settings validation, all errors with paths |
| `keyboard-types` | **0.8.3** | 2025-10-02 | MIT OR Apache-2.0 | 1.61.0 | DOM `KeyboardEvent.code` enum for keymaps |
| `keyring-core` | **1.1.0** | 2026-11-20 | MIT OR Apache-2.0 | 1.85.0 | secret-store API + in-memory mock store |
| `windows-native-keyring-store` | **1.1.0** | 2026-05-24 | MIT OR Apache-2.0 | 1.88.0 | Windows Credential Manager backend (cfg windows) |
| `apple-native-keyring-store` | **1.0.3** | 2026-11-22 | MIT OR Apache-2.0 | 1.85.0 | macOS Keychain backend (cfg macos) |
| `zeroize` (already step 3) | 1.9.2 | 2026-11-17 | Apache-2.0 OR MIT | 1.85.0 | secret buffer wipe |
| `tokio` (already step 3) | 1.54.1 | 2026-10-21 | MIT | 1.85.0 | bounded batch channel + `oneshot` acks |
| `fs4` (already step 3) | 1.1.1 | 2026-12-02 | MIT OR Apache-2.0 | 1.75.0 | the process-wide single-writer lease (`engine.lock`) |
| `tempfile` (dev-only) | 3.27.0 | 2026-03-11 | MIT OR Apache-2.0 | 1.63.0 | fixtures |
| `cargo-deny` (dev tool, already pinned) | 0.22.2 | — | — | — | licence/ban/source/advisory gate |

### 2.2 Evaluated and rejected (or deferred)

| crate | latest stable | published | licence | verdict |
| --- | --- | --- | --- | --- |
| `sqlx` | 0.9.1 | 2026-11-18 | MIT OR Apache-2.0 | **reject.** Async pool owns writer identity; `query!` needs `DATABASE_URL`/`.sqlx` offline cache at build time; MSRV 1.94 for machinery we do not use. Its new `sqlite-bundled` feature removes the packaging objection but not the control objection. |
| `libsql` | 0.10.0 | 2026-10-13 | MIT | **reject.** Remote/replication/hrana-centric; a second SQLite lineage whose FTS5 compatibility we would have to re-verify per release. |
| `redb` | 5.0.0 | 2026-11-18 | MIT OR Apache-2.0 | **reject for now, keep on the watch list.** Excellent pure-Rust ACID KV, no C toolchain — but no SQL/FTS5, so the product would ship two storage engines. Reconsider for a future append-only event store if SQLite write amplification becomes measurable. |
| `sled` | 0.34.7 | **2021-09-12** | MIT/Apache-2.0 | **reject.** No release in five years; a beta engine is not where user data lives. |
| `heed` | 0.23.1 | 2026-10-26 | MIT | **reject for now.** LMDB binding: no SQL/FTS5, C dependency, second engine. Same class as `redb`. |
| `turso` (ex-limbo) | 0.8.4 | 2026-11-20 | MIT | **watch list.** From-scratch SQLite rewrite; FTS5/WAL/crash semantics are exactly what a 0.x rewrite is still earning. Re-evaluate at 1.0 against the code-index goldens. |
| `rusqlite_migration` | 2.9.0 | 2026-11-23 | **Apache-2.0** | **reject as the runner** (see §4). It is clean and well-tested, but it tracks state **only** in `PRAGMA user_version` and has no content checksum, so an edited already-applied migration is undetectable — the one failure mode §8.2 requires us to catch. |
| `refinery` | 0.10.0 | 2026-10-02 | MIT | **reject as the runner** (see §4). It *does* record checksums and detects divergent/missing migrations [PAIR refinery README], and runs each migration in a transaction by default — but it brings `refinery-core`/`refinery-macros` + its own `refinery_schema_history` table and a version-numbering model (i32, contiguous/non-contiguous prefixes, no down migrations) we would then have to explain around our own `VACUUM INTO`/refuse-newer rules. ~200 lines of runner is cheaper to own than to configure. |
| `tokio-rusqlite` | 0.10.0 | 2026-11-20 | MIT | **not now.** A connection thread is close to what we need, but it has no batch deadlines, no Tier-0 `synchronous=FULL` switch, no health state; those are the design, not wrappers. |
| `deadpool-sqlite` / `r2d2_sqlite` | 0.15.0 / 0.38.0 | 2026-12-02 / 2026-11-30 | MIT OR Apache-2.0 / MIT | **not now.** Pools imply `Mutex<Connection>` graphs and choose "which thread writes" implicitly; the architecture's single-writer lease is the opposite. |
| `flume` | 0.12.0 | 2025-12-08 | Apache-2.0/MIT | **reject.** Sync+async MPMC is nice, but we need one consumer and already have tokio; adds `spin`/`fastrand`. |
| `crossbeam-channel` | 0.5.17 | 2026-09-05 | MIT OR Apache-2.0 | **reject.** Mature, but no async send: a blocking `send` from the engine's runtime is the failure mode we are avoiding. |
| `kanal` | 0.1.1 | 2025-03-23 | MIT | **reject.** 0.1.x, single maintainer, last release 2025-03. |
| `async-channel` / `thingbuf` | 2.5.0 / 0.1.6 | 2025-07-06 / 2024-04-18 | Apache-2.0 OR MIT / MIT | **reject.** Neither beats `tokio::sync::mpsc` for one-consumer batching. |
| `json5` | 1.3.8 | 2026-11-21 | MIT | **reject for settings.** Accepts JSON5, but `serde_json::Value` round-trip loses comments and there is no CST; also rejects nothing we need to reject. |
| `serde_json5` | 0.2.1 | 2025-02-28 | Apache-2.0 AND ISC | **reject.** Pest-based, parse-only, no comment preservation; error messages are position-only. |
| `json_comments` | 0.2.2 | 2023-11-03 | Apache-2.0 | **reject.** Preprocessor approach: strips comments, then `serde_json` parses; comments are lost and duplicates/BOM are still `serde_json`'s problem. |
| `config` | 0.15.27 | 2026-09-30 | MIT OR Apache-2.0 | **reject.** Layered formats (toml/yaml/env) we do not want, no JSONC/CST, no provenance map. |
| `figment` | 0.10.19 | 2024-05-17 | MIT OR Apache-2.0 | **reject.** Stale; same mismatch as `config`. |
| `confique` | 0.5.0 | 2026-11-22 | MIT OR Apache-2.0 | **reject.** Typed env/file layering is clean, but no JSONC/CST and no per-key provenance. |
| `arc-swap` | 1.9.5 | 2026-11-09 | MIT OR Apache-2.0 | **not needed.** `tokio::sync::watch<Arc<ResolvedSettings>>` gives the same atomic swap with zero new crates. |
| `keyring` | **4.2.0** | 2026-08-29 | MIT OR Apache-2.0 | **reject as the dependency** (see §0/§9): facade over `keyring-core` + *all* stores; default `v1` enables the Linux zbus store too. Use the core + two platform stores. |
| `secret-service` / `dbus-secret-service` | 6.0.0 / 4.2.0 | 2026-11-22 / 2026-11-19 | MIT OR Apache-2.0 | **reject.** Linux DBus keyring; not a shipped platform. |
| `age` | 0.13.0 | 2026-12-01 | MIT OR Apache-2.0 | **defer to phase 2.** Candidate for an explicit opt-in encrypted-file secret mode if the S3 falsifier fires; not needed for step 4 (no plaintext fallback is the rule). |
| `secrecy` | 0.10.3 | 2024-10-09 | Apache-2.0 OR MIT | **reject.** Stale; a 40-line `SecretString` over the existing `zeroize` is testable and has no redaction surprises. |
| `memmap2` | 0.9.12 | 2026-10-21 | MIT OR Apache-2.0 | **reject for the draft journal** (needs `unsafe`; buys nothing for kilobyte files). Step-3 E11 already decided this; §7 gives the replacement format. |
| `notify` | 9.0.0 | 2026-11-21 | **CC0-1.0** | **not a step-4 dependency.** The step-5 watcher crate. Note: `notify` also pulls `xxhash-rust` (**BSL-1.0**), and neither licence id is in `deny.toml`'s allow-list yet — architecture §12 policy allows CC0/BSL-1.0, and step-1 evidence already logs the allow-list gap as owned by the step that needs it. Step 4 must not adopt a watcher; step 5 adds those two ids deliberately. |
| `crokey` | 1.5.1 | 2026-10-17 | MIT | **reject.** Crossterm key notation for terminals, not DOM `KeyboardEvent.code`. |
| `jsonschema` default features | — | — | — | **trap.** `default = [resolve-http, resolve-file, tls-aws-lc-rs, idna]` pulls `reqwest`+`rustls`+`aws-lc-rs` into a local settings validator. `default-features = false` is mandatory and was verified to remove them (no `reqwest`/`rustls` in the measured config tree). |

### 2.3 What is *not* a version question

- `bundled` compiles the SQLite amalgamation, so the runtime SQLite version is `libsqlite3-sys`'s, not the
  OS's. A system-SQLite link (pkg-config / `cc` against a distro library) is rejected: macOS's system
  SQLite version varies by OS release, Windows has no system SQLite at all, and FTS5/JSON/RTREE presence
  would become a platform fact we do not control. `[INFERENCE, reinforced by MEASURED compile options]`
- `rusqlite` releases are 0.x semver; the adapter boundary in `codedon-storage` (see §4/§6) is what keeps
  a future 0.44 a one-file change.

---

## 3. The SQLite crate: `rusqlite` 0.43.0 with `bundled`

### 3.1 Decision

**`rusqlite = { version = "=0.43.0", features = ["bundled", "backup"] }`.** The architecture's §8.2
choice (SQLite, bundled) is correct and stays. What changed is the version, the evidence for the bundled
feature set, and the update policy.

### 3.2 Evidence

- **Bundled SQLite is 3.54.1, and that is current.** `libsqlite3-sys` 0.40.0's `build.rs` is the
  amalgamation build; `rusqlite::version()` returned **`3.54.1`** (`3054001`) and
  `sqlite_version_number` is `3054001` [MEASURED]. sqlite.org's release history puts 3.54.1 at
  **2026-10-16** and it is the newest release as of 2026-12-02 [VERIFIED sqlite.org/news.html]. The 3.54.1
  patch note names a heap-overflow fix (32-bit builds) and 3.54.0 dropped pre-Vista Windows support —
  irrelevant for `windows-2025`/`macos-14`.
- **The bundled compile flags are the ones we need, verified from source *and* runtime.**
  `libsqlite3-sys-0.40.0/build.rs` sets `-DSQLITE_ENABLE_FTS5`, `-DSQLITE_ENABLE_FTS3`,
  `-DSQLITE_ENABLE_FTS3_PARENTHESIS`, `-DSQLITE_ENABLE_JSON1`, `-DSQLITE_ENABLE_RTREE`,
  `-DSQLITE_ENABLE_STAT4`, `-DSQLITE_ENABLE_COLUMN_METADATA`, `-DSQLITE_ENABLE_DBSTAT_VTAB`,
  `-DSQLITE_ENABLE_API_ARMOR`, `-DSQLITE_ENABLE_LOAD_EXTENSION=1` [VERIFIED source]. The runtime list
  reports `ENABLE_FTS5`, `ENABLE_FTS3`, `ENABLE_FTS3_PARENTHESIS`, `ENABLE_RTREE`, `ENABLE_STAT4`,
  `ENABLE_COLUMN_METADATA`, `ENABLE_DBSTAT_VTAB`, `ENABLE_API_ARMOR`, `ENABLE_LOAD_EXTENSION`,
  `DEFAULT_FOREIGN_KEYS`, `USE_URI`, `THREADSAFE` — **but not `ENABLE_JSON1`**, although `json_extract`
  and `json_object` work (`json_extract('{"a":1,"b":[2,3]}','$.b[1]') = 3`) [MEASURED]. JSON is built
  into SQLite since 3.38 and the `ENABLE_JSON1` define is a no-op; **the step-4 gate must assert the
  JSON *functions*, not the compile option** (step-3 E13 asserted only FTS5, which is correct).
- **Crash safety is the product's best-tested dependency, and the step-4 gate tests it.**
  `TerminateProcess`/`kill -9` then reopen is a step-4 gate; SQLite's WAL/rollback recovery is what makes
  the write-behind design's "committed means committed" claim true.
- **Licence-clean:** rusqlite MIT, SQLite public domain. `cargo deny` needs no change for it.
- **Maintenance is real but fast-moving.** 0.40.0 (2026-05-26), 0.41.0 (2026-10-24), 0.41.1 (2026-10-28),
  0.42.0 (2026-11-11), 0.43.0 (2026-11-15) [VERIFIED GitHub releases]. 0.41.0 was a breaking release
  (edition 2024, `Statement::column_names` iterator, MSRV lowered to 1.88); 0.43.0 fixed three
  use-after-free bugs (changeset, column metadata, filter) and now rejects empty/comment-only SQL. The
  package has **2 owners** and the bundled-SQLite bumps ride the same releases as the API changes — so
  "just update rusqlite" is a scheduled, reviewed act, not a background chore (§13 R-S1).
- **Windows/macOS parity is the reason for `bundled`:** the DB file format, FTS5 tokenizer behaviour,
  JSON functions and WAL semantics come from one compiled engine, so a bug cannot be "only on the Mac
  because the OS library was older".

### 3.3 Costs, stated

- `bundled` needs a C compiler (MSVC on Windows, clang on macOS) — both CI images have one; first build
  compiles the amalgamation (step-3 measured **+14 crates, +9.6 s first build, ≈+1.68 MB stripped
  binary** on this host). The amalgamation is a dependency, rebuilt only when the crate graph changes.
- Endpoint protection may scan the amalgamation on first build (one-time, local).
- `backup` feature: kept because §10's restore-in-place path (`Backup::restore`) and the gate's backup
  test use it; it adds no crates. If restore is implemented as a file swap only, drop the feature and the
  test.

### 3.4 Update policy (new, and testable)

1. Pin exactly in `[workspace.dependencies]`; every release is a reviewed `cargo update --precise`.
2. `codedond doctor` prints `sqlite_version()` and the `libsqlite3-sys` version [PLANNED, step 4].
3. A monthly (or advisory-triggered) check: sqlite.org release log vs the bundled version; the falsifier
   is "a SQLite security fix exists and the pinned engine lacks it".
4. Never ship a bundled SQLite older than the last **WAL-reset** fix (3.51.3/3.53.0): SQLite's own news
   calls the WAL-reset bug a 15-year corruption bug fixed in 3.53.0; a two-OS product writing user data
   must not ship a pre-fix engine [VERIFIED sqlite.org/news.html].

---

## 4. Migrations: hand-rolled runner, with checksums — S1 stands, the reason changes

### 4.1 Decision

**Hand-rolled forward-only runner in `codedon-storage`** (architecture S1). Not `rusqlite_migration`,
not `refinery`, not `sqlx migrate`. ~200 lines including tests, embedding the SQL with `include_str!`.

### 4.2 Why — the requirement that no crate satisfies as-is

§8.2's migration rules are: forward-only; one transaction per migration; a failed migration rolls back and
the engine refuses to start; **refuse a DB whose `user_version` is newer**; **refuse if an
already-applied migration file changed**; snapshot with `VACUUM INTO` before applying; one fixture test
per migration.

| candidate | content checksums | refuse-newer | per-migration tx | own schema table | cost |
| --- | --- | --- | --- | --- | --- |
| hand-rolled | yes (SHA-256 recorded per row) | yes (`user_version` + `schema_migrations` max) | yes (`BEGIN IMMEDIATE` per file) | `schema_migrations` we define | ~200 lines |
| `rusqlite_migration` 2.9.0 | **no** — state is `PRAGMA user_version` only [PAIR README "Limits"]; `Migrations::validate()` validates the *list*, not applied content | no (its own error only when it detects foreign user_version change) | yes | none (user_version only) | 1 crate, 0 extra deps |
| `refinery` 0.10.0 | yes (`refinery_schema_history` version+name+checksum; `abort_divergent`/`abort_missing`) [PAIR README] | via divergence detection, not "newer binary" semantics | yes, per migration by default; `set_grouped` for all-in-one | `refinery_schema_history` | `refinery-core`+`refinery-macros` (+`config`, `toml` via the `rusqlite` feature) |
| `sqlx migrate` | yes | no | configurable | `_sqlx_migrations` | rejected with sqlx (§2.2) |

`rusqlite_migration` therefore **cannot** satisfy the "edited applied migration refuses to start" rule —
the exact failure mode hand-rolling must not silently allow. `refinery` can, but then we own two
migration models (its version-numbering and table) plus its config feature, and we still add
`VACUUM INTO`/refuse-newer/foreign-key-check around it. The honest statement for the architecture is:
**the licence objection is gone; the reason is control, checksums, the pre-migration snapshot, and a
fixture per migration.**

### 4.3 Exact design

```
crates/storage/migrations/0001_init.sql, 0002_… .sql      # embedded via include_str!
schema_migrations(
  version     INTEGER PRIMARY KEY,
  name        TEXT NOT NULL,
  checksum    TEXT NOT NULL,          -- sha256 hex of normalised bytes
  applied_at  INTEGER NOT NULL,       -- unix ms
  duration_ms INTEGER NOT NULL,
  binary      TEXT NOT NULL           -- engine version that applied it
)
PRAGMA user_version = max(version)    -- mirror for cheap external checks and doctor
```

Runner steps (in the writer thread, before the engine serves):

1. Open the DB with `flags = READWRITE | CREATE | URI`, `busy_timeout=5000`, `journal_mode=WAL`
   (verify it returned `wal`), `foreign_keys=ON` (§5).
2. Read `user_version` **and** `max(schema_migrations.version)`. If either exceeds the binary's
   `MIGRATIONS.last().version` → error `db_from_newer_version`, exit 1, no writes.
3. Verify every applied row's checksum against the embedded files → mismatch is
   `db_migration_modified`, exit 1. A row with no matching embedded migration is also a refusal (file
   removed).
4. If there are pending migrations: `VACUUM INTO <data-dir>/backups/pre-v<from>-to-v<to>-<utc>.db`,
   verify the snapshot opens read-only (`?immutable=1`) and passes `PRAGMA quick_check`, then enforce
   retention (keep the newest 2 pre-migration snapshots; delete older ones by filename timestamp).
5. For each pending migration, in one `BEGIN IMMEDIATE` transaction: `PRAGMA defer_foreign_keys=ON`
   (FK enforcement is deferred to commit; `PRAGMA foreign_keys` itself is a **no-op inside a
   transaction** — set connection-level FK at open), execute the file's statements, insert the
   `schema_migrations` row, `PRAGMA user_version = version`, `PRAGMA foreign_key_check` (must return no
   rows), `COMMIT`. Any error → `ROLLBACK` → `db_migration_failed{version,name,sqlite_error}`, exit 1.
   **Never continue to the next migration after a failure.**
6. A successful start logs `migration_applied` to `audit_log` for each step and keeps
   `user_version`/`schema_migrations` consistent.

**Checksum normalisation is a cross-platform trap.** CI runs both Windows and macOS; if `.gitattributes`
or a tool check-out flips CRLF, a naive byte hash makes a database opened on the other OS report
`db_migration_modified` — the false positive that would look like corruption. Fix: `*.sql text eol=lf` in
`.gitattributes` **and** hash `sql.replace("\r\n", "\n")`; add a test that hashes the same migration with
CRLF and LF input and asserts equality. `[MEASURED: sha2 over a 38-byte SQL file → 64-hex digest;
migration checksum `abc467cb…bee15a8`]`

**Downgrade refusal:** the product never migrates down (forward-only, §8.2). A newer DB is a refusal, not
a downgrade path; `codedond doctor` names the required engine version from `schema_migrations.binary` and
`user_version`.

### 4.4 Test strategy (each is a step-4 gate test)

1. Fresh DB → all migrations apply, `user_version = max`, `journal_mode = wal`, rows exist, second open
   is a no-op.
2. **Modified applied migration** → checksum mismatch, `db_migration_modified`, no writes.
3. **Newer DB** (fixture with `user_version = max+1`) → `db_from_newer_version`, exit 1.
4. **Fixture from the previous release**: a checked-in `tests/fixtures/vN-1.db` (small, generated by a
   `--make-fixture` helper at release time, checked in because it must not be produced by the code under
   test) opens, migrates, and asserts expected rows + `user_version`.
5. **Failed migration**: a test-only migration whose second statement is invalid → whole file rolls back,
   `user_version` unchanged, engine refuses to start; DB reopens cleanly afterwards.
6. **Snapshot before migration**: `backups/pre-*.db` exists, opens read-only immutable, `quick_check=ok`,
   retention keeps 2.
7. **CRLF/LF checksum stability** (above).
8. **User_version + DDL transactionality** [MEASURED: inside a tx `user_version` reads the new value; on
   rollback it returns to the old value, and the DDL/DML are gone; on commit both persist] — this is the
   mechanism the runner relies on, so it is asserted rather than assumed.
9. **No half-migrated DB** by construction: each migration commits with its row and its `user_version`
   together.

---

## 5. Pragmas — exact set, order, and what the measurements say

### 5.1 Writer connection, in this order

```sql
-- open with: SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE | SQLITE_OPEN_URI (no NO_MUTEX; rusqlite owns the handle)
PRAGMA busy_timeout      = 5000;      -- before any other statement: open-time locks must wait, not fail
PRAGMA journal_mode      = WAL;       -- MUST verify the returned row == "wal" (never assume)
PRAGMA synchronous       = NORMAL;    -- per-batch raise to FULL for Tier-0, then restore (§6)
PRAGMA foreign_keys      = ON;        -- per connection; no-op inside a transaction, so set here
PRAGMA wal_autocheckpoint = 1000;     -- pages; ~4 MiB at 4 KiB pages
PRAGMA journal_size_limit = 16777216; -- 16 MiB cap on the WAL after checkpoint
PRAGMA temp_store        = MEMORY;    -- temp structures never touch disk with user data
PRAGMA cache_size        = -16000;    -- 16 MiB page cache (negative = KiB)
PRAGMA mmap_size         = 0;         -- explicit: NO mmap (step-3 E11 rationale, restated in §7)
PRAGMA trusted_schema    = OFF;       -- no schema-defined functions/views can escalate
PRAGMA defensive         = ON;        -- reject shadow-table writes etc. (write-only pragma, see 5.3)
-- macOS only (cfg target_os = "macos"):
PRAGMA fullfsync         = ON;        -- F_FULLFSYNC; on Windows it is a stored no-op (do not set it there)
```

Close sequence: flush pending batches → `PRAGMA wal_checkpoint(TRUNCATE)` → `PRAGMA optimize` →
write the clean-shutdown marker → drop connection → release the `fs4` lock (last, step 3).

Reader connections (4, created after the writer, owned by the read pool):

```sql
PRAGMA query_only = ON;               -- belt, over SQLITE_OPEN_READ_ONLY braces
PRAGMA unknown-but-harmless: busy_timeout = 5000;  -- readers can hit checkpoints
```

### 5.2 Measured readbacks [MEASURED 2026-12-02, this host]

| pragma | readback | note |
| --- | --- | --- |
| `journal_mode` (before/after set) | `delete` → `wal`; still `wal` after close+reopen | default was `delete` |
| `synchronous` | `1` (NORMAL) | |
| `foreign_keys` | `1` | FK violation insert → `FOREIGN KEY constraint failed` (extended code 787) |
| `busy_timeout` | `5000` | |
| `wal_autocheckpoint` | `1000` | |
| `journal_size_limit` | `16777216` | |
| `temp_store` | `2` (MEMORY) | |
| `cache_size` | `-16000` | |
| `mmap_size` | `0` (default and after set) | bundled `DEFAULT_MMAP_SIZE=0` |
| `trusted_schema` | `0` | |
| `defensive` | **no rows returned** | write-only pragma; see 5.3 |
| `fullfsync` | `1` on Windows | accepted and stored; **meaningless outside macOS** — gate it with `cfg` |
| `page_size` / `auto_vacuum` | `4096` / `0` (none) | `DEFAULT_AUTOVACUUM` is compiled but off per-database |
| `wal_checkpoint(TRUNCATE)` | `(busy=0, log=0, checkpointed=0)`; `.db-wal` exists, length 0 | sidecar is removed only when the last connection closes |

### 5.3 Two nuances the architecture must record

- **`PRAGMA defensive=ON` cannot be verified by readback.** It returns no rows and `PRAGMA
  writable_schema=ON` was *accepted* under defensive mode in the probe [MEASURED]. So the gate must assert
  an *observable effect* (attempt a write to an FTS5 shadow table, or a `writable_schema` schema edit,
  and require the error), not a pragma value. Until that test exists, treat defensive as hardening with
  an `[UNVERIFIED — step 4 gate]` tag.
- **`fullfsync` is a macOS pragma.** Setting it on Windows returned `1` but Windows has no `F_FULLFSYNC`;
  set it under `cfg(target_os = "macos")` only, and measure its Tier-0 cost on `macos-14` (§13 R-S6).
- **`busy_timeout` first:** `journal_mode=WAL` changes the database header and can hit locks; a
  5,000 ms timeout before it turns a transient `SQLITE_BUSY` into a wait instead of a startup failure.
- **Non-local volumes:** resolve the data dir and detect the volume/filesystem **before** opening the DB
  or taking the lock (step-3 §8.9 order); refuse with `data_dir_not_local`. The `journal_mode` verify is
  the second net: a silent WAL→delete fallback on a network filesystem is a bug we must catch at startup,
  not tolerate. Add filesystem-type detection (NTFS/APFS/HFS+ expected) as a warning for exFAT/FAT32 data
  dirs, where atomic rename is not guaranteed [UNVERIFIED — step 4].

---

## 6. Write-behind and the single-writer lease

### 6.1 The shape (unchanged from §8.2/step-3, made concrete)

```
async side (engine)                      std thread (owns the one Connection)
────────────────────────                 ───────────────────────────────────────
mutations → dirty map (coalesce)  ──►  bounded tokio::sync::mpsc (1024)
  State      250 ms tick                 Batch { kind, ops, ack }
  Documents  500 ms tick                 BEGIN IMMEDIATE; apply; COMMIT
  Tier-0     immediate              ◄──  oneshot ack (Result<(), StorageError>)
reads (spawn_blocking + Semaphore(4)) ──► 4 read-only Connections (query_only=ON)
```

- **Coalescing lives on the async side**, not in the writer: the dirty map is keyed by row identity
  (`(table, primary key)`), last write wins, and the ticker drains it into one batch. This is what makes
  §8.2's "state 250 ms, documents 500 ms" true even when a key is written 40 times in the window; the
  writer thread then has no timers at all (`blocking_recv` loop only), which is the testable half.
- **Tier-0 is a kind, not a table list.** `agent_queue_items`, receipt seal, and `audit_log` rows are
  submitted as `Kind::Tier0`; the writer sets `PRAGMA synchronous=FULL` immediately before the batch
  transaction and restores `NORMAL` after, then acks. The caller awaits the ack before invoking any
  callback that could observe the DB (§8.2's opencode-storage rule).
- **`flush().await`** is a `Flush` command that drains the dirty map and is acked after the commit; it is
  honoured on window hide, app deactivate, quit, and before any engine call that could observe the DB.
- **Backpressure policy:** State/Documents use `try_send`; if the queue is full the batch stays in the
  dirty map and is retried on the next tick (the UI path never blocks). Tier-0 uses `send().await` with a
  2 s deadline → `storage_busy` error; Tier-0 is never dropped, because dropping it would break the
  product's durability claim. The dirty map itself is capped (10,000 keys) and forces a flush beyond it.
- **Failure policy:** a writer error marks `StorageState::Degraded(reason)`; all pending acks fail with a
  typed error, `/v1/health` reports it, and the engine stops accepting Tier-0 rather than pretending. The
  thread stays alive to serve `Flush`/`Close` (a retryable disk-full is not a reason to lose the process).
- **Shutdown:** stop accepting writes → drain the queue → `flush()` → `wal_checkpoint(TRUNCATE)` →
  `PRAGMA optimize` → clean-shutdown marker → join thread → release lock (last).
- **Reads never share the writer's `Connection`.** They go through `tokio::task::spawn_blocking` on 4
  read-only connections behind a `Semaphore(4)`; with WAL they run concurrently with the writer. No
  `Mutex<Connection>` anywhere.

### 6.2 Measured [MEASURED 2026-12-02, this host]

| measurement | result | why it matters |
| --- | --- | --- |
| write-behind design probe (`tokio::sync::mpsc` → std thread + `blocking_recv`, `oneshot` acks, 20 batches × 100 rows) | **2,000 rows in 16.2 ms** (~810 µs/batch), all acked, flush marker committed | the design works as written, with zero new channel crates |
| batched 5,000 upserts in one transaction vs autocommit | **4.70 ms vs 146.1 ms (31.1×)** | batching is the whole performance argument; per-row autocommit at 250 ms cadence would be hundreds of ms of WAL sync |
| Tier-0 `synchronous=FULL`, one committed row per call, n=200 | total 283 ms; **p50 1.20 ms, p95 2.14 ms, max 2.29 ms** | Tier-0 must stay narrow (queue items, receipt seal, audit): ~1–2 ms per row on this NTFS volume is fine for agent turns, not for keystrokes |
| `wal_checkpoint(TRUNCATE)` | `(0,0,0)`, `.db-wal` length 0 | checkpoint at close is cheap on an idle engine |

### 6.3 Why no crate for the queue

`flume`, `crossbeam-channel`, `kanal`, `async-channel`, `thingbuf` were all evaluated (§2.2) and all lose
to **the channel already in the tree**: `tokio::sync::mpsc` is bounded, async, and its
`Receiver::blocking_recv` is exactly the std-thread bridge this design needs (probe used it). Adding a
channel crate would add a second, differently-buggy queue and a licence row for no capability. The
falsifier is concrete: if the actor grows past ~600 lines or accumulates three concurrency bugs, revisit
`tokio-rusqlite`/`deadpool-sqlite` — not before.

---

## 7. Crash-draft journal (S4) — snapshot per buffer, `CDR2`

### 7.1 Decision

Keep S4, drop mmap (step-3 E11), and specify the format now: **one small file per buffer, written
temp→fsync→rename on an edit-idle debounce plus on hide/quit.** Not an append-only delta journal in v1;
the format is versioned so that can be added without a migration.

### 7.2 Format v1 (`CDR2`)

```
magic      "CDR2" | u16 version=1 | u16 flags
u32 header_len | header_crc32
header (UTF-8, length-prefixed): buffer_id, workspace_id, relative_path,
                                base_mtime_ns u64, base_size u64, saved_sha256_prefix (16 hex)
u32 text_len | u32 text_crc32 | text bytes (UTF-8, the typed text verbatim)
```

Path: `<data-dir>/drafts/<workspace-id>/<buffer-id>.draft`, where `buffer-id` is a stable id from
`codedon-model` (not a hash of the path, so a rename does not orphan a draft — the relative path in the
header is metadata, not identity).

- Two checksums (header + text) so a torn header is distinguishable from a torn payload; on any mismatch
  the **whole file is discarded**, never partially restored.
- Unknown `version` or flags → ignore the file and log `draft_ignored_unknown_format`; never prompt.
- Why not JSON: the payload is already UTF-8 text; a JSON envelope escapes it (~2× copy on the hot path)
  and turns a partial write into "invalid JSON" instead of "CRC mismatch". Why not bincode/postcard: the
  layout is 5 fields; a format crate would be a dependency for nothing.
- Why not an append-only delta journal in v1: typed text is bounded (editable files are capped at 1 MiB,
  §4.3 E4), a full snapshot is therefore bounded and cheap, and recovery is "verify one file" instead of
  "replay N records with torn-tail tolerance". The falsifier is measured: if a 1 MiB buffer's draft write
  p95 exceeds ~10 ms on macOS, move to deltas (§13 R-S11).

### 7.3 Write path, atomicity, and what "safe" means per OS

`atomic-write-file 0.3.1` source [VERIFIED source, `src/imp/generic.rs`, `src/imp/unix/mod.rs`]:

- **Unix (macOS):** temp file in the destination directory → `sync_all()` → `renameat()` → `fsync(dir)`.
  The directory fsync makes the rename durable; `sync_all` is `fsync`, **not** `F_FULLFSYNC`, so a
  process kill is safe and a power loss may lose the last draft write. That is acceptable and must be
  documented: the draft is a convenience, the file on disk is truth.
- **Windows:** temp file `create_new` in the destination directory → `sync_all()` (FlushFileBuffers) →
  `fs::rename` (MoveFileEx REPLACE_EXISTING). NTFS rename is atomic in the namespace; there is no
  directory-fsync equivalent in std, so rename *durability* is weaker than Unix — again, a lost rename
  means the old draft survives, which is safe.
- Temp files are random-named in the same directory and removed on drop/panic; a killed process can leave
  a `.tmp`-named sibling — the recovery scan ignores anything that is not `*.draft` and prunes stale
  temp siblings older than 24 h.

Debounce **500 ms** (architecture says "edit idle"; step-3 said 750 ms). Measured 64 KiB draft write
(temp+fsync+rename) is **p50 2.26 ms, p95 3.50 ms, max 4.78 ms** [MEASURED], so 500 ms is plenty of
headroom even with several buffers dirty; write only buffers whose text hash changed, and flush
immediately on hide/quit.

### 7.4 Recovery, cleanup, caps, privacy

- **Recovery scan** on engine start: list `drafts/**/*.draft`, verify magic/version/checksums, then for
  each: if `base_mtime_ns`/`base_size` still match the file → offer "restore unsaved changes"; if the file
  changed → offer a *conflict* view (draft vs disk) and never auto-apply; if the file is gone → offer
  "restore as untitled".
- **No false prompts (S4's falsifier).** Prompt only when the previous shutdown was unclean (clean
  shutdown marker absent, written by §6's close sequence) **or** the buffer was active when the draft was
  last written. A clean quit deletes drafts of cleanly-closed buffers and writes the marker; the gate
  test asserts "clean quit → no prompt".
- **Caps:** per-draft payload ≤ 4 MiB (covers the 1 MiB editable cap with UTF-8 expansion); beyond that,
  skip the journal, log `draft_skipped_oversize`, and never truncate silently. Total drafts directory
  ≤ 64 MiB; prune oldest by mtime at startup. Retention 14 days for drafts whose workspace no longer
  exists or whose buffer was never reopened.
- **Privacy:** drafts contain typed text, possibly secrets pasted by a user. Rules: same per-user data dir
  as the DB; `0600` on Unix / inherited per-user ACL on Windows; never in support bundles, crash dumps'
  file list, `doctor --json`, or logs (log buffer id only, never text); deleted on successful save, on
  discard, and on workspace removal.
- **Gate test (architecture §14 step 4):** spawn a child engine that writes a draft then is killed with
  `TerminateProcess`/`SIGKILL`; the parent reopens, recovers the exact text, and a clean-quit run produces
  no draft and no prompt. Plus corrupted-CRC discard, truncation discard, unknown-version ignore,
  oversize skip, prune.

---

## 8. Config: JSONC is a policy, the CST is the write path

### 8.1 Decision

`codedon-config` uses **`jsonc-parser 0.34.0` (`serde`, `cst`) + `schemars 1.2.3` + `jsonschema 0.64.1`
(`default-features = false`) + `keyboard-types 0.8.3` (`serde`)**. Layering and keymap resolution are
hand-rolled pure functions (§8.3). No watcher in step 4; no `config`/`figment`/`confique`.

### 8.2 The measured parse matrix [MEASURED 2026-12-02: 19 documents × 4–5 parsers]

Each cell is accept/reject; `jsonc_policy` is `jsonc-parser` with the **explicit** policy step 4 will
ship (`allow_comments`, `allow_trailing_commas`; everything else off).

| document | `jsonc` default | `jsonc` policy | `json5` | `serde_json5` | `serde_json` |
| --- | --- | --- | --- | --- | --- |
| plain JSON | ok | ok | ok | ok | ok |
| `//` comment | ok | ok | ok | ok | **err** |
| `/* */` comment | ok | ok | ok | ok | **err** |
| trailing comma | ok | ok | ok | ok | **err** |
| unquoted key | ok | **err** | ok | ok | err |
| single quotes | ok | **err** | ok | ok | err |
| hex number `0x10` | ok | **err** | ok | ok | err |
| `+Infinity` | ok | **err** | ok | **err** | err |
| `NaN` | ok | **err** | ok | ok | err |
| **UTF-8 BOM** | **err** | **err** | ok | ok | **err** |
| duplicate key | ok (last wins) | ok (last wins) | ok (last wins) | ok | ok |
| missing comma | ok | **err** | err | err | err |
| empty document | ok (`Ok(None)`) | ok (`Ok(None)`) | err | err | err |
| big u64 | ok | ok | ok | **err** | ok |

Consequences, all encoded in step 4:

1. **Ship an explicit `ParseOptions`.** `jsonc-parser`'s defaults are JSON5-loose; the architecture says
   "JSONC (comments and trailing commas tolerated)" — so allow exactly comments + trailing commas and
   reject the rest with a precise message. (Users who want JSON5 strictness get a clear error, not
   silent acceptance of `NaN` into a settings file.)
2. **Strip a UTF-8 BOM before parsing.** `jsonc-parser` rejects it; Windows editors add it. Strip in the
   reader, record `bom_stripped` in the load report; a UTF-16 BOM is a refusal (`settings_must_be_utf8`).
   A file that is empty or whitespace is "no settings" (`Ok(None)`), not an error — keep defaults and log
   `settings_empty`.
3. **Detect duplicate keys explicitly** via the AST (properties are a `Vec`, so duplicates are visible);
   report `settings_duplicate_key{key,first,second}` as a warning and keep the last value. `serde_json`
   and every parser silently last-win; a settings file with a duplicate is almost always a mistake.
4. **`jsonc-parser`'s `cst` feature is the reason it wins**: `CstRootNode::parse` + `object_value_or_set`
   + `append/set_value` produced an edit that **preserved the `// keep me` comment and formatting**
   [MEASURED output]. The settings UI writes through the CST, never by re-serialising the whole document.
5. **Validation is `jsonschema` for reporting, typed serde for truth.** One invalid document yielded
   **7 errors with JSON Pointer paths in one pass** (`/theme`, `/font_size`, `/editor/tab-size`,
   `/editor`, `/servers/rust`, `/`), where typed deserialisation stops at the first error. Pipeline:
   parse → schema-validate (collect all errors) → typed deserialise with `serde_path_to_error` (field
   path for the error envelope) → merge.

`jsonschema`'s **default features must stay off**: `default = [resolve-http, resolve-file, tls-aws-lc-rs,
idna]` would pull `reqwest`+`rustls`+`aws-lc-rs` into a local settings validator. Verified: with
`default-features = false` the measured config tree contains **no** `reqwest`/`rustls`/`aws-lc-rs`.

### 8.3 Layering, provenance, error policy

`ResolvedSettings` is a pure function:

```
compiled defaults  <  ~/.config…/settings.json (user)  <  <workspace>/.codedon/workspace.json  <  session overrides
```

Each leaf is `Resolved<T> { value, source: Layer, source_path }`; the settings UI shows provenance ("this
value came from workspace settings") — the honesty feature §8.3 asks for. Precedence and merge are unit
tests, not code comments.

**Loading contract (the part that prevents support tickets):**

- A malformed/unparseable file, or a file the schema rejects, is **never rewritten**, never silently
  dropped: the engine keeps the previous (or compiled-default) value for the affected keys, serves a
  banner with `GET /v1/settings/status`, and records every error with its path/line. The file stays the
  user's.
- **Unknown keys are warnings, not fatal.** A newer binary may write keys an older binary does not know
  (rollback!) — so the top-level schema allows additional properties, the loader reports unknown keys
  against the schema's known set (schema-driven, not `deny_unknown_fields`), and the value is retained in
  the raw layer so a later write does not erase it. This is a deliberate departure from
  `deny_unknown_fields`, which the probe shows fails on the first unknown key and gives no list.
- **Writes go through the CST and `atomic-write-file`**: read → CST edit → validate the new value against
  the schema → write temp→fsync→rename. A file changed externally between read and write is a conflict
  (re-read, show both), never an overwrite.
- **Schema is generated, not written:** `schemars::schema_for!(Settings)`; a test exports it to
  `contract/settings.schema.json` and CI fails on drift (`git diff --exit-code`), mirroring the step-3
  `ts-rs` binding gate. Compatibility rule: additive optional fields only in a minor release; a rename
  needs a compat alias in the loader.

### 8.4 Keymap model

- Wire vocabulary is the DOM's: a `KeyChord { code: keyboard_types::Code, modifiers: {ctrl,alt,shift,meta} }`
  parsed from strings like `"Mod+Shift+P"` where `Mod` resolves to `Meta` on macOS and `Ctrl` elsewhere.
  `keyboard-types` gives the W3C `KeyboardEvent.code` enum, so an unknown key name is a load-time error
  instead of a binding that silently never fires.
- Resolution is a pure function `(context, chord) -> Option<Command>`: contexts are an ordered list
  (e.g. `editor` > `global`), bindings are data, and a **load-time conflict detector** reports
  "same chord, same context, two commands" as an error and "shadowed by a more specific context" as a
  warning. An inspection endpoint/command answers "which command will this key run here?" — §8.3's
  requirement, and the cheapest way to keep a configurable keymap from becoming a support burden.
- User bindings live in `keymap.json` (JSONC, same parser/validator); defaults are compiled. `keymap.json`
  is a separate file because keymaps are edited far more often than settings and a malformed one must not
  take settings down with it.

### 8.5 Watch/reload — deferred, on purpose

Step 4 does not add a watcher. Reload is driven by the step-5 `notify` watcher (the product has exactly
one) with a 200 ms debounce; the new `Arc<ResolvedSettings>` is swapped through
`tokio::sync::watch` (readers clone the `Arc`; no `arc-swap` dependency). On reload error the previous
settings stay live and the error is surfaced as an event, never a crash. Two operational cautions:
`notify` 9.0.0 is **CC0-1.0** and pulls `xxhash-rust` (**BSL-1.0**) — both allowed by §12 policy but not in
`deny.toml` yet; the step that introduces the watcher adds those two allow-list ids (step-1 evidence
already logs this as open item #4). And a settings file is user-editable while the app runs: reload must
tolerate a half-written file (parse error → keep previous, retry on the next event).

---

## 9. Secrets: `keyring-core` + two platform stores

### 9.1 Decision

`codedon-platform` (not `codedon-config`) owns the OS keychain and depends on:

```toml
keyring-core = "=1.1.0"
zeroize      = "=1.9.2"                       # already in the tree
[target.'cfg(windows)'.dependencies]
windows-native-keyring-store = { version = "=1.1.0", default-features = false }
[target.'cfg(target_os = "macos")'.dependencies]
apple-native-keyring-store = { version = "=1.0.3", features = ["keychain"] }
```

`codedon-config` defines only `SecretRef { service, account }` (no keychain dependency, no `Serialize`,
redacted `Debug`); `codedon-platform` resolves it. This keeps the architecture's S3 boundary and the
crate graph's downward edges.

### 9.2 Why not `keyring` 4.2.0

`keyring 4.2.0` is the **facade** crate: it depends on `keyring-core` **and** all store crates, with
`default = ["v1"]` enabling `apple-native-keyring-store/keychain`,
`windows-native-keyring-store` **and `zbus-secret-service-keyring-store`** (Linux DBus). The README says
this explicitly and tells application developers to depend on `keyring-core` plus the specific stores.
For a Windows/macOS product the facade means: the Linux store's dependency graph is in our Cargo tree
(feature unification), our store choice is implicit, and a `keyring` major bump moves all of it. The
`keyring-core` split is the better dependency: 1 crate + 2 target-gated stores, licence MIT OR
Apache-2.0 for all three.

### 9.3 Measured behaviour [MEASURED 2026-12-02, this host]

- **Mock store (unit-test strategy):** `keyring_core::mock::Store::new()` → `set_password`/`get_password`
  round-trip, `set_secret`/`get_secret` binary round-trip; injecting `Error::NoStorageAccess` through the
  mock's `Cred::set_error` made the next `get_password` return `no_storage_access`
  (then cleared); delete → `no_entry`; with no store configured `Entry::new` returns `no_default_store`.
  This is the failure-path test hook the architecture needs and it is part of the crate, not a test-only
  fork.
- **Real Windows Credential Manager (this host):** `windows_native_keyring_store::Store::new()` →
  `id = "Crate version 1.1.0, Instantiated at …"`; set/get matched; the credential's `persistence`
  attribute read **`Enterprise`**; delete → ok; read after delete → `no_entry`; a never-written account →
  `no_entry`. So the backend works on a plain Windows 11 user session with no prompt.
- **Windows limits (source):** secrets are stored as UTF-16 in a generic credential and the store refuses
  `blob.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE` with `Error::TooLong`; target/user lengths are validated.
  `CRED_MAX_CREDENTIAL_BLOB_SIZE` = 2,560 bytes ⇒ **≈1,280 UTF-16 code units of secret** on Windows. Long
  provider tokens can exceed that; the product needs a typed `secret_too_long` error and guidance, not a
  truncated secret. `[VERIFIED source + Windows API constants; the exact boundary should be asserted in
  the step-4 integration test]`
- **Windows persistence default is `Enterprise`** (roaming-capable). For a local IDE's API keys that is
  surprising: a domain user's secrets may roam with their profile. Step 4 sets the store's per-entry
  `persistence` modifier to **Local** (stored on this machine, not roamed) and treats Enterprise as an
  explicit opt-in. This is a one-line policy with a real privacy consequence.

### 9.4 Error taxonomy → product states

| keyring-core error | product state |
| --- | --- |
| `NoEntry` | "not configured" (normal) |
| `NoStorageAccess` / `PlatformFailure` | "keychain unavailable/locked" → `secret_store_unavailable`; no fallback, the affected provider is disabled with a banner |
| `NoDefaultStore` | programming error at startup (store init failed) → boot into "secrets unavailable" mode |
| `TooLong` | `secret_too_long` with the Windows limit named |
| `Invalid`/`BadEncoding`/`BadDataFormat` | `secret_store_corrupt` (offer delete + re-enter) |

**Fallback (S3's falsifier):** when no keychain exists (headless CI/daemon), the documented state is
"secrets unavailable" — **never plaintext**. An explicit opt-in env-var path
(`CODEDON_ALLOW_ENV_SECRETS=1`) exists for CI only, is logged in `audit_log`, and is documented as
unprotected. An encrypted-file mode is phase 2, not step 4; the candidate if needed is `age 0.13.0`
(MIT OR Apache-2.0) with an explicit user-supplied key, never a key stored next to the file.

### 9.5 Redaction and lifetime

`SecretString` (zeroize on drop, no `Serialize`, redacted `Debug`) in `codedon-platform`; only the process
that needs a secret resolves it, and resolved values live for one call. The rule from §8.4 stands: **never
in SQLite, settings, argv, logs, receipts, or crash dumps**; the support bundle is an explicit file list,
never a memory dump. Gate: a test greps a full trace-level run for the test secret value and fails on any
hit (mirrors the step-3 token-leak test).

### 9.6 Test strategy

1. All unit tests on `keyring_core::mock` (success, `NoEntry`, injected `NoStorageAccess`, `TooLong`,
   `NoDefaultStore`); no real keychain in unit tests.
2. One OS integration test per platform, gated by `CODEDON_KEYRING_TEST=1` and skipped by default: write
   a random secret under service `dev.codedon.test`, read it back, assert the persistence attribute on
   Windows, delete it in the same test (finally-style), assert `NoEntry` after. On CI, Windows runs it;
   macOS runs it only when a real keychain/login session is present (documented skip otherwise).
3. A test that no `SecretRef`/`SecretString` serialises into any `/v1` response or config file.

---

## 10. Backups, export, integrity, restore

### 10.1 Snapshot primitive: `VACUUM INTO` (measured)

`VACUUM INTO '<path>'` is one SQL statement, atomic in the sense that it writes a complete new database
file, requires no sidecars, and runs on the writer connection (so it is serialised with writes). Measured
on the probe DB: **7 ms**, snapshot `user_version` correct, `integrity_check = ok`,
`journal_mode = delete`, and the snapshot opened **read-only with `file:…?immutable=1`** and passed
`integrity_check` — i.e. it is directly verifiable and archivable [MEASURED].

The SQLite backup API (`rusqlite::backup::Backup`) also works (measured: `user_version` and rows
correct, `integrity_check = ok`) but its output keeps `journal_mode = wal` (the header is copied), so a
read-only verification needs `?immutable=1` or sidecar handling; it is the right tool only for
**restore-in-place** (`Backup::restore` into a live connection), not for snapshots. Decision: snapshots
are `VACUUM INTO`; the `backup` feature is kept solely for the restore path (§10.4) and costs nothing
else.

### 10.2 What is backed up, when, and how long

| backup | trigger | location | retention |
| --- | --- | --- | --- |
| pre-migration snapshot | before applying any pending migration | `<data-dir>/backups/pre-v<from>-to-v<to>-<utc>.db` | newest **2** (architecture says 2; 3 is also defensible) |
| user export | explicit command / settings UI | user-chosen path (`.db` file) | user's own file, never pruned |
| pre-restore safety copy | before replacing the DB from a snapshot | `<data-dir>/backups/pre-restore-<utc>.db` | newest 1 |

Drafts, receipts, session logs and terminal state are **not** in the DB and are not part of these
snapshots (they are files; a user backup of the data dir copies them). A "backup" that silently omitted
receipts would be worse than none — the export command says exactly what it includes.

### 10.3 Integrity policy

- **On every open:** if the previous shutdown was unclean (marker absent), run `PRAGMA quick_check`
  (fast, catches most structural damage) before serving. Healthy shutdowns skip it.
- **On snapshots:** verify by opening read-only with `?immutable=1` and `PRAGMA quick_check`; a
  pre-migration snapshot that fails verification aborts the upgrade (do not migrate on top of a bad
  backup).
- **On demand / `doctor --deep`:** full `PRAGMA integrity_check`; `foreign_key_check`; `user_version`;
  `journal_mode`; WAL size; last migration row. `quick_check` and `integrity_check` both returned `ok` on
  the probe DB [MEASURED].
- **Never** run `integrity_check` on every startup (it scans the DB; a large `codedon.db` would add
  seconds to launch) — the unclean-shutdown rule is the compromise.

### 10.4 Restore protocol (CLI, engine stopped)

`codedond restore --from <snapshot>`:

1. Refuse if an engine holds the `fs4` lock (the single-writer lease makes this check exact).
2. Verify the snapshot opens read-only immutable, `quick_check = ok`, and its `user_version` is
   **≤** the binary's max (a newer snapshot refuses with `db_from_newer_version`).
3. Copy the snapshot into place with the same temp→fsync→rename discipline; keep the previous DB as
   `backups/pre-restore-<utc>.db`.
4. On next open, the migration runner applies pending migrations normally; `audit_log` records
   `db_restored{snapshot, from_version, to_version}`.

Restoring *into* a running engine is rejected by design (one writer, no surprise file swaps); the
`Backup::restore` API remains available for a future in-place restore but is not step-4 scope.

### 10.5 Export

Receipts and transcripts are already files (§8.1/§8.6); the DB export is `VACUUM INTO` to a user path,
which defragments and produces a single portable file. `doctor` prints the resolved data dir, DB version,
journal mode, WAL size, backup list and the last restore/migration — the support-facing summary the
architecture asks for.

---

## 11. Exact manifests

### 11.1 `crates/storage` (`codedon-storage`), step 4

```toml
[dependencies]
codedon-model = { workspace = true }
rusqlite = { version = "=0.43.0", features = ["bundled", "backup"] }
sha2 = "=0.11.3"
hex = "=0.4.3"
crc32fast = "=1.5.6"
atomic-write-file = "=0.3.1"
serde = { workspace = true }
serde_json = { workspace = true }
thiserror = { workspace = true }
tokio = { workspace = true }          # "sync" only: mpsc + oneshot; no runtime ownership here
tracing = "=0.1.44"

[dev-dependencies]
tempfile = "=3.27.0"
```

Deliberately absent: any async SQL driver, any migration crate, `memmap2`, any channel crate, any
keyring crate.

### 11.2 `crates/config` (`codedon-config`)

```toml
[dependencies]
serde = { workspace = true }
serde_json = { workspace = true }
serde_path_to_error = "=0.1.20"
jsonc-parser = { version = "=0.34.0", features = ["serde", "cst"] }
schemars = "=1.2.3"
jsonschema = { version = "=0.64.1", default-features = false }
keyboard-types = { version = "=0.8.3", features = ["serde"] }
thiserror = { workspace = true }
atomic-write-file = "=0.3.1"          # settings writes, same discipline as drafts
tokio = { workspace = true }          # watch channel for reload (step 5 drives it)
```

No keychain dependency: `SecretRef` only (resolution is `codedon-platform`).

### 11.3 `crates/platform` additions (`codedon-platform`, secret-store half)

```toml
[dependencies]
keyring-core = "=1.1.0"
zeroize = "=1.9.2"
[target.'cfg(windows)'.dependencies]
windows-native-keyring-store = { version = "=1.1.0", default-features = false }
[target.'cfg(target_os = "macos")'.dependencies]
apple-native-keyring-store = { version = "=1.0.3", features = ["keychain"] }
```

### 11.4 Workspace root additions implied

```toml
[workspace.dependencies]
rusqlite = { version = "=0.43.0", features = ["bundled", "backup"] }
sha2 = "=0.11.3"
hex = "=0.4.3"
crc32fast = "=1.5.6"
atomic-write-file = "=0.3.1"
jsonc-parser = { version = "=0.34.0", features = ["serde", "cst"] }
schemars = "=1.2.3"
jsonschema = { version = "=0.64.1", default-features = false }
keyboard-types = { version = "=0.8.3", features = ["serde"] }
keyring-core = "=1.1.0"
```

`deny.toml` needs **no change** for step 4: the measured closures had **0 packages outside the current
allow-list** (baseline 50 packages, step-4 closure 132 packages, all licence-audited) [MEASURED].
The known future additions (`notify` CC0-1.0 + `xxhash-rust` BSL-1.0, step 5) are architecture-policy
allowed and stay owned by that step.

### 11.5 Measured cost of the whole step-4 dependency set [MEASURED 2026-12-02]

| closure | packages (union of targets) | release build | probe binary |
| --- | --- | --- | --- |
| step-3 baseline (serde, serde_json, thiserror, uuid, tokio, rusqlite bundled+backup, crc32fast) | 50 | 19.3 s | 2,116,608 B |
| + step-4 set (sha2, hex, atomic-write-file, jsonc-parser[serde,cst], schemars, jsonschema[default off], keyring-core, windows-native store, keyboard-types) | **132** | **35.9 s** | 7,548,416 B |
| delta | **+82** | **+16.6 s** | +5.43 MB |

The package count is a union across Windows/macOS (the Apple store and `security-framework` appear in
metadata but not in the Windows build). The binary delta is an upper bound: the probe binary calls every
API so nothing is dropped; the shipped engine links the same crates but dead-code elimination and the
repo's `lto="fat"` will remove some.

The config half is the expensive half, measured separately [MEASURED]:

| config closure | packages | release build | probe binary |
| --- | --- | --- | --- |
| minimal (`serde`, `serde_json`, `serde_path_to_error`, `jsonc-parser[serde,cst]`, `keyboard-types[serde]`) | 16 | 9.1 s | 165,376 B |
| chosen (+ `schemars`, `jsonschema` with default features off) | **84** | **29.2 s** | 5,524,480 B |
| delta | **+68** | **+20.1 s** | +5.36 MB |

So `schemars` + `jsonschema` alone are ~68 crates and ~20 s of first build — the single largest cost in
step 4 and the reason R-S9 has a concrete falsifier. Two mitigation options if that price is judged too
high when the settings surface is real: (a) generate the JSON Schema (needed by the UI editor) but
validate with typed serde + a schema-driven unknown-key walk that accumulates errors by hand (~120
lines), dropping `jsonschema`; or (b) keep `jsonschema` behind a non-default `settings-validation`
feature used by `codedond` only, so unit tests and other consumers do not pay for it. Both keep
`schemars` (schema export is the drift gate). Decide with the settings-surface size at step 4, not now.

---

## 12. Measured summary (one place)

All `[MEASURED 2026-12-02, Windows 11 NT 10.0.26200, cargo 1.99.0]`. Raw probe outputs were printed by
the four probes described in §1; the values below are the transcript.

**SQLite surface**

- `sqlite_version()` = **3.54.1** (3054001); `rusqlite` 0.43.0; bundled compile options include
  `ENABLE_FTS5`, `ENABLE_FTS3`, `ENABLE_RTREE`, `ENABLE_STAT4`, `ENABLE_COLUMN_METADATA`,
  `ENABLE_DBSTAT_VTAB`, `ENABLE_API_ARMOR`, `ENABLE_LOAD_EXTENSION`, `DEFAULT_FOREIGN_KEYS`, `USE_URI`;
  **`ENABLE_JSON1` absent but JSON functions work**.
- `journal_mode`: `delete` → `wal`, persists across close/reopen. `synchronous=1`,
  `foreign_keys=1` (FK violation → extended code 787), `busy_timeout=5000`,
  `journal_size_limit=16777216`, `mmap_size=0`, `trusted_schema=0`, `page_size=4096`, `auto_vacuum=0`.
- FTS5 `MATCH` returned the expected row; `bm25()` finite. `json_extract` = 3, `json_object` correct.
- `user_version` inside tx = new value; after rollback = old value; DDL+DML rolled back; after commit
  both persist. **This is the migration-atomicity mechanism.**
- `VACUUM INTO`: 7 ms; snapshot `user_version` correct, `integrity_check=ok`, `journal_mode=delete`;
  opens read-only `?immutable=1` with `integrity_check=ok`.
- Backup API: snapshot `user_version` correct, `integrity_check=ok`, `journal_mode=wal`; opens
  `?immutable=1` with `integrity_check=ok`.
- `wal_checkpoint(TRUNCATE)` → (0,0,0); `-wal` length 0 after. Reader (READ_ONLY + `query_only=ON`) write
  → `attempt to write a readonly database`.

**Write path**

- 2,000 rows through the write-behind channel (20 × 100-row batches): 16.2 ms, all acked, flush marker
  committed.
- 5,000 upserts batched 4.70 ms vs autocommit 146.1 ms (**31.1×**).
- Tier-0 `synchronous=FULL` single-row commits, n=200: p50 **1.20 ms**, p95 **2.14 ms**, max 2.29 ms.

**Draft journal**

- 64 KiB draft temp+fsync+rename, n=100: p50 **2.26 ms**, p95 **3.50 ms**, max 4.78 ms; round-trip
  payload exact; single corruption detected by CRC; truncation detected; exactly 1 file in the drafts
  directory after repeated commits (no temp leaks).

**Config**

- 19-document matrix (§8.2 table); CST edit preserved `// keep me` and appended a property correctly.
- `schemars` schema root type `object`, theme enum present; `jsonschema` produced **7 errors with JSON
  Pointer paths** from one document, and accepted a valid one.
- `serde_path_to_error` gives field path (`theme`); `serde_ignored` only reports unknown keys when the
  struct does not `deny_unknown_fields` (design consequence in §8.3).

**Secrets**

- Mock store round-trips + injected `no_storage_access` + `no_entry` after delete + `no_default_store`
  when unset.
- Windows Credential Manager: set/get/delete/absent all correct; persistence attribute `Enterprise`
  (hence the Local decision); `TooLong` at the Windows blob cap.

**Closures/licences**

- baseline 50 packages / 19.3 s / 2.12 MB; step-4 addition 132 packages / 35.9 s / 7.55 MB; **0 packages
  outside the `deny.toml` allow-list** in both; config minimal 16 packages / 9.1 s and chosen config
  closure 84 packages / 29.2 s (`schemars`+`jsonschema` = +68 packages / +20.1 s); `jsonschema`
  default-features=false verified to exclude HTTP/TLS crates.

---

## 13. Risks

Ranked by (probability × cost). Each has a mitigation and a falsifier (the observation that reopens it).

| # | risk | P | impact | mitigation | falsifier |
| --- | --- | --- | --- | --- | --- |
| R-S1 | **`rusqlite` 0.x churn** (0.40→0.43 in seven months, breaking releases + bundled-SQLite bumps) | high | low-medium | exact pin; a thin `codedon-storage::db` adapter (all `rusqlite` types confined); update as a reviewed change with the gate suite as the upgrade test | an update that needs changes outside the adapter |
| R-S2 | **bundled SQLite security lag** (engine fixed only when `libsqlite3-sys` bumps) | medium | high | monthly/advisory check vs sqlite.org; `doctor` prints the version; never ship before the WAL-reset fix | a SQLite security advisory against the pinned engine |
| R-S3 | **WAL on a redirected/OneDrive/exFAT data dir** | medium | high | volume/filesystem detection **before** open + lock; `data_dir_not_local`; verify `journal_mode` returned `wal` | a corruption report with a non-local/unsupported fs data dir |
| R-S4 | **write-behind loses typed text on kill** (Tier-0 misclassified as coalesced) | medium | high | explicit `Kind` per mutation; draft journal; `flush()` on hide/quit; kill tests for both paths | a lost edit in a `TerminateProcess` test |
| R-S5 | **keyring ecosystem churn** (`keyring` v3→v4 facade split; `keyring-core` 1.x) | medium | medium | our own `SecretStore` trait; mock-store tests; target-specific store crates pinned exactly | a store crate breaking change that reaches `codedon-platform` |
| R-S6 | **macOS keychain unavailable/locked from the daemon context** | medium | medium | availability probe at startup → typed `secret_store_unavailable`; no plaintext fallback; test on real hardware | a Keychain prompt/failure in a normal app launch |
| R-S7 | **Windows 2,560-byte credential blob cap** truncates long tokens | low-medium | medium | typed `secret_too_long`; guidance; never truncate; measure real provider token sizes | a real provider token exceeding 1,280 UTF-16 units |
| R-S8 | **Windows secrets roam by default** (Enterprise persistence) | medium | medium | per-entry `persistence=Local`; Enterprise opt-in | a credential visible on another machine |
| R-S9 | **`jsonschema` weight/latency**: measured **+68 packages and +20.1 s** of first build for `schemars`+`jsonschema` over the 16-package minimal config closure | medium | low-medium | `default-features=false` (verified no HTTP/TLS); measure validation p95; two fallback plans named in §11.5 (hand-rolled schema-driven error accumulation; or a non-default `settings-validation` feature) | validation p95 > 10 ms, or the JSON editor never shows schema-based errors, or the 68 crates buy no user-visible behaviour |
| R-S10 | **JSONC pitfalls**: UTF-8 BOM rejected, duplicate keys silently last-win, JSON5-loose defaults | medium | medium | strip BOM; explicit strict `ParseOptions`; AST duplicate detection; warn, never silently drop | a settings file whose duplicate key silently changed behaviour |
| R-S11 | **draft journal false "recovered" prompts** (S4's own falsifier) or draft data loss on power cut | medium | low-medium | clean-shutdown marker + base-stamp match; discard-whole-file on CRC; documented "process-kill safe, power-loss last-write may be lost"; falsifier → make journal opt-in | a user complaining about a false recovery prompt |
| R-S12 | **migration checksum lock-in / CRLF false positive** | medium | medium | forward-only + `.gitattributes eol=lf` + CRLF-normalised hash + test; an applied migration is immutable, hotfixes are new migrations | a `db_migration_modified` on an untouched DB across OSes |
| R-S13 | **`VACUUM INTO` stalls the writer under load** | medium | low-medium | run through the writer queue (serialised), never from the async side; measure on a realistic DB; timestamped names | snapshot p95 > 2 s on the step-5-sized DB |
| R-S14 | **`notify` CC0 + `xxhash-rust` BSL not in `deny.toml` yet** | high (step 5) | low (CI red) | add the two ids with the watcher step, with the §12 policy justification; step 4 adds no watcher | a step-5 CI failure on licences for a crate the docs already blessed |
| R-S15 | **drafts leak pasted secrets to disk** | low | medium | per-user 0600/ACL, exclude from bundles/logs, delete on save/discard, retention cap | a secret found in a support bundle or a log |

---

## 14. What changed since the architecture document

Written the same day as §8; this is the half of a re-verification pass that actually changes something.
Each item is either a version/pragma fact the document could not know, or a decision it left under-specified.

1. **§8.2 `rusqlite` 0.40 → 0.43.0**, bundled **SQLite 3.54.1**, MSRV 1.89 (declared workspace MSRV 1.98 —
   fine). The bundled compile-flag list is verified from `libsqlite3-sys` 0.40.0 `build.rs`; **`ENABLE_JSON1`
   is *not* in the runtime compile options even though the flag is passed**, because JSON is built into
   SQLite since 3.38. Gate JSON by function, not by flag.
2. **§8.2 pragma set is now exact**, with four corrections: `journal_size_limit=16 MiB`; `mmap_size=0`
   explicit (there was no "no mmap" pragma before); `fullfsync=ON` **macOS only** (setting it on Windows is
   a stored no-op); `defensive` has **no readback** and `writable_schema=ON` was accepted under it in the
   probe — the gate must assert an observable effect. `busy_timeout` moves first in the open order.
3. **§8.2 migrations: hand-rolled stays (S1), but the reason is rewritten and the CRLF trap is added.**
   `rusqlite_migration` 2.9.0 is Apache-2.0 (licence objection gone) but state is `user_version`-only and
   has **no content checksum**, so it cannot satisfy "an edited applied migration must refuse to start".
   `refinery` 0.10.0 does checksums/divergence but brings its own table/model/deps. Add
   `.gitattributes eol=lf` + CRLF-normalised SHA-256. `schema_migrations` gets `duration_ms` and `binary`.
4. **§8.2 write-behind is specified**: std writer thread + `tokio::sync::mpsc` (bounded 1024) + `oneshot`
   acks; coalescing on the async side by row key; Tier-0 `synchronous=FULL` switched on the writer
   connection per batch; `try_send` backpressure for coalesced kinds and `send().await` for Tier-0; a
   `StorageState { Ready, Degraded }` surfaced in `/v1/health`. No async SQL driver, no channel crate.
5. **§8.7 S4 is specified as a real format** (no mmap; `CDR2`, per buffer, two CRC32s, 500 ms debounce,
   4 MiB/64 MiB caps, 14-day retention, clean-shutdown marker, recovery/conflict/discard UX, privacy
   rules). Snapshot-per-buffer is the v1 decision; delta journal is the measured falsifier.
6. **§8.3 settings names crates and policies**: `jsonc-parser` 0.34 (`serde`,`cst`), `schemars` 1.2,
   `jsonschema` 0.64 with **default features off** (they would pull reqwest/rustls), `keyboard-types`
   0.8.3; explicit strict `ParseOptions`; BOM strip; duplicate-key warning; unknown keys are warnings with
   provenance; writes through the CST + `atomic-write-file`; schema exported to `contract/` as a drift gate.
7. **§8.4 secrets: `keyring` 4.2.0 is a facade — use `keyring-core` + the two platform stores.** Windows
   secrets cap at **2,560 bytes** (UTF-16, so ≈1,280 chars) with a typed `TooLong`; the default Windows
   persistence is **Enterprise (roaming)** — set `Local`; the crate ships a mock store that makes failure
   paths unit-testable. `age` is deferred to phase 2; no plaintext fallback, ever.
8. **§8.1/§8.2 backups are `VACUUM INTO`**: measured 7 ms and an immutable-verifiable, sidecar-free
   snapshot; the backup API only for restore-in-place. Integrity policy: `quick_check` on unclean start,
   full `integrity_check` on snapshots/doctor --deep, never on every startup. Restore is a CLI operation
   with the engine stopped, pre-restore copy kept.
9. **§8.1 adds `backups/` and `drafts/<workspace>/<buffer>.draft`** to the files-on-disk layout, and
   `schema_migrations` to the initial tables (it was implied, never listed).
10. **Watch/reload is deliberately not a step-4 dependency.** The step-5 `notify` watcher drives it; the
    swap uses `tokio::sync::watch`. `notify` is CC0-1.0 + `xxhash-rust` BSL-1.0 — allowed by §12 policy but
    not yet in `deny.toml`; that allow-list change belongs to step 5 (step-1 evidence already logs it).
11. **§12.1 dependency table** gains the twelve step-4 crates of §2.1 (licences checked, closures audited
    against `deny.toml`: **0 violations**) and records the rejected set of §2.2.
12. **Cost is now named**: +82 packages, +16.6 s release build, ≤+5.43 MB on a probe binary that links
    every API; the config half (`schemars`+`jsonschema`) is most of the package delta and is the item to
    re-weigh first if the settings surface shrinks.

---

## 15. Proposed edits to `rebuild-core-architecture.md`

Proposed, **not applied**. Numbering continues step-3's E1–E15.

**E16 — §8.2 (SQLite bullet + pragmas).** Replace the `rusqlite` 0.40 sentence and pragma list with:

> `rusqlite` **0.43.0** with `bundled` (MIT; SQLite **3.54.1**, public domain; `libsqlite3-sys` 0.40.0).
> `bundled` compiles FTS5/FTS3/RTREE/STAT4/column-metadata/API-armour from the amalgamation, so Windows
> and macOS cannot disagree about the engine. Gate the feature set on real behaviour (`fts5` table +
> `MATCH`, `json_extract`, `bm25`) — `ENABLE_JSON1` is no longer reported as a compile option even though
> JSON is present. Open the writer connection in this order: `busy_timeout=5000`, `journal_mode=WAL`
> (verify the result is `wal`), `synchronous=NORMAL`, `foreign_keys=ON`, `wal_autocheckpoint=1000`,
> `journal_size_limit=16777216`, `temp_store=MEMORY`, `cache_size=-16000`, `mmap_size=0` (no mmap),
> `trusted_schema=OFF`, `defensive=ON`, and `fullfsync=ON` **on macOS only**. Readers are
> `SQLITE_OPEN_READ_ONLY` + `query_only=ON`. Close with `wal_checkpoint(TRUNCATE)` + `PRAGMA optimize`.
> `defensive` is write-only (no readback): test its effect, not its value. Update policy: pinned exact;
> monthly/advisory check; `doctor` prints `sqlite_version()`; never ship before the WAL-reset fix
> (SQLite 3.51.3/3.53.0).

**E17 — §8.2 (migrations bullet).** Keep hand-rolled, rewrite the reason:

> … Rejected: `rusqlite_migration` 2.9.0 (Apache-2.0) and `refinery` 0.10.0 (MIT) — **the licence question
> is closed**; the reason is control. `rusqlite_migration` tracks state only in `PRAGMA user_version` and
> has no content checksum, so an edited applied migration is undetectable — the failure this product must
> catch. We require `schema_migrations(version,name,checksum,applied_at,duration_ms,binary)`, a SHA-256
> checksum over CRLF-normalised migration bytes (`.gitattributes eol=lf` makes this portable), a
> refuse-newer `user_version`, a `VACUUM INTO` snapshot before any migration, one `BEGIN IMMEDIATE`
> transaction per migration with `defer_foreign_keys` + `foreign_key_check`, and a checked-in fixture DB
> per released version. ~200 lines we can read and test.

**E18 — §8.7 S4 (draft journal).** Replace the mmap wording with the `CDR2` design of §7 (per-buffer
file, magic/version/flags, header+text CRC32, temp→fsync→rename via `atomic-write-file`, 500 ms debounce,
4 MiB/payload and 64 MiB/dir caps, 14-day retention, clean-shutdown marker, recovery/conflict UX, privacy
rules, "process-kill safe; power-loss last write may be lost").

**E19 — §8.2 (write-behind).** Add the mechanism and its measured basis:

> Dedicated writer **std thread** owns the single `Connection`; async producers submit `Batch { kind, ops,
> ack }` over a bounded `tokio::sync::mpsc` (1024) and await `oneshot` acks. Coalescing is a keyed dirty
> map on the async side (state 250 ms, documents 500 ms); Tier-0 batches commit immediately with
> `synchronous=FULL` switched on the writer connection and restored after. Measured: 2,000 rows in 16 ms
> through the channel; 31× faster than autocommit; Tier-0 p50 1.2 ms/p95 2.1 ms. Backpressure:
> coalesced kinds never block the caller (retry next tick), Tier-0 blocks with a 2 s deadline; a writer
> error flips `/v1/health` to `storage_degraded` and fails pending acks, never silently drops. Readers:
> four read-only connections behind `spawn_blocking` + `Semaphore(4)`; no `Mutex<Connection>`.

**E20 — §8.3 (settings).** Replace the JSONC paragraph with the crate/policy decision of §8: explicit
strict `jsonc-parser` options (comments + trailing commas only), UTF-8 BOM strip, duplicate-key warning,
unknown keys warn with provenance (never fatal, never silently dropped), schema from `schemars` exported
to `contract/settings.schema.json` with a CI drift gate, validation via `jsonschema`
(`default-features=false`) reporting all errors with JSON Pointers, and settings writes through the
`jsonc-parser` CST + `atomic-write-file` so comments survive. Keymap: `keyboard-types` `Code` + `Mod`,
conflict detection at load, "which command will this key run here?" inspection.

**E21 — §8.4 (secrets).** Replace `keyring` 4.2.0 with the split:

> `codedon-platform` takes `keyring-core` **1.1.0** plus exactly two target-gated stores
> (`windows-native-keyring-store` 1.1.0, `apple-native-keyring-store` 1.0.3 with `keychain`) — not the
> `keyring` 4.2 facade, whose default `v1` feature pulls the Linux zbus store. Service `dev.codedon`;
> account is an unambiguous encoding of `(workspace?, provider, key)`; Windows persistence set to
> **Local** (the default is Enterprise/roaming). Windows caps a generic credential at 2,560 bytes
> (≈1,280 UTF-16 chars) → typed `secret_too_long`. Unit tests use `keyring-core`'s in-memory mock with
> injected errors; one OS integration test per platform writes/deletes a `dev.codedon.test` credential.
> No keychain → documented `secret_store_unavailable`, never a plaintext fallback; `age`-encrypted file
> mode is phase 2, opt-in.

**E22 — §8.2/§8.6 (backups).** Add §10's policy: `VACUUM INTO` is the snapshot primitive (pre-migration,
keep newest 2; user export; pre-restore copy); the backup API only for restore-in-place; verify snapshots
read-only with `?immutable=1` + `quick_check`; `quick_check` on unclean start only, full `integrity_check`
on demand/`doctor --deep`; restore is a CLI operation with the engine stopped, pre-restore copy kept, and
an `audit_log` record.

**E23 — §8.1 (files on disk).** Add `backups/` and `drafts/<workspace-id>/<buffer-id>.draft`, and list
`schema_migrations` among the initial tables.

**E24 — §12.1 (dependency table).** Add the step-4 rows of §2.1 with licences and dates, the rejected set
of §2.2, and the measured cost table of §11.5. Note that `notify` (CC0-1.0) + `xxhash-rust` (BSL-1.0)
allow-list entries belong to the watcher step, not step 4.

**E25 — §14 step 4 gate.** Extend step-3's E13 with: modified-applied-migration refusal; newer-DB refusal;
previous-release fixture DB; failed-migration rollback; pre-migration snapshot verified immutable + retention;
CRLF/LF checksum stability; `json_extract` (not just FTS5) round-trip; reader-cannot-write; write-behind
flush/drain + Tier-0-ack-before-callback; Tier-0 kill test; draft `TerminateProcess` recovery **and** clean-quit
no-prompt, CRC corruption, oversize skip, prune; settings: comments/trailing commas accepted, BOM stripped,
duplicate key warned, invalid file reports every error with a path and is not rewritten, CST edit preserves
comments, keymap conflict detection; secrets: mock-store matrix + one OS integration test + no-secret-in-logs
grep; restore protocol; non-local data dir refused.

---

## 16. Sources

Primary (fetched 2026-12-02 unless noted):

- crates.io API per crate: `https://crates.io/api/v1/crates/<name>`, `/<name>/<version>`,
  `/<name>/<version>/dependencies`, `/<name>/owners` — latest stable, publish date, SPDX licence,
  `rust_version`, features, dependencies. §2 is the transcript.
- `rusqlite` releases: <https://github.com/rusqlite/rusqlite/releases> (0.43.0 2026-11-15 three
  use-after-free fixes + empty-SQL rejection; 0.42.0 2026-11-11 bundled SQLite **3.54.1**; 0.41.0
  2026-10-24 edition 2024 + MSRV 1.88 + `Statement::column_names` iterator; 0.40.2 1.88 MSRV).
- `libsqlite3-sys` bundled build flags: `libsqlite3-sys-0.40.0/build.rs` (read from the local registry
  source; `-DSQLITE_ENABLE_FTS5`, FTS3, FTS3_PARENTHESIS, JSON1, RTREE, STAT4, COLUMN_METADATA,
  DBSTAT_VTAB, API_ARMOR, LOAD_EXTENSION=1).
- SQLite release history: <https://sqlite.org/news.html> (3.54.1 2026-10-16; 3.54.0 2026-10-09;
  WAL-reset 15-year corruption bug fixed in 3.53.0/3.51.3 — the reason the bundled version must be
  current). SQLite pragma/backup/VACUUM semantics: <https://sqlite.org/pragma.html>,
  <https://sqlite.org/backup.html>, <https://sqlite.org/lang_vacuum.html>.
- `rusqlite_migration` changelog: <https://cj.rs/rusqlite_migration_docs/changelog/> (2.9.0 is a
  dependency bump only; state is `PRAGMA user_version`; `Migrations::validate`; no content checksums;
  built-in `foreign_key_check`). README limits section (user_version-only tracking).
- `refinery` README: <https://github.com/rust-db/refinery> (schema-history table with versions/checksums,
  divergent/missing detection, per-migration transactions by default, `set_grouped`, no down migrations).
- `atomic-write-file` source (`0.3.1`): `src/imp/generic.rs` (Windows path: `create_new` temp +
  `sync_all` + `fs::rename`), `src/imp/unix/mod.rs` (`renameat` + `fsync(dir)`), crate README/crash tests.
- `keyring` 4.2.0 README + crates.io features/deps (`v1` = apple + windows + zbus stores; the README
  explicitly tells applications to use `keyring-core` + chosen stores). `keyring-core` 1.1.0 source
  (`mock`, `error`, `api`). `windows-native-keyring-store` 1.1.0 README + source (Credential Manager
  mapping, `CRED_MAX_*` validation, persistence types, UTF-16 blob).
- `jsonc-parser` 0.34.0 source (`parse_to_ast.rs` `ParseOptions` defaults, `cst/mod.rs` `CstRootNode`
  edit API). `schemars` 1.2.3 / `jsonschema` 0.64.1 crates.io metadata (feature lists: default features
  include `resolve-http`, `tls-aws-lc-rs`).
- `notify` 9.0.0 crates.io metadata (CC0-1.0; `xxhash-rust` BSL-1.0 dependency) — recorded so step 5's
  allow-list change is deliberate.

Repository sources:

- `docs/rebuild-core-architecture.md` §0 (S1–S4), §2.4, §3.3, §8.1–§8.7, §12.1/§12.3, §13, §14 step 4,
  §15 R10.
- `docs/research/step-3-engine-stack.md` §8 (storage surface), §14 E9–E13, §15 sources.
- `docs/scaffold-step1-evidence.md` (licence allow-list policy and open item #4), `docs/scaffold-step2-evidence.md`
  (step-record conventions), `deny.toml`, `Cargo.toml`, `rust-toolchain.toml`.
- Probe outputs (this session, `%TEMP%\codedon-step4\`): storage probe (39 assertions), config probe
  (19-document matrix + CST + schema + jsonschema), keyring probe (mock + Windows Credential Manager),
  closure builds and licence audits.

## 17. Unverified and open items (each names the step that discharges it)

1. **macOS `fullfsync` cost and APFS fsync/rename behaviour** on the Tier-0 path and the draft journal —
   measure on `macos-14` hardware at step 4 (`[UNVERIFIED — step 4 CI]`). This includes whether
   `synchronous=FULL` + `fullfsync=ON` stays within the Tier-0 latency the architecture implies.
2. **Apple Keychain from the engine/daemon context** (first-unlock prompt, notarized app, no GUI session) —
   the availability probe and typed fallback must be exercised on a real Mac (`[UNVERIFIED — step 4]`).
3. **`PRAGMA defensive=ON` observable effect** — the probe's `writable_schema=ON` was accepted; step 4 must
   find and assert a write that defensive actually blocks (FTS5 shadow table is the candidate), or record
   honestly that defensive is not load-bearing (`[UNVERIFIED — step 4 gate]`).
4. **exFAT/FAT32 data dirs**: atomic rename and fsync semantics there are untested; add filesystem-type
   detection and a warning (`[UNVERIFIED — step 4]`).
5. **`tokio::sync::mpsc::Receiver::blocking_recv` shutdown race** (sender dropped vs writer mid-batch) —
   the probe exercised only the happy path; step 4's drain test covers it (`[UNVERIFIED — step 4]`).
6. **Chosen config closure size and validation latency** with the real settings schema (the probe measured
   a toy schema); measure package count/build time/validation p95 and keep R-S9's falsifier
   (`[UNVERIFIED — step 4]`).
7. **Windows `persistence=Local` modifier** actually lands on the credential (attribute readback in the
   integration test) and the exact `CRED_MAX_CREDENTIAL_BLOB_SIZE` boundary behaviour (`[UNVERIFIED — step 4]`).
8. **`notify` + `xxhash-rust` allow-list entries** in `deny.toml` — step 5, when the watcher arrives.
9. **`VACUUM INTO` p95 on a realistically sized DB** (the probe DB was kilobytes) — step 5/6 (`[UNVERIFIED]`).
10. **Keymap `Code` enum coverage** for every key the UI can produce (WebView2 vs WKWebView key sets) —
    step 6 UI testing, after the config model exists.
