# Step 3/4 stack research — `codedond` transport/lifecycle and storage

*Research record. Written 2026-12-02. Scope: the component stack for **scaffold step 3** (`codedond`
skeleton: transport, auth, lifecycle, single instance) and **step 4** (`codedon-storage`: schema,
migrations, journal) of [`../rebuild-core-architecture.md`](../rebuild-core-architecture.md) §14, with
§2 (process model), §3.2 (DAG), §8 (storage) and
[`../rebuild-ui-foundation.md`](../rebuild-ui-foundation.md) (the Tauri IPC boundary) as the
requirements.

**This document does not change any application code.** It is a decision input: the recommendation,
the exact Cargo features, the risks, and a numbered list of proposed edits to
`rebuild-core-architecture.md` (proposed, **not applied** — the architecture document is the governing
record and an edit to it is a separate deliberate act).

Evidence tags are the architecture document's own (§ front matter), so this record can be read with the
same rules: `[VERIFIED]` = checked against published metadata or a source file, and the check is named;
`[MEASURED]` = a number produced by a command on this machine, quoted with the command; `[PAIR]` = read
from a source document, cited; `[INFERENCE]` = engineering judgement; `[PLANNED]` = decided but not yet
true of any code; `[UNVERIFIED]` = assumed and **must be discharged** at the named step.

**Reference convention.** An unqualified `§n.m` means `docs/rebuild-core-architecture.md`. References
that mean *this* document say "this §n.m" or "below/above".

---

## 0. The stack in one page

| layer | chosen | version (2026-12-02) | licence | why in one line |
| --- | --- | --- | --- | --- |
| HTTP server | **axum** | `=0.8.9` | MIT | tower-native (needed for the in-process contract harness), tokio-native, hyper 1 under it, first-class SSE, smallest "batteries" surface |
| middleware | **tower-http** | `=0.7.1` | MIT | 0.7 ships a real `csrf` layer (Go 1.25 CrossOriginProtection port) and a non-resetting request-body deadline — the two guards §2.3 currently says to hand-roll |
| runtime | **tokio** | `=1.54.1` | MIT | only runtime axum serves on; async-std is formally discontinued |
| concurrency/teardown | **tokio-util** | `=0.7.20` | MIT | `CancellationToken` + `TaskTracker` = supervised, drainable shutdown |
| transport | **loopback HTTP/1.1 + JSON + SSE** | — | — | unchanged from §2.3; validated below, including `Last-Event-ID` replay and backpressure |
| CSRF/Host | `tower-http::csrf` + ~40-line Host guard | — | — | the doc's rule is upstream's rule, plus a rebinding guard upstream does not do |
| single instance | **fs4** file lock on `engine.lock` | `=1.1.1` | MIT OR Apache-2.0 | kernel-released on crash → no stale-lock/nonce inference; `stop` is an authenticated route, not a pid kill |
| SQLite | **rusqlite** (bundled) | `=0.43.0` / SQLite **3.54.1** | MIT + SQLite public domain | bundled compiles **FTS5+JSON1+RTREE+STAT4** in → step 8's index needs no second engine |
| migrations | **hand-rolled** (`PRAGMA user_version` + checksum table) | — | — | S1 stands; but its stated licence objection is now discharged (see this §8.3 / §13.3) |
| serialization | **serde** + **serde_json** | `=1.0.229` / `=1.0.154` | MIT OR Apache-2.0 | deterministic key order → stable goldens; curl/xh debuggable |
| TS bindings | **ts-rs** | `=12.0.1` | MIT | test-driven export → a real CI drift gate; no npm codegen step in the build |
| logs | **tracing** + **tracing-subscriber** + **tracing-appender** + own size rotation | `=0.1.44` / `=0.3.23` / `=0.2.5` | MIT | JSON logs, no secret/header capture, bounded file |
| crash dumps | **crash-handler** + **minidumper** (local only) | `=0.8.1` / `=0.11.0` | MIT OR Apache-2.0 | §9.6's choice, still current; no auto-upload |

**Three findings that change decisions rather than confirm them:**

1. **`tower-http` 0.7.0 added a CSRF layer that is exactly §2.3's rule, upstream-maintained.** It
   implements the Go 1.25 `CrossOriginProtection` scheme (`Sec-Fetch-Site`, trusted `Origin` list,
   `Origin`↔`Host` authority fallback). §2.3's "hand-rolled Origin check" should become a layer plus a
   *Host allow-list* (which upstream does not do), not 150 lines of bespoke middleware.
2. **`panic = "abort"` (architecture §3.4) is wrong for `codedond`.** It is right for the UI and helpers, but it
   makes every handler panic a daemon crash, disables `CatchPanicLayer`, and turns a single
   `unwrap()` in agent-written code into "the engine died". Measured cost of the fix: **+412,160 B
   (41 % of the stripped binary)** — this is a trade the document never priced.
3. **The engine's lifecycle can drop the pid/nonce/stale-lock machinery.** A kernel file lock
   (`fs4`) is released on crash, and `codedond stop` should be `POST /v1/shutdown` with the bearer
   token, not a signal or a pid kill. That deletes the whole "stale-lock detection uses the nonce +
   start time, never a bare pid" problem by construction (pid reuse cannot bite a code path that never
   signals a pid).

---

## 1. Method

1. Read §2, §3.2, §8, §14 of `../rebuild-core-architecture.md` and the IPC/Tauri parts of
   `../rebuild-ui-foundation.md`, plus the step-1 evidence record (toolchain and gate conventions).
2. Queried the **crates.io API** for every candidate on 2026-12-02 (`/api/v1/crates/<name>`,
   `/api/v1/crates/<name>/<version>`, `/api/v1/crates/<name>/<version>/dependencies`) for latest stable
   version, publication date, SPDX licence, MSRV, feature list and dependency ranges. Every version
   number in §2 carries this provenance.
3. Read primary sources where the decision hinges on API shape: `tower-http` `CHANGELOG.md` (0.7.0 and
   0.7.1), `docs.rs/tower-http/0.7.1/tower_http/csrf`, `docs.rs/axum/0.8.9/axum/response/sse`,
   `docs.rs/interprocess/2.4.11`, `libsqlite3-sys/build.rs` (FTS5 flags), axum `CHANGELOG.md` on
   `main` (what 0.9 will break).
4. **Measured** the compile-time and binary-size cost of the server candidates on this machine, and the
   `panic` profile trade, with the commands recorded in §3.3 and §4.4.
5. Did not inspect `../scraplibrary` again except where the architecture document already cites it;
   this pass is about *current* components, not the previous implementation.

Host: Windows 11 (NT 10.0.26200), `cargo 1.99.0 (5f94df478 2026-08-27)`, `rustc 1.99.0 (b940084d7
2026-09-28)`, the toolchain path from `scaffold-step1-evidence.md`. Measurements are first-builds in a
fresh `target/` directory with a warm registry cache; they are comparable to each other, not to a CI
cold-cache build.

---

## 2. Version table (crates.io API, fetched 2026-12-02)

### 2.1 Chosen

| crate | latest stable | published | licence | MSRV | role |
| --- | --- | --- | --- | --- | --- |
| `axum` | **0.8.9** | 2026-04-14 | MIT | 1.80 | HTTP router/server |
| `axum-core` (transitive) | 0.5.5 | — | MIT | — | — |
| `tower` | **0.5.3** | 2026-01-12 | MIT | 1.64 | layer composition |
| `tower-http` | **0.7.1** | 2026-08-31 | MIT | 1.65 | csrf · limit · timeout · trace · request-id · catch-panic |
| `tokio` | **1.54.1** | 2026-10-21 | MIT | 1.85 | runtime |
| `tokio-util` | **0.7.20** | 2026-10-09 | MIT | 1.85 | `CancellationToken`, `TaskTracker` |
| `tokio-stream` | 0.1.19 | 2026-07-22 | MIT | 1.71 | SSE stream adapters |
| `futures-util` | 0.3.34 | 2026-08-11 | MIT OR Apache-2.0 | 1.71 | stream combinators |
| `hyper` | 1.13.0 | 2026-11-23 | MIT | 1.63 | HTTP/1.1 engine (via axum) |
| `hyper-util` | 0.1.21 | 2026-09-24 | MIT | 1.85 | UDS/named-pipe server path (later) |
| `http` | 1.6.0 | 2026-12-01 | MIT OR Apache-2.0 | 1.57 | types |
| `http-body-util` | 0.1.5 | 2026-08-12 | MIT | 1.61 | body plumbing |
| `serde` | **1.0.229** | 2026-07-18 | MIT OR Apache-2.0 | 1.56 | wire types |
| `serde_json` | **1.0.154** | 2026-10-11 | MIT OR Apache-2.0 | 1.71 | wire format |
| `serde_path_to_error` | 0.1.20 | 2025-09-15 | MIT OR Apache-2.0 | 1.61 | typed 400s with a field path |
| `tracing` | **0.1.44** | 2025-12-18 | MIT | 1.65 | spans/events |
| `tracing-subscriber` | **0.3.23** | 2026-03-13 | MIT | 1.65 | `fmt` + `env-filter` + `json` |
| `tracing-appender` | **0.2.5** | 2026-04-17 | MIT | 1.63 | non-blocking file writer |
| `rusqlite` | **0.43.0** | 2026-11-15 | MIT | 1.89 | SQLite (SQLite itself: public domain) |
| `libsqlite3-sys` (transitive) | **0.40.0** | 2026-11-11 | MIT | 1.88 | bundles **SQLite 3.54.1** |
| `fs4` | **1.1.1** | **2026-12-02** | MIT OR Apache-2.0 | — | `engine.lock` file lock |
| `atomic-write-file` | 0.3.1 | 2026-08-11 | BSD-3-Clause | 1.85 | atomic `engine.json` / draft-journal replace |
| `subtle` | 2.6.1 | 2024-06-24 | BSD-3-Clause | — | constant-time token compare |
| `zeroize` | 1.9.2 | 2026-11-17 | Apache-2.0 OR MIT | 1.85 | token wipe |
| `getrandom` | 0.4.3 | 2026-06-17 | MIT OR Apache-2.0 | 1.85 | 32-byte token |
| `base64` | 0.23.1 | 2026-08-04 | MIT OR Apache-2.0 | 1.71 | token encoding |
| `uuid` | 1.29.3 | 2026-11-17 | Apache-2.0 OR MIT | 1.89 | v7 request/event ids |
| `clap` | 4.6.10 | 2026-11-24 | MIT OR Apache-2.0 | 1.85 | `serve/status/stop/doctor` |
| `thiserror` | 2.0.21 | 2026-09-23 | MIT OR Apache-2.0 | 1.77 | error types |
| `anyhow` | 1.0.105 | 2026-11-23 | MIT OR Apache-2.0 | 1.68 | binary-level errors |
| `crc32fast` | 1.5.6 | 2026-11-24 | MIT OR Apache-2.0 | 1.63 | draft-journal checksum |
| `ts-rs` | **12.0.1** | 2026-01-31 | MIT | 1.78 | TS bindings from `codedon-api` |
| `schemars` | 1.2.3 | 2026-10-12 | MIT | 1.74 | JSON Schema for **settings only** (§8.3) |
| `crash-handler` | 0.8.1 | 2026-09-25 | MIT OR Apache-2.0 | — | local minidumps |
| `minidumper` | 0.11.0 | 2026-07-20 | MIT OR Apache-2.0 | — | dump writer |
| `tauri-plugin-single-instance` | 2.5.5 | 2026-10-28 | Apache-2.0 OR MIT | 1.90 | app-level single instance (step 6) |

### 2.2 Evaluated and rejected (or deferred)

| crate | latest stable | published | licence | verdict |
| --- | --- | --- | --- | --- |
| `actix-web` | 4.20.0 | 2026-11-17 | MIT OR Apache-2.0 | reject: own Arbiter runtime, not tower-compatible → no `oneshot` contract harness |
| `poem` | 3.1.12 | 2025-07-28 | MIT OR Apache-2.0 | reject: 16-month release gap, not tower-compatible |
| `salvo` | 1.2.1 | 2026-11-17 | Apache-2.0 | reject: active but own middleware model, smallest ecosystem |
| `warp` | 0.4.4 | 2026-11-13 | MIT | reject: filter composition, `server` no longer a default feature, no tower layers |
| `tonic` | 0.14.9 | 2026-10-29 | MIT | reject: needs `protoc`, second IDL beside serde, gRPC has no SSE |
| `async-std` | 1.13.2 | 2025-08-15 | Apache-2.0 OR MIT | **reject: discontinued** (RUSTSEC-2025-0052, 2025-08-27) |
| `smol` | 2.0.2 | 2024-09-07 | Apache-2.0 OR MIT | reject: alive, but not an axum runtime and no structured-concurrency story |
| `sqlx` | 0.9.1 | 2026-11-18 | MIT OR Apache-2.0 | reject: build-time `DATABASE_URL` for `query!`, owns pooling/async SQL, fights single-writer |
| `libsql` | 0.10.0 | 2026-10-13 | MIT | reject: remote/replication-centric; second SQLite lineage |
| `redb` | 5.0.0 | 2026-11-18 | MIT OR Apache-2.0 | reject now (no SQL/FTS5); keep for a future journal |
| `sled` | 0.34.7 | 2021-09-12 | MIT/Apache-2.0 | reject: no release in 5 years |
| `refinery` | 0.10.0 | 2026-10-02 | MIT | reject as runner (S1); licence is clean |
| `rusqlite_migration` | 2.9.0 | 2026-11-23 | **Apache-2.0** | reject as runner (S1); **licence objection in §8.2 is now discharged** |
| `interprocess` | 2.4.11 | 2026-11-30 | 0BSD OR Apache-2.0 | reject: no file-lock module in 2.x; anti-LLM maintainer notice (see §7.6) |
| `fs2` | 0.4.3 | 2018-01-06 | MIT/Apache-2.0 | reject: unmaintained |
| `fd-lock` | 4.0.4 | 2025-03-10 | MIT OR Apache-2.0 | fallback for `fs4`; correct but slower cadence |
| `single-instance` | 0.3.3 | 2021-12-16 | MIT | reject: unmaintained |
| `tower_governor` | 0.8.0 | 2025-08-14 | MIT OR Apache-2.0 | reject: per-IP rate limiting is meaningless with one loopback client |
| `specta` / `tauri-specta` | 1.0.5 / 1.0.2 stable; **2.0.0-rc.28 / rc.29** | 2026-11 | MIT | reject: 2.x is pre-release; contract lives in `codedon-api`, not in Tauri |
| `typeshare` | 1.0.5 | 2026-01-02 | MIT OR Apache-2.0 | reject: CLI-based, no test-driven export/drift gate |
| `tracing-rolling-file` | 0.1.3 | 2025-08-16 | MIT OR Apache-2.0 | reject: single-maintainer, package name not wired for `tracing-subscriber`'s writer trait |
| `rolling-file` | 0.2.0 | 2023-01-14 | MIT/Apache-2.0 | reject: stale |
| `sentry` | 0.49.6 | 2026-11-16 | MIT | reject by default: hosted-service client, network egress from a local engine |
| `memmap2` | 0.9.12 | 2026-10-21 | MIT OR Apache-2.0 | reject for the draft journal (needs `unsafe`, see §8.7) |
| `bson` / `rmp-serde` | 3.1.0 / 1.3.1 | 2025-11-20 / 2025-12-23 | MIT | reject: binary wire for the control plane (see §9.1) |
| `turso` (SQLite rewrite, ex-limbo) | 0.8.4 | 2026-11-20 | MIT | **watch list**, not now (§8.5) |

### 2.3 What is *not* a version question

- `rusqlite` `bundled` compiles the SQLite amalgamation itself, so the *runtime* SQLite version is a
  property of `libsqlite3-sys`, not of the OS. That is the whole argument for `bundled` on a
  two-OS product (§8.2 of the architecture) and it still holds.
- The Tauri version (`2.12.x`) and the UI stack are the UI document's; nothing here changes them.

---

## 3. HTTP/SSE server

### 3.1 Requirement restated from §2.3

Loopback, HTTP/1.1, JSON, bearer token, SSE for events, ~30 route families, 16 MiB/1 MiB body caps, one
error envelope, version prefix, in-process router tests via `tower::ServiceExt::oneshot` (§10 V2), and a
server-side security stack that must **fail before any side effect**. It also has to be *boring*: it is
the surface every CLI/MCP/agent client touches.

### 3.2 Decision

**`axum = "=0.8.9"` with `tower-http = "=0.7.1"`.** Pin both exactly. Reasons, in weight order:

1. **Tower-native.** The architecture's contract-test plan (§10 V2) is built on
   `tower::ServiceExt::oneshot` — the previous engine's proven cheap path. Nothing else in this
   shortlist composes with `tower` layers at all, so choosing actix-web/poem/salvo would force a
   rewrite of the test harness *and* hand-written replacements for every `tower-http` guard below.
2. **The security middleware we need already exists as layers** (§6): `csrf`, `RequestBodyLimitLayer`,
   `RequestBodyDeadlineLayer`, `CatchPanicLayer`, `TraceLayer`, `RequestIdLayer`. With axum, the
   ordering "host → csrf → token → handler" is a `ServiceBuilder` chain, and the same chain is what the
   contract tests exercise.
3. **Tokio-native, hyper 1 underneath.** No second executor, no actor model, no independent HTTP
   implementation to keep patched.
4. **Measured cheapest of the batteries frameworks on this machine** (§3.3): 21.0 s and 1.17 MB
   stripped, versus actix-web's 35.5 s and 4.64 MB and warp's 19.9 s and 1.82 MB.
5. **SSE is first-class** (`axum::response::sse::{Event, Sse, KeepAlive}`), and axum 0.9 (unreleased)
   adds `sse::Event::raw` for fully custom payloads — the roadmap is in the direction we need.
6. **Documentation and community size**: axum is the most-used Rust web framework by download count
   (`637,922,424` all-time, `184,476,698` recent, per the crates.io record), which is the honest
   proxy for "an agent will find an answer".

**Accepted risk, stated up front:** axum's latest release is 2026-04-14 — 7.6 months old as of this
writing — and `main` carries breaking changes queued for 0.9, including a `tower-serve` crate
extraction and a changed `axum::serve` signature [VERIFIED axum `CHANGELOG.md` `# Unreleased`]. This is
a *release-cadence* risk, not an abandonment risk (tokio-rs funds it; the 0.8 line is maintained and
gets security fixes). Mitigation: pin exact, keep the contract suite as the upgrade gate, and budget
the 0.9 migration as one scheduled piece of work (the §9.7 Tauri policy, applied to axum).

### 3.3 Measured: compile time, binary size, dependency count

Command shape, per framework: an empty `target/`, `cargo build --release` of a one-route +
one-SSE-route binary with the default release profile, then `cargo tree --prefix none | wc -l`.

| case | deps in tree | release build | stripped exe |
| --- | --- | --- | --- |
| hyper 1.13 + hyper-util + http-body-util (no router) | 48 | **9.2 s** | 806,912 B |
| **axum 0.8.9 + tokio + tower + tower-http (7 features) + serde + tracing** | **165** | **21.0 s** | **1,173,504 B** |
| warp 0.4.4 (`server`) + tokio + serde_json | 133 | 19.9 s | 1,818,112 B |
| actix-web 4.20.0 + serde + tracing | **354** | **35.5 s** | **4,642,304 B** |

`[MEASURED 2026-12-02, this Windows host, `cargo build --release`, fresh target dir, rustc 1.99.0]`.
Reading: axum's premium over raw hyper is ~12 s of build and ~370 KB once, for routing, extractors,
SSE framing, error mapping and typed state. actix-web costs 14.5 s more build, 3.5 MB more binary and
189 more crates for a hello-world — on a repo where agents rebuild constantly, that is the single most
expensive choice in the table.

### 3.4 Rejections, with the argument that decided it

| candidate | why not, specifically for *this* server |
| --- | --- |
| **actix-web 4.20.0** | Maintained and fast, but it is a second concurrency model (Arbiter) layered on tokio, its middleware is not `tower`, and therefore §10 V2's `oneshot` harness and every `tower-http` guard would be replaced by hand-written equivalents. Measured 1.7× build, 4× binary, 2.1× crates. Winning runtime benchmarks is irrelevant at 30 route families on loopback with one client. |
| **poem 3.1.12** | Good API, but the last release was 2025-07-28 (16 months), it is not `tower`-compatible, and its ecosystem is an order of magnitude smaller. A framework we would be extending ourselves is the wrong trade for a substrate. |
| **salvo 1.2.1** | Very active (2026-11-17) and Apache-2.0, but a bespoke middleware model, own HTTP stack choices, and the smallest community of the four. Same non-`tower` argument as poem, with less maturity. |
| **warp 0.4.4** | It has SSE (`warp::sse`) and graceful shutdown (`bind_with_graceful_shutdown`), but filter composition does not scale to a versioned 30-family API with uniform error envelopes; `Server` moved behind a non-default `server` feature (a small signal of churn); no `tower` layers; measured bigger binary than axum with fewer capabilities. |
| **tonic 0.14.9 (gRPC)** | Requires `protoc` in every dev/CI environment (or a vendored-protoc crate), introduces a `.proto` IDL as a **second source of truth beside the serde types** (directly against W2 "one source of truth"), and gRPC has no SSE. The product's IPC needs *one* JSON+SSE surface to a Tauri shell; RPC buys nothing. Note: tonic services can be nested inside an axum `Router` later if an RPC client ever appears — the choice is not exclusive. |
| **hyper directly** | Measured 9.2 s / 807 KB / 48 crates — and it is what axum already is, minus routing, extractors, typed state, error mapping, SSE framing and the tower ecosystem. Choosing it means writing axum (badly, first). We already take `hyper-util` for the future UDS/named-pipe server path, which is the only place direct hyper is warranted. |
| **axum 0.9 / `tower-serve`** | Not released. `main` shows the breaking list (tower-log no longer default, `Router` fallback merge semantics, `serve` future output, `header_read_timeout` on `serve`, `TCP_NODELAY` on accepted TCP) [VERIFIED axum `CHANGELOG.md`]. Pin `=0.8.9`. |

### 3.5 Cargo features, exactly

```toml
axum = { version = "=0.8.9", default-features = false, features = [
    "http1",         # HTTP/1.1 only; do NOT enable "http2" (loopback, single client, less surface)
    "json",
    "tokio",
    "original-uri",
    "matched-path",  # low-cardinality span field instead of raw URIs
    "tracing",
] }
```

Deliberately **off**: `multipart` (no uploads), `ws` (no WebSocket, §5.4), `macros` (the derive API is
nice but the router is small and explicit; add it only if it demonstrably shortens route tables),
`form`/`query` (all bodies are JSON; `query` is only needed for `/v1/events?topics=` — if the extractor
is used, add `query`).

---

## 4. Runtime

### 4.1 Decision: tokio `=1.54.1`

- It is the only runtime `axum::serve` supports, and the previous engine already standardised on it
  (§2.3 `[PAIR docs/rust-engine.md §Dependencies]`) — so ports carry over with no executor rewrite.
- **async-std is discontinued**, not merely quiet: RUSTSEC-2025-0052 (issued 2025-08-27) states
  "async-std has been discontinued", with no patched versions. On a five-year product this is a hard
  reject regardless of axum.
- smol 2.0.2 is maintained but is not an axum runtime; adopting it would mean smol for the engine and
  tokio for axum (two executors) or hand-rolling the server.
- Windows (`IOCP`) and macOS (`kqueue`) are first-class tokio targets; there is no platform
  behavioural difference we have to design around at the runtime layer.

### 4.2 Features, exactly

```toml
tokio = { version = "=1.54.1", features = [
    "rt-multi-thread", "macros", "net", "signal", "sync", "time", "fs",
] }
# step 5+ adds "process" (jobs/LSP/DAP/ACP children)
# optional diagnostics: "taskdump" (see §10.5)
```

`rt-multi-thread` (not current-thread): the engine's work is bursty IO plus blocking SQLite calls that
go through `spawn_blocking`; a multi-thread runtime keeps SSE timers and health checks responsive while
a large JSON response is serialised. Worker count: leave defaults (one per core, capped by tokio at
512) for v1; tune only if `doctor --threads` shows idle waste.

### 4.3 Structured concurrency and supervision

| need | tool | note |
| --- | --- | --- |
| a set of owned child tasks (watchers, SSE keep-alive, DB flusher) | `tokio::task::JoinSet` | dropping the `JoinSet` aborts the children — the "no orphan tasks" property |
| hierarchical cancel + shutdown signal | `tokio_util::sync::CancellationToken` | child tokens forked from the root; SSE streams select on it |
| "close and await everything" at shutdown | `tokio_util::task::TaskTracker` | `tracker.close(); tracker.wait().await` is the drain barrier |
| a task that must report a panic | `JoinSet::join_next()` returns `Err(JoinError)` with `is_panic()` | the supervisor logs `engine_task_panicked` and decides: restart the task (watchdog/SSE keep-alive) or escalate (writer thread) |

Supervision policy for step 3 is deliberately small: the HTTP server, the event bus, and the log writer
are *not* independently restarted (restarting them has no meaning); the only supervised component is
the future job/LSP/ACP layer (step 5+), which gets a restart-with-backoff policy per child. What step 3
owes step 5 is the *shape*: every long-lived task takes a `CancellationToken` and returns
`anyhow::Result<()>`, so a supervisor can own the `JoinSet`.

### 4.4 Graceful shutdown (the part that is easy to get wrong)

`axum::serve(...).with_graceful_shutdown(signal)` stops accepting and **waits for in-flight
connections to finish**. An SSE connection finishes only when the stream ends, so the naive
implementation hangs forever on the first client. The correct sequence:

```
shutdown cause = CtrlC | SIGTERM(macOS) | POST /v1/shutdown | fatal internal error
 1. stop accepting          axum's .with_graceful_shutdown(fut)
 2. announce                publish SSE event "server_shutdown" {reason, at}
 3. cancel                  root CancellationToken.cancel()  → every SSE stream ends, every task selects out
 4. drain                   TaskTracker.close(); wait() with a 3 s deadline
 5. persist                 write-behind flush → WAL checkpoint(TRUNCATE) → release data-dir lock
 6. clean up                remove engine.json; write clean-shutdown marker; drop lock last
 7. bound it               timeout(3 s, server_future) then abort remaining connections; log if forced
```

Two rules that follow from this and should be in the step-3 gate:
- an integration test that **opens an SSE subscription, then issues `POST /v1/shutdown`, and asserts
  the process exits within 3 s with exit code 0 and a `server_shutdown` event received**;
- a second test that opens an SSE subscription and then `SIGKILL`s the shell-side client and asserts
  the engine exits normally on the next shutdown (no stuck connection).

### 4.5 Windows/macOS behavioural notes

| topic | Windows | macOS |
| --- | --- | --- |
| signal | `tokio::signal::ctrl_c` → CTRL_C_EVENT/CTRL_BREAK; SIGTERM does not exist | SIGTERM + SIGINT both available |
| GUI-spawned daemon | the Tauri shell spawns `codedond` with no console: Ctrl+C never arrives, and parent death sends **nothing** — so signals are for developers/CI only | same for a `.app`-spawned child |
| canonical stop | `codedond stop` → `POST /v1/shutdown` (authenticated). Signals are a convenience, never the contract | same |
| orphan daemon | possible if the shell is uninstalled/killed permanently → step 3 must add an **idle exit**: no connected client for 30 min *and* no running job/session → exit 0 with `idle_timeout` (see proposed edit E7) | same |
| firewall prompt | loopback traffic is not filtered by Windows Defender Firewall, so a `127.0.0.1`-only bind does not raise the "allow access" prompt that a wildcard bind can | the macOS firewall prompt applies to listening sockets that accept external connections; a loopback-only bind is not one |

### 4.6 Measured: `panic` profile trade (a proposed change, §14 E8)

Same axum binary, the repo's release profile (`lto = "fat"`, `codegen-units = 1`, `strip = "symbols"`):

| `panic` | build | stripped exe |
| --- | --- | --- |
| `unwind` | 23.8 s | **1,009,152 B** |
| `abort` | 22.4 s | **596,992 B** |

`[MEASURED 2026-12-02, this host, fresh target dir]`. `abort` saves **412,160 B (41 %)** on this binary
and ~1.4 s of build. With `panic = "unwind"`, a panicking handler only kills its own task (tokio
contains it in the `JoinHandle`) and `CatchPanicLayer` can answer with the standard error envelope; with
`abort`, the whole daemon dies and every in-flight agent turn/job/SSE stream is lost and must be
reconciled as interrupted. For the *engine* that trade is backwards: availability is the product
promise (§2.4 "an agentic IDE's worst failure is losing work the user believes is running"). Proposal:
drop `panic = "abort"` from the workspace release profile (it stays a defensible choice for a future
single-window helper with no state), accept ~0.4 MB, and add `CatchPanicLayer` to the router.

---

## 5. Transport

### 5.1 Decision: keep two-hop, loopback HTTP/1.1 + JSON + SSE

The architecture's §2.3 decision survives this pass unchanged. What this pass adds is the *validation*
the brief asked for, and three refinements.

**Why the two hops still hold (re-checked against the Tauri decision):**
- The webview origin is `tauri://localhost` / `http://tauri.localhost`; a direct webview→engine client
  would need the token in JS (XSS ⇒ full engine access), CORS, and a webview-specific `Origin`
  exception in the CSRF rule. The shell as the only engine client keeps the rule "no `Origin`, no
  CORS, no browser in the auth path".
- **New argument, from SSE itself:** a browser `EventSource` cannot send an `Authorization` header. A
  webview-native SSE client would have to put the token in the query string (logged by every proxy and
  every request log) or use a cookie (a CSRF surface the architecture deliberately does not have).
  Because the SSE consumer is Rust (`reqwest`), the shell can send `Authorization` **and** control
  `Last-Event-ID` explicitly. The two-hop model is what makes SSE clean.
- The engine must serve CLI/`codedon-mcp`/agents with no window (P1), so "Tauri IPC only" is not an
  option even in principle.

### 5.2 SSE contract (step 3 must implement, step 5 extends)

| concern | decision |
| --- | --- |
| framing | `GET /v1/events?topics=a,b` → `text/event-stream`, each event `id: <u64>\nevent: <type>\ndata: <json>\n\n` |
| id | monotonic `u64` **per engine run**, assigned at publish; exposed as `Last-Event-ID` |
| ring | **single** bounded ring for all topics (not per-topic rings): max 4,096 entries **and** max 32 MiB total, evict oldest by either bound. Per-topic rings were in §2.3; one ring with a topic tag is simpler, still bounded, and lets a lagging client resume across topics. Deviation is a doc edit (E3). |
| replay | on connect, read `Last-Event-ID`; if the id is in the ring, replay from the next entry then go live; if it is **older than the ring**, emit `event: gap data: {"reason":"replay_window_exceeded","oldest_id":N}` then go live; if it is **newer than our newest** (engine restarted), emit `event: gap data: {"reason":"engine_restarted"}` then live |
| backpressure | `tokio::sync::broadcast` capacity 4096; a `Lagged(n)` receiver emits `event: gap data: {"reason":"dropped","dropped":n}` and continues. Slow consumers are dropped-and-told, never silently starved (the §2.3 rule) |
| payload bound | 64 KiB per event, enforced at publish (a producer that exceeds it gets a typed `event_too_large` error, never truncation) |
| heartbeat | `KeepAlive::new().interval(15 s).text("ka")`; first event carries `retry: 3000` |
| compression | **never** compress SSE (buffering breaks streaming); `tower-http`'s compression skips SSE by default, and we do not enable compression at all |
| shutdown | `server_shutdown` event then stream end (§4.4) |
| authentication | the events route is behind the token layer, like every other route except `/v1/health` |

### 5.3 Verdicts on the alternatives

| transport | verdict |
| --- | --- |
| WebSocket | **reject.** SSE covers server→client; client→server is ordinary POST; a second transport is a second auth path and a second error vocabulary. axum's `ws` feature would also pull `tokio-tungstenite` 0.29 for no product gain. |
| Named pipe (Windows) / Unix domain socket (macOS) | **defer, do not reject.** Add as an *additional binding* for same-user tools (CLI, `codedon-mcp`) with the same wire format, after step 3 ships TCP. No crate needed: `tokio::net::UnixListener` (Unix) and `tokio::net::windows::named_pipe::NamedPipeServer` (Windows), served through `hyper_util` + `TokioIo` with `http1::Builder`. SSE works over both. One documented exception: a UDS/named-pipe request has no `Host`, so the Host guard must treat "transport = local socket" as an explicit allow case, not as a bypass. |
| Tauri IPC only | **reject** (P1): no headless client surface; the engine must outlive the UI. |
| gRPC / tonic | **reject** (§3.4). |
| Custom framing on TCP | **reject** (§2.3): no curl/xh, no existing test harness, a hand-written parser as an attack surface. |

### 5.4 Binary frames for the terminal — no, and here is why it is already decided

Terminal bytes never cross this hop. The shell talks **binary-v1 frames to `codedon-terminald`
directly** (§2.1 diagram, §5.3), and the engine talks to terminald for snapshots/lifecycle only. That is
the whole point of terminald having its own protocol: PTY output is high-volume, binary and latency
sensitive, and JSON+SSE is the wrong shape for it. Consequences for step 3:
- no binary content type, no base64 streaming path, no chunked upload;
- the only "binary-ish" payload the engine carries is a terminal *snapshot* (text) and file content
  (encoding-detected, delivered as text or as a streamed read in step 5);
- if a future headless client needs raw terminal output, it connects to terminald, not through the
  engine. Record this so nobody adds a `/v1/terminal/bytes` route later.

### 5.5 Loopback binding rules

- bind `127.0.0.1:0` (ephemeral), never `localhost` (resolves to `::1` and/or `127.0.0.1`
  non-deterministically → two sockets or a silent IPv4-only), never `0.0.0.0` (a network listener is
  explicitly out of scope and would trip the Windows Firewall prompt).
- do not listen on `::1` in v1; the Host allow-list therefore contains exactly `127.0.0.1:<port>` and
  `localhost:<port>`.
- HTTP/1.1 only (`http1` feature, no `http2`), no TLS: on loopback the token is the authentication and
  a self-signed certificate would add a trust-root problem with zero security gain (a same-user process
  can already read the token; TLS protects against network attackers who cannot reach a loopback
  socket).
- `SO_REUSEADDR` is not needed; do not set it (a second engine must fail, not share).

---

## 6. Security middleware

### 6.1 The layer order (the order *is* the security property)

Outside → inside, all of it applied before any handler runs:

```
RequestIdLayer (uuid v7)                     ← so every log line has an id
TraceLayer (no headers)                      ← never logs Authorization
CatchPanicLayer                              ← 500 with the error envelope (requires unwind, §14 E8)
RequestBodyLimitLayer(16 MiB)                ← transport-level cap, typed 413 payload_too_large
RequestBodyDeadlineLayer(30 s)               ← NEW in tower-http 0.7: total body deadline, not idle
TimeoutLayer(120 s → 408)                    ← per-request; NOT applied to /v1/events
ConcurrencyLimitLayer(64)                    ← our own shell bugs must not fork-bomb the DB writer
host_guard  (custom, ~40 lines)              ← Host ∈ allow-list else 403, before auth
CsrfLayer   (tower_http::csrf)               ← Origin / Sec-Fetch-Site policy, 403 before auth
token_auth  (custom, ~50 lines, subtle)      ← bearer, constant-time, else 401
→ /v1 router
```

Why this order: §2.3 requires a foreign `Origin` to be a 403 **before** auth or side effects, so CSRF
sits outside auth; the Host guard sits outside CSRF because CSRF trusts the `Host` it is given
(upstream's own "deployment caveat"), and DNS rebinding is a Host problem; request-id and tracing sit
outside everything so even rejected requests are logged with an id.

### 6.2 `tower-http::csrf` — the finding

`tower-http` 0.7.0 added a `csrf` module implementing the scheme introduced in **Go 1.25**
(`net/http.CrossOriginProtection`), which allows a request iff any of: the method is GET/HEAD/OPTIONS;
`Origin` byte-for-byte matches an allow-listed trusted origin; `Sec-Fetch-Site` is `same-origin` or
`none`; **neither** `Sec-Fetch-Site` nor `Origin` is present; or the `Origin`'s authority matches the
request's effective host. Otherwise **403**, with the `ProtectionError` attached to the response
extensions so outer layers can distinguish explicit rejections from conservative ones
[VERIFIED docs.rs/tower-http/0.7.1/tower_http/csrf].

Mapping to §2.3: the doc's rule is *"`Origin` must be absent (non-browser clients); if an `Origin` is
present it must be same-origin with `Host`, else 403 before auth"* — that is rule 4 plus rule 5 plus the
safe-method rule, exactly. Adopting the layer replaces ~120 lines of bespoke middleware with a tested,
upstream-maintained policy; the only thing it does **not** do is a Host allow-list, which is why
`host_guard` stays custom.

Config: `CsrfLayer::new()` with **no** trusted origins (there is no browser client to trust), default
rejection response replaced by our error envelope via `with_rejection_response` so a rejected request
still returns `{error:{code:"cross_origin_rejected",...}}`. A `Sec-Fetch-Site: same-origin` POST is
allowed by upstream — harmless here, because nothing browser-shaped can hold the token; document it
rather than fork the layer.

### 6.3 Token: file, mode, comparison, lifetime

| aspect | decision |
| --- | --- |
| generation | 32 bytes from `getrandom` (OS CSPRNG), base64url without padding (43 chars) |
| storage | inside `<data-dir>/engine.json` (mode `0600` on Unix), written with `atomic-write-file` before `serve()` |
| Windows | `0600` has no meaning; `%LOCALAPPDATA%\codedon` is per-user ACL'd by inheritance (user + SYSTEM + Administrators), which is the same trust boundary as `0600` on Unix. Create files with default DACL and document it; an explicit DACL is optional hardening via `windows-sys` (not v1) |
| comparison | `subtle::ConstantTimeEq` over the decoded bytes; length mismatch is a fast reject (length is not secret) |
| in memory | `SecretToken` newtype: `Debug` prints `SecretToken(…)`, zeroized on drop (`zeroize`), never `Serialize`, **never** formatted into a log or an error message |
| rotation | a new token on every engine start (written before serve; the old one dies with the process) |
| transport | `Authorization: Bearer <token>` only. Not a query parameter (log/Referer leakage), not a cookie (CSRF surface we do not have) |
| health | `GET /v1/health` is the only unauthenticated route and returns **only** `{ok, api:{major,minor}}` — no pid, no port, no exec path, no nonce, no token file state. Anything useful (`whoami`, `diagnostics`) requires the token |
| failure accounting | count failures in a window; after 10 in 60 s respond with a 250 ms delay and log `security.auth_failed` at `warn`. No lockout: the only legitimate client is the shell, and a 256-bit token cannot be guessed, so this is a resource guard, not a lockout |

### 6.4 `tower-http` vs `axum-extra` vs custom — the comparison the brief asked for

| need | tower-http 0.7.1 | axum-extra 0.12.6 | custom |
| --- | --- | --- | --- |
| CSRF/Origin | **`csrf` layer (new in 0.7)** | — | ~120 lines, and it is security code we would own forever |
| body size | `limit::RequestBodyLimitLayer` | — | trivial but redundant |
| body deadline | **`timeout::RequestBodyDeadlineLayer` (new in 0.7)** | — | hard: a slowloris-safe total deadline needs body-wrapper plumbing |
| per-request timeout | `timeout::TimeoutLayer::with_status_code` | — | — |
| panic → 500 | `catch-panic::CatchPanicLayer` | — | — |
| tracing spans | `trace::TraceLayer` | `tracing` feature (thin) | — |
| request id | `request-id` | — | — |
| typed `Authorization` header | — | `typed-header` | 10 lines over `HeaderMap` |
| Host allow-list | — | — | **must be custom** (upstream has none) |
| bearer check | — | — | **must be custom** (needs our `SecretToken` + constant-time + audit log) |

Conclusion: take `tower-http` (7 features), **do not add `axum-extra`** (it would be a dependency for a
typed header extractor we can write in 10 lines), write exactly two small middlewares
(`host_guard`, `token_auth`).

### 6.5 Limiting: what and why

| limit | value | rationale |
| --- | --- | --- |
| request body | 16 MiB | §2.3 |
| body deadline | 30 s total | a same-user process could otherwise trickle a body forever; `RequestBodyDeadlineLayer` is the fix that `tower-http` 0.6 did not have |
| whole-request timeout | 120 s (408) | long enough for a large file write, short enough to bound a stuck handler |
| concurrent requests | 64 | the real resource limit; a runaway UI/shell loop must not queue thousands of statements against one SQLite writer |
| SSE subscribers | 8 concurrent | the shell has one; the cap stops a fork bomb from holding 4,096-slot broadcast receivers |
| event payload | 64 KiB | §2.3 |
| per-file write | 1 MiB | enforced in `codedon-core`, not at the transport |
| auth failures | 10/60 s → 250 ms delay | §6.3 |

**Rejected:** `tower_governor`/`governor` (a keyed, stateful rate limiter keyed by peer IP is
meaningless when there is exactly one peer and the threat model is "same OS user"; it adds a layer,
a clock abstraction and a config surface for no gain); connection limits via `axum-server` (not
needed — `ConcurrencyLimitLayer` plus the OS backlog covers it).

### 6.6 Residual risks stated honestly

- **A same-user process can read `engine.json` and therefore the token.** This is the documented
  single-user boundary (§15 R11), not a bug. Mitigations: per-user data dir, `0600`, token rotation,
  no network listener. It is *not* an auth boundary against the OS user.
- **axum 0.8.9 does not set hyper's `header_read_timeout` on `serve`** — that arrives in 0.9
  [VERIFIED axum `CHANGELOG.md` `# Unreleased`]. A slowloris *header* attack from a same-user process is
  therefore possible today. It is a resource nuisance, not a data risk (no auth bypass, no side
  effect); if it becomes real, either take `axum 0.9` when released or serve through `hyper_util` with
  `http1::Builder::header_read_timeout`. Recorded as `[UNVERIFIED — discharge at step 3 by test: 100
  half-open sockets must not prevent shutdown]`.

---

## 7. Single instance, lock, pid, exit 20

### 7.1 Decision

| concern | decision |
| --- | --- |
| exclusion | `fs4 1.1.1` exclusive file lock on `<data-dir>/engine.lock`, held for the process lifetime (`try_lock_exclusive` on a `std::fs::File`) |
| loser | prints one stderr line naming the owner (from `engine.json`), then `std::process::exit(20)` — the terminald convention (§2.5), unchanged |
| winner | bind, write `engine.json` atomically, `serve()` |
| stale lock | **impossible by construction**: the OS releases the lock when the process dies. No nonce, no start-time comparison, no "is this pid still that process" check |
| pid record | `engine.json.pid` is **informational** (diagnostics, support bundles). No code path signals or kills it |
| `codedond stop` | `POST /v1/shutdown` with the bearer token; the engine runs the §4.4 sequence and exits **0** |
| `codedond status` | read `engine.json`, `GET /v1/health` (no auth) for liveness; with the token, `GET /v1/whoami` for details. Exit 0 = running, 3 = not running (chosen to match the receipt CLI's habit of meaningful exit codes; 20 stays reserved for "endpoint occupied") |
| `codedond doctor` | prints resolved data dir, lock state, discovery file validity, port, api version, DB `user_version`, log path, crash dir, volume type (local/remote); never the token; exit 0 |
| app-level | `tauri-plugin-single-instance` 2.5.5 (unchanged from §2.5) |

### 7.2 Why this is better than the document's `CreateFileW`/nonce design

The document's plan (a) `CreateFileW` with `FILE_FLAG_DELETE_ON_CLOSE` + share-deny on Windows, (b)
`flock`/`fcntl` on macOS, (c) a pid record with `{pid, started_at, nonce, exec_path, data_dir}` and
stale detection using the nonce + start time "never a bare pid (pid reuse is real)". Steps (a) and (b)
are exactly what `fs4` does behind one safe API; step (c)'s complexity exists only because the design
also wants to *signal* a pid. Remove the pid-signalling (stop = authenticated HTTP) and the nonce
becomes dead weight: the lock is authoritative, and `engine.json` is a discovery hint whose only
consumer verifies liveness over HTTP. Fewer unsafe/platform blocks for a `codedon-platform` crate that
also has to stay `unsafe_code = "forbid"`-clean (§3.4), fewer failure modes for agents to get wrong.

### 7.3 `engine.json` (discovery file)

```json
{
  "pid": 12345,
  "port": 51892,
  "token": "<43-char base64url>",
  "nonce": "0193abcd-...",
  "api": { "major": 1, "minor": 0 },
  "started_at": "2026-12-02T11:22:33.123Z",
  "build": { "version": "0.1.0", "commit": "…", "profile": "release" },
  "data_dir": "C:\\Users\\…\\AppData\\Local\\codedon",
  "transport": "tcp",
  "schema": { "db_user_version": 3 }
}
```

Written atomically (`atomic-write-file`, same directory, fsync, rename), **after** bind, **before**
serve; removed on clean shutdown. `0600` on Unix; per-user inherited ACL on Windows.

### 7.4 Platform notes

- `fs4` uses `LockFileEx` on Windows and `flock`/`fcntl` on Unix (via `rustix`), so the same code path
  covers both. A leftover `engine.lock` file is harmless and needs no cleanup (that is the point).
- On a network share, file locking is unreliable — but §8.2 already refuses a network data dir, so the
  lock inherits that guarantee. Order the checks: **volume type first, then lock**.
- Antivirus/OneDrive touching `engine.json` is harmless (it is read on demand, never watched).
- Two data dirs = two engines: allowed and intentional (per-profile). The lock is per data dir.

### 7.5 Exit codes (step 3 contract)

| code | meaning |
| --- | --- |
| 0 | clean shutdown (including `stop`) |
| 1 | fatal startup error (bad config, DB from newer version, migration checksum mismatch, non-local data dir) |
| 20 | another engine owns this data dir (`endpoint occupied`) |

### 7.6 Rejected: `interprocess`

`interprocess` 2.4.11 is well maintained and its local-socket module is genuinely good, but:
1. **2.x has no file-lock module** (modules are `local_socket`, `unnamed_pipe`, `os`, `bound_util`,
   `error`) [VERIFIED docs.rs/interprocess/2.4.11], so it does not solve the `engine.lock` problem at
   all;
2. the transport it *does* solve is already covered by `tokio`'s stable `UnixListener` and
   `windows::named_pipe` with no extra dependency;
3. the crate carries an explicit **anti-LLM notice** from its sole maintainer, stating he will refuse
   to cooperate with LLM users. It does not restrict *use*, but it is a real support-relationship
   hazard for a repository whose code will be largely agent-written: bug reports and patches from this
   project would not be welcome. Recorded because it is exactly the kind of non-technical risk the
   architecture document's licence/supply-chain section cares about.

`fd-lock` 4.0.4 is the fallback if `fs4` disappoints (same primitives, slower cadence). `fs2` is
unmaintained since 2018 and must not be used even though a lot of older code does.

---

## 8. Storage

### 8.1 Decision

**`rusqlite = "=0.43.0"` with `bundled`; hand-rolled migrations; one writer thread; WAL.** The
architecture's S1 stands, with three refinements (FTS5 confirmation, an exact pragma set, and a
non-mmap draft journal).

### 8.2 Why rusqlite + bundled, in evidence

- **`bundled` compiles SQLite 3.54.1 from the amalgamation** inside `libsqlite3-sys` 0.40.0 (bundled
  "is currently SQLite 3.54.1 (as of rusqlite 0.43.0 / libsqlite3-sys 0.40)") `[PAIR rusqlite docs]`,
  so Windows and macOS cannot disagree about version, JSON1, WAL behaviour or FTS5 — the §8.2
  argument, still exactly right.
- **FTS5 is compiled in.** `libsqlite3-sys/build.rs`, in the bundled branch, sets
  `-DSQLITE_ENABLE_FTS5`, `-DSQLITE_ENABLE_FTS3`, `-DSQLITE_ENABLE_FTS3_PARENTHESIS`,
  `-DSQLITE_ENABLE_JSON1`, `-DSQLITE_ENABLE_RTREE`, `-DSQLITE_ENABLE_STAT4`,
  `-DSQLITE_ENABLE_COLUMN_METADATA`, `-DSQLITE_ENABLE_DBSTAT_VTAB`,
  `-DSQLITE_ENABLE_API_ARMOR`, `-DSQLITE_ENABLE_LOAD_EXTENSION=1`
  [VERIFIED raw `libsqlite3-sys/build.rs`, 2026-12-02]. **This means step 4's storage choice already
  carries step 8's index** — there is no separate FTS engine to add, and `codedon-index` can be a thin
  schema + query layer over the same SQLite (or its own `.codedon/index/code.db`, per §8.1).
- **Crash safety is the best-tested in the field**, on both target OSes, and gets tested by the step-4
  gate itself (`TerminateProcess` / `kill -9` and reopen).
- **Licence-clean**: rusqlite MIT, SQLite public domain. Nothing to add to `deny.toml` for this.
- **One file, no server, no port, no daemon** — which is the whole point of a desktop product.
- **`VACUUM INTO`** (SQLite ≥ 3.27, so 3.54 has it) gives an atomic snapshot for pre-migration backups
  without closing the DB or copying a WAL mid-flight.

Costs, stated: bundled compilation needs a C compiler (`cc`) on both OSes — present in both CI images;
first build is slower and cannot be cached by rust-cache as well as pure Rust; the amalgamation is a
large file that endpoint protection may scan on first build (one-time, local). Bundle growth is
measured in §8.8.

### 8.3 Candidates and rejections

| candidate | verdict |
| --- | --- |
| **rusqlite 0.43.0 (bundled)** | **chosen** (§8.2) |
| sqlx 0.9.1 | **reject.** (a) `query!`/`query_as!` are compile-time checked against a live `DATABASE_URL` or a checked-in `.sqlx` offline cache — a build-time DB/network dependency that an agent-run build must not need, and a second thing to keep in sync; (b) it owns a connection pool and async SQL, which makes "which thread writes" implicit — the opposite of the explicit single-writer design this document needs for throughput and for crash reasoning; (c) it adds `sqlx-core`/`sqlx-macros`/driver machinery and drags MSRV to 1.94 for features we do not use (no Postgres in this product; P9 says single-user, no hosted mode); (d) migrations are fine but our checksum + refuse-newer semantics are specific. Note: sqlx 0.9 now has a `sqlite-bundled` feature, so the *packaging* objection to sqlx is gone — the rejection is about control, not bundling. |
| libsql 0.10.0 | **reject.** MIT and active, but the crate is built around remote/replication/hrana/encryption; embedded-only use is not its centre of gravity. Worse, its rewrite (`turso`, ex-limbo) is a *new* SQLite implementation, so "FTS5 works" is a compatibility promise we would have to verify per release — and the index depends on FTS5 being bug-for-bug SQLite. |
| redb 5.0.0 | **reject for now.** Best-in-class pure-Rust embedded KV (MIT/Apache, 5.0.0 on 2026-11-18), ACID, no C toolchain — but no SQL and no FTS5, so the index becomes a hand-rolled inverted index and the product ships two storage engines. Reconsider if SQLite write amplification on the event/journal path ever becomes measurable, or for a dedicated crash-draft store. |
| sled 0.34.7 | **reject.** No release since 2021-09-12; a five-year-old "beta" storage engine is not where the product's data lives. |
| refinery 0.10.0 / rusqlite_migration 2.9.0 | **reject as the runner** (S1), but see §8.5: the document's stated reason (licensing `[UNVERIFIED]`) is now void, so the remaining reason must be stated honestly: we need `schema_migrations(version, name, applied_at, checksum)`, a refuse-newer check, a pre-migration `VACUUM INTO`, and a per-migration fixture test — that is ~150 lines we want to read. Both crates are clean: refinery MIT, rusqlite_migration **Apache-2.0** (fine under the allow-list). |
| `turso` (ex-limbo) 0.8.4 | **watch list.** A from-scratch SQLite rewrite in Rust, MIT, 0.8.4 on 2026-11-20 — the most interesting thing in this space. Not now: FTS5 compatibility, WAL semantics and crash behaviour are exactly the three things a 0.x rewrite is still earning, and the index depends on all three. Re-evaluate at 1.0 with the code-index goldens as the gate. |
| `tokio-rusqlite` 0.10.0 / `deadpool-sqlite` 0.15.0 / `r2d2_sqlite` 0.38.0 | **not now.** All three are reasonable ways to get a connection off the async thread; a hand-rolled writer thread + bounded read connections is ~200 lines, is the thing the doc's "write-behind / single-writer lease" actually needs, and stays testable without a runtime. Revisit if the actor gets hairy. |

### 8.4 Pragmas (exact, in open order)

```sql
PRAGMA journal_mode = WAL;          -- returns "wal"; verify, do not assume
PRAGMA synchronous  = NORMAL;       -- writer thread raises to FULL for Tier-0 batches (§8.6)
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;
PRAGMA wal_autocheckpoint = 1000;   -- pages; ~4 MiB at 4 KiB pages
PRAGMA temp_store   = MEMORY;
PRAGMA cache_size   = -16000;       -- 16 MiB
PRAGMA trusted_schema = OFF;        -- no schema-defined functions (defence against malicious schema)
PRAGMA defensive     = ON;          -- reject writes to shadow tables, etc.
-- macOS only:
PRAGMA fullfsync     = ON;          -- F_FULLFSYNC: fsync alone does not flush the drive cache on macOS
```

Reader connections additionally: `PRAGMA query_only = ON;` and `SQLITE_OPEN_READ_ONLY` flags.

`trusted_schema = OFF` + `defensive = ON` matter because the DB file lives in a user-writable directory:
a malicious same-user process could otherwise plant views/triggers. They cost nothing for our schema.

### 8.5 Migrations (hand-rolled runner, as decided)

```
migrations/0001_init.sql …            -- forward-only, one transaction each
schema_migrations(version INTEGER PRIMARY KEY, name TEXT NOT NULL,
                  checksum TEXT NOT NULL, applied_at INTEGER NOT NULL)
PRAGMA user_version = <max version>   -- kept in sync for cheap external checks and for doctor
```

Rules, each with a test in step 4:
1. fresh DB → apply all migrations in order, in one transaction each, verifying `journal_mode` stays
   `wal` across a restart;
2. `user_version` **newer** than the binary → refuse to start with error code `db_from_newer_version`
   and a "quit and update" hint (exit 1);
3. checksum of an already-applied migration differs from the shipped file → refuse to start
   (`db_migration_modified`) — this is the failure mode hand-rolling must not silently allow;
4. before applying any migration above the current version, `VACUUM INTO
   <data-dir>/backups/codedon-pre-<from>-to-<to>-<ts>.db`, keep the last 2;
5. a failed migration rolls back and the engine refuses to start (never half-migrated);
6. fixture tests: a DB created at version N-1, opened by the new binary, asserts both the rows and
   `user_version`.

### 8.6 Single writer, write-behind, Tier-0 commits

```
async side ──submit(Batch)──► bounded mpsc (1024) ──► writer std::thread
                                                       one rusqlite::Connection
                                                       transactions, coalescing
readers  ──spawn_blocking / dedicated read conns──►  SQLITE_OPEN_READ_ONLY + query_only
```

- **Reads** use their own read-only connections (WAL allows concurrent readers with one writer). A small
  pool (4) is enough; `spawn_blocking` around each query, never a `Mutex<Connection>` shared with the
  writer.
- **Writes** are batches: a batch has a `kind` (`State`, `Documents`, `Tier0`) and a deadline. `State`
  coalesces at 250 ms, `Documents` at 500 ms (§8.2 of the architecture), `Tier0` (agent queue item,
  receipt seal, `audit_log`) commits immediately and **before** the caller's callback resumes.
- **Tier-0 durability**: `synchronous` is per-connection, so the writer thread sets
  `PRAGMA synchronous = FULL` before a Tier-0 transaction and back to `NORMAL` after. That preserves the
  document's "Tier-0 work commits before callbacks" rule on one connection, with no second writer.
- **Flush barriers**: `flush().await` is honoured on window hide, app deactivate, quit, and before any
  engine call that could observe the DB.
- **Close**: drain the channel, `flush()`, `PRAGMA wal_checkpoint(TRUNCATE)`, write the clean-shutdown
  marker, join the thread, drop the lock last.

### 8.7 Crash-draft journal (S4) — change from the document: **no mmap**

The document says "an mmap'd typed-text journal". Two problems: (a) `[workspace.lints] unsafe_code =
"forbid"` means `memmap2::MmapMut::map_mut` is not available to `codedon-storage` without a written
exception; (b) a per-buffer draft is small (kilobytes to a few MiB) and written on a debounce, so mmap
buys nothing but a SIGBUS failure mode on a truncated file.

Format instead: `<data-dir>/drafts/<buffer-id>.draft` =
`magic "CDR1" | u16 version | u16 flags | u32 len | u32 crc32 | UTF-8 payload`, written
temp → `write_all` → `fsync` → `rename` (`atomic-write-file`). Debounce 750 ms plus a flush on hide/quit.
Recovery: verify crc32, then offer restore; on mismatch discard the whole file (never a partial
restore). This is safe-only code, unit-testable, and gives the step-4 `TerminateProcess` gate something
deterministic to assert.

### 8.8 Measured: what `bundled` costs, and that FTS5 is really there

Two binaries built on this host with the same profile as the repo (`lto = "fat"`, `codegen-units = 1`,
`strip = "symbols"`, `panic = "unwind"`), differing only in `rusqlite`:

| case | deps in tree | release build | stripped exe |
| --- | --- | --- | --- |
| same deps **without** `rusqlite` | 39 | 9.8 s | 114,688 B |
| **with** `rusqlite 0.43.0` `bundled` | 53 | 19.4 s | **1,793,536 B** |

`[MEASURED 2026-12-02, this Windows host, fresh target dir]`: bundled SQLite costs **+14 crates,
+9.6 s of first build and ≈1.68 MB of stripped binary** (FTS5, FTS3, JSON1, RTREE, STAT4, column
metadata and API armour all compiled in, per the build flags in §8.2). That is the right price for
"the index exists and behaves identically on both OSes"; it is also why the amalgamation must stay out
of the hot edit loop (it is a dependency, rebuilt only when the crate graph changes).

**FTS5 was verified from the built binary, not from docs.** The harness opened a real connection and
printed `sqlite_version()` = **3.54.1** and
`select count(*) from pragma_compile_options where compile_options like '%FTS5%'` = **1**
(`[MEASURED]`). Step 4 keeps that as an assertion plus a real
`CREATE VIRTUAL TABLE … USING fts5(...)` + `MATCH` round-trip, so a future `libsqlite3-sys` build-flag
change cannot silently remove the index engine.

### 8.9 WAL and non-local volumes

WAL needs shared memory (`-shm`) and does not survive SMB/OneDrive/redirected-AppData semantics
reliably. §8.2 already requires detection; the step-4 order of operations must be:

1. resolve the data dir; 2. detect the volume type (Windows: `GetDriveTypeW` == `DRIVE_REMOTE`, or
`GetVolumeInformationW` filesystem; macOS: `statfs.f_fstypename` / `f_mntfromname`) and refuse with
`data_dir_not_local` **before** opening the DB or taking the lock; 3. lock; 4. open; 5. `journal_mode =
WAL` and verify it returned `wal` (a silent fallback to `delete` on some network FS is a bug we must
catch, not tolerate).

---

## 9. Serialization and the API contract

### 9.1 Wire format: JSON

`serde 1.0.229` + `serde_json 1.0.154`. Reasons: the doc's debuggability claim is real (`curl`, `xh`,
a test harness, the shell's `reqwest`), 16 MiB caps make size a non-issue on loopback, and JSON is the
only format the generated TS types and the SSE event stream can share without a second codec.

Two details that matter for the contract suite:
- **do not enable `serde_json/preserve_order`** — the default `Map` is a `BTreeMap`, so goldens are
  byte-stable regardless of struct field order; enabling `preserve_order` would make goldens depend on
  declaration order.
- enable `serde_path_to_error` in the JSON extractor (axum's `json` feature already uses it) so a bad
  body answers `400` with `details.field = "workspace.id"` instead of "invalid JSON".

**Rejected for the control plane:** `rmp-serde` (MessagePack) and `bson` — binary wire kills the
`curl` claim, needs a second golden harness, and buys bytes we do not need at 16 MiB. Falsifier: a
measured case where JSON serialisation dominates a hot path (e.g. a 5k-file tree response) — then a
`application/x-msgpack` variant behind a feature, with goldens, not a swap.

### 9.2 TS bindings: `ts-rs 12.0.1`

- `#[derive(Serialize, Deserialize, TS)] #[ts(export)]` on `codedon-api` types; export driven by a
  **test**, not a CLI: `cargo test -p codedon-api --features ts-bindings export_bindings` writes into
  `apps/codedon/src/lib/bindings/` (ts-rs's documented export flow). That is the drift gate:
  `git diff --exit-code apps/codedon/src/lib/bindings/` in CI.
- Features: `["serde-compat", "format", "uuid-impl"]` (`serde-compat` respects serde renames, which the
  wire contract uses; `format` for readable output; `uuid-impl` for id newtypes — verify at step 2/3
  whether ids are `uuid::Uuid` or string newtypes before enabling).
- Also generate `codedon-api`'s error-code vocabulary as a TS **union of string literals**, so a new
  code cannot be handled in the UI without the compiler noticing.
- `tsc --noEmit` in CI (TypeScript 7.0.2 is current, per npm registry; pin the exact version) so the
  generated code cannot rot.

**Rejected:** `typeshare` (CLI-driven, no test-integration; the export flow is the drift gate we need);
`schemars` + `json-schema-to-typescript` for *IPC* (two-step, adds an npm codegen tool to the build,
and JSON Schema is a lossy round-trip for Rust enums — but `schemars` stays for the **settings JSON
Schema** in §8.3, which is exactly what it is good at); `specta` 2.0.0-rc.28 / `tauri-specta`
2.0.0-rc.29 (pre-release, and the contract does not live in Tauri commands).

### 9.3 Contract drift: four gates

1. `git diff --exit-code bindings/` after regenerating (catches a Rust type change with no TS update).
2. serde round-trip goldens in `codedon-api/contract/` (request + response + event fixtures).
3. schema-diff job: additive-only minor changes; any removal/rename fails without a version bump.
4. `tsc --noEmit` + a Vitest `expectTypeOf` smoke test on one fixture, so the generated types are
   actually usable from the UI's view-model tests.

---

## 10. Observability

### 10.1 Logging

| aspect | decision |
| --- | --- |
| crates | `tracing 0.1.44`, `tracing-subscriber 0.3.23` (`fmt`, `env-filter`, `json`), `tracing-appender 0.2.5` (non-blocking writer) |
| sinks | rolling file `<data-dir>/engine.log` always (JSON lines, lossless for support); human `fmt` on stderr when `stderr` is a TTY or `--verbose` |
| rotation | **own size-capped writer**: 16 MiB per file, 5 files (`.1`…`.4`), rotate in `write()`; ~60 lines, unit-testable. `tracing-appender` only does *time*-based rolling (`rolling::daily`) which is unbounded on a months-long daemon; `rolling-file`/`tracing-rolling-file` are stale or single-maintainer. Keep `tracing-appender` only for its non-blocking channel. |
| fields | `request_id` (uuid v7), `method`, `route` (matched path, **not** the raw URI), `status`, `latency_ms`, `api_version`, `engine_version` |
| never logged | `Authorization`, request/response bodies (they contain file content and prompts), tokens, `SecretRef` values, workspace absolute paths at `info` (they are in `debug`/support bundles only) |
| levels | default `info,codedond=debug`; `RUST_LOG`/`CODEDON_LOG` overrides; `TraceLayer` with `include_headers(false)` (the default) so the bearer can never leak through it |
| security events | separate `audit_log` table: `auth_failed`, `host_rejected`, `cross_origin_rejected`, `shutdown_requested`, `migration_applied`, `lock_contention_exit` |

### 10.2 Crash reporting

`crash-handler 0.8.1` + `minidumper 0.11.0` are still the current versions of the §9.6 choice
[VERIFIED crates.io 2026-12-02]. Step 3 wires only the **cheap half**: a `std::panic::set_hook` that
logs `engine_panicked` with a `std::backtrace` and marks in-flight work interrupted, plus an optional
`--crash-dumps` flag that starts the monitor and writes to `<data-dir>/crashes/` (retain 5 / 30 days).
Full support-bundle assembly is phase 2 (§9.6). No network upload, ever, by default.

`Sentry 0.49.6` (MIT) is rejected for the default build even though it is well maintained: it is a
hosted-service client (network egress from a local engine), it embeds a second error pipeline, and the
architecture's local-first rule (§9.6 "a minidump is a memory snapshot and can contain tokens, prompts
and paths") is the right default. It can be an explicit opt-in later.

### 10.3 `doctor` as observability

`codedond doctor` is the observability surface users actually run. It prints, with no secrets: resolved
data dir + whether it is on a local volume, `engine.json` validity, lock state, port, api version pair,
build identity, DB `user_version` + last migration, `journal_mode`, `wal_checkpoint` result, log path,
crash dir, subscribed SSE count, uptime. Exit 0. `--json` for support bundles.

### 10.4 Privacy

- No telemetry, no update pings from the engine (the Tauri updater owns updates), no DNS beyond what a
  user-initiated feature does.
- Support bundle from an explicit file list (logs, doctor JSON, versions, redacted settings, schema
  version), never a memory dump; the bundle manifest lists every path and hash (§9.6 rule).
- Logs are local; `doctor --bundle` prints the exact list before writing anything.

### 10.5 Diagnostics worth keeping in the back pocket

- `tokio` `taskdump` feature (1.54): on a hung engine, `--dump-tasks` can print async task stacks.
  Verify platform support at step 3; if it does not work on Windows/macOS, drop the feature (it is
  additive and off by default).
- `tokio-console` is **not** shipped (it needs `console-subscriber` and a dev-only runtime flag); keep
  it as a debug-only feature if agents need it.

---

## 11. Exact manifests

### 11.1 `crates/engine` (`codedond`), step 3

```toml
[dependencies]
codedon-api   = { path = "../api" }
codedon-model = { path = "../model" }
# codedon-platform arrives at its own step; step 3 keeps the two path helpers local.

axum        = { version = "=0.8.9", default-features = false, features = ["http1", "json", "tokio", "original-uri", "matched-path", "tracing"] }
tokio       = { version = "=1.54.1", features = ["rt-multi-thread", "macros", "net", "signal", "sync", "time", "fs"] }
tokio-util  = { version = "=0.7.20", features = ["rt"] }
tokio-stream = "=0.1.19"
futures-util = "=0.3.34"
tower       = "=0.5.3"
tower-http  = { version = "=0.7.1", default-features = false, features = [
    "csrf", "limit", "timeout", "trace", "request-id", "catch-panic",
] }
hyper-util     = { version = "=0.1.21", features = ["tokio"] }   # reserved for the UDS/named-pipe binding
http           = "=1.6.0"
http-body-util = "=0.1.5"

serde        = { version = "=1.0.229", features = ["derive"] }
serde_json   = "=1.0.154"

tracing             = "=0.1.44"
tracing-subscriber  = { version = "=0.3.23", features = ["fmt", "env-filter", "json"] }
tracing-appender    = "=0.2.5"

clap       = { version = "=4.6.10", features = ["derive", "std", "help", "usage", "error-context", "suggestions"] }
thiserror  = "=2.0.21"
anyhow     = "=1.0.105"
uuid       = { version = "=1.29.3", features = ["v7", "serde"] }
subtle     = "=2.6.1"
zeroize    = "=1.9.2"
getrandom  = "=0.4.3"
base64     = "=0.23.1"
fs4            = { version = "=1.1.1", default-features = false, features = ["sync"] }
atomic-write-file = "=0.3.1"

[dev-dependencies]
# HTTP client for the real-socket contract harness; exact patch pinned at step 3 with `cargo update --precise`.
reqwest = { version = "0.12", default-features = false, features = ["json", "stream"] }
tokio   = { version = "=1.54.1", features = ["full"] }
```

Feature rationale, one line each:
`http1` only (no h2); `csrf`+`limit`+`timeout`+`catch-panic`+`trace`+`request-id` are the four guards
and two observability layers of §6; `fs4/sync` is the blocking lock taken before the runtime starts;
`tokio-util/rt` is `CancellationToken`/`TaskTracker`; `zeroize`+`getrandom`+`base64`+`subtle` are the
token; `atomic-write-file` is `engine.json` and the draft journal.

### 11.2 `crates/storage` (`codedon-storage`), step 4

```toml
[dependencies]
codedon-model = { path = "../model" }

rusqlite = { version = "=0.43.0", features = ["bundled", "backup"] }   # bundled = SQLite 3.54.1 + FTS5
serde      = { version = "=1.0.229", features = ["derive"] }
serde_json = "=1.0.154"
tokio      = { version = "=1.54.1", features = ["rt", "sync", "time", "fs", "macros"] }
tracing    = "=0.1.44"
thiserror  = "=2.0.21"
crc32fast  = "=1.5.6"
atomic-write-file = "=0.3.1"

[dev-dependencies]
tempfile = "=3.27.0"
tokio    = { version = "=1.54.1", features = ["full"] }
```

`backup` is for `VACUUM INTO`/backup API use on migration snapshots; `bundled` is non-negotiable.
Deliberately absent: `memmap2` (§8.7), any async SQL driver (§8.3), any migration crate (§8.5).

### 11.3 `crates/api` (`codedon-api`), step 2/3 additions

```toml
[dependencies]
serde      = { version = "=1.0.229", features = ["derive"] }
serde_json = "=1.0.154"
ts-rs      = { version = "=12.0.1", features = ["serde-compat", "format"], optional = true }

[features]
ts-bindings = ["dep:ts-rs"]
```

Rule: `codedon-api` stays free of tokio/axum (§3.2 rule 3 — a client must not link the server), so the
event *ring* lives in `codedond`, while the event *envelope type* lives here.

### 11.4 Workspace root changes implied by this record

```toml
[workspace.dependencies]   # central pins; crates use { workspace = true }
axum = "=0.8.9"            # …etc, one entry per table above
```

And one proposed profile change: remove `panic = "abort"` from `[profile.release]` (§4.6, §14 E8).

---

## 12. Risks

| # | risk | P | impact | mitigation | falsifier |
| --- | --- | --- | --- | --- | --- |
| Q1 | axum 0.9 lands with breaking changes (serve signature, tower-log default off, fallback merge, `tower-serve` extraction) and we are ~7.6 months behind | high | low-medium | pin `=0.8.9`; contract suite is the upgrade gate; budget one scheduled migration; track 0.9's changelog | a security advisory against the 0.8 line with no backport |
| Q2 | `tower-http` 0.7 is one major ahead of axum 0.8.9's own tested dev-dependency (`0.6.8`) | medium | medium | the whole point of the contract harness: compose and test; fallback pin `tower-http = "=0.6.11"` with a hand-rolled CSRF (loses `RequestBodyDeadlineLayer`) | a type/trait incompatibility between `tower-http 0.7` layers and axum 0.8 services (must be found in step 3, not step 6) |
| Q3 | `panic = "abort"` turns any handler panic into a daemon crash and disables `CatchPanicLayer` | high | high | proposed change E8: `panic = "unwind"` + `CatchPanicLayer` + `JoinSet` panic logging; costs +412 KB measured | a container crash whose log shows a `panicked at` line in a handler |
| Q4 | SSG graceful shutdown hangs on an open SSE connection | medium | high (engine never exits; upgrade hangs) | the §4.4 sequence + the 3 s deadline + the step-3 gate test | an update that "restarts" but leaves the old PID alive |
| Q5 | SSE ring memory: 4,096 events × 64 KiB = 256 MiB worst case | medium | high | ring bounded by **both** count and bytes (32 MiB), evict oldest (E3) | RSS > 100 MB in `doctor` with an idle engine |
| Q6 | `rusqlite` bundled needs a C toolchain and slows the first build / trips endpoint scanning | medium | low-medium | both CI images have MSVC/clang; document the first-build cost; keep the amalgamation out of the hot edit loop (it is a dependency, not workspace code) | a CI job that cannot build `libsqlite3-sys` |
| Q7 | WAL on a redirected/OneDrive data dir corrupts | medium | high | volume detection **before** open (§8.9), refusal with `data_dir_not_local`; `journal_mode` verified to return `wal` | a corruption report where the data dir was redirected |
| Q8 | ts-rs binding drift slips through | medium | medium | the four gates of §9.3, especially the CI `git diff --exit-code` | a UI PR that hand-writes a request shape |
| Q9 | token leaks into logs or a support bundle | medium | high | `TraceLayer` `include_headers(false)`, `SecretToken` redacted `Debug`, no body logging, explicit bundle file list, a test that greps a full `RUST_LOG=trace` run for the token value | the token string appearing in any file under `<data-dir>` other than `engine.json` |
| Q10 | orphaned engine after a shell uninstall/crash | medium | low-medium | idle exit (E7) + `doctor` + `stop`; the lock makes a second engine impossible, not the orphan | a support case with an engine running and no app installed |
| Q11 | `fs4` lock semantics on exotic filesystems (network share, some cloud-sync folders) | low | medium | refuse non-local data dirs first; lock is advisory among our own processes | a lock that succeeds twice on the same data dir |
| Q12 | macOS `fullfsync` cost on the Tier-0 path | low | low-medium | measure at step 4; Tier-0 is a small fraction of writes; it is the only way `synchronous=FULL` means anything on macOS | a measured Tier-0 write p95 that dominates turn latency |
| Q13 | agents write `unsafe` or platform code in these crates | medium | medium | `unsafe_code = "forbid"` stays; every platform call is a safe wrapper (`fs4`, `std`, `tokio`); no `windows-sys` in step 3/4 | an `#[allow(unsafe_code)]` appearing in a step-3/4 crate |
| Q14 | axum 0.8 lacks hyper's `header_read_timeout` (§6.6) | low | low (same-user nuisance) | test at step 3; if it matters, `hyper_util` server with an explicit `header_read_timeout` (the 0.9 behaviour, backported) | a slowloris test that starves the engine |

---

## 13. What changed since the architecture document

Written the same day, so this is "what the document asserts that the registry and the crates now
decide differently" — the useful half of a re-verification pass.

1. **`tower-http` was not named at all; it is now load-bearing.** The document's §2.3 hand-writes the
   `Host`/`Origin` rule and does not mention body deadlines. `tower-http` **0.7.0** added
   `csrf` (Go 1.25 `CrossOriginProtection` port) and `RequestBodyDeadlineLayer`; **0.7.1** (2026-08-31)
   is current. The doc's plan now duplicates upstream code.
2. **`rusqlite` 0.40 → 0.43.0** (2026-11-15, SQLite **3.54.1**, MSRV 1.89). Nothing structural; the
   version in §8.2 is stale and the bundled SQLite version is now nameable.
3. **`rusqlite_migration` 2.9.0 is Apache-2.0**, which **discharges §8.2's `[UNVERIFIED]` licence
   question**. S1 still stands, but its stated reason must be rewritten: the objection is now control
   (checksum table, refuse-newer, `VACUUM INTO`, fixtures), not licensing.
4. **`refinery` 0.10.0** exists with first-class `rusqlite` support — same conclusion, same reason
   rewrite.
5. **`async-std` is formally discontinued** (RUSTSEC-2025-0052, 2025-08-27). The document never had to
   consider it; the brief did. It is now a hard reject rather than a preference.
6. **`interprocess` 2.x has no file-lock module** and carries an anti-LLM maintainer notice. The
   document's §2.5 plan implies a file-lock crate; the answer is `fs4` 1.1.1 (2026-12-02) plus
   `tokio`'s own `UnixListener`/`named_pipe` for the later socket binding — no `interprocess` at all.
7. **`sqlx` 0.9.1 now has `sqlite-bundled`** (new in 0.9), so the "sqlx links a different SQLite"
   objection is gone; the rejection rests on build-time `DATABASE_URL`/offline-cache and on ceding
   writer ownership to a pool.
8. **`libsql` 0.10.0 and the `turso` (ex-limbo) rewrite 0.8.4** are now real options. Neither is
   recommended, but "SQLite in Rust may be rewritten" is a 2026 fact the document's storage section
   predates.
9. **`redb` is at 5.0.0** (was ~2.x when the last research was written) — worth knowing, still rejected
   for lack of FTS5.
10. **`specta`/`tauri-specta` are still 2.0.0-rc** (rc.28/rc.29 as of 2026-11) — the Tauri-native
    codegen path remains pre-release, which validates choosing `ts-rs` for the `codedon-api` contract.
11. **`axum`'s latest release is 2026-04-14 and 0.9 is unreleased**, with a breaking list on `main`
    (tower-log default, `serve` output type, `header_read_timeout`, `TCP_NODELAY`, `tower-serve`
    extraction). The doc says "axum 0.8" — correct, but "pin exactly and budget the migration" is new
    information.
12. **`tokio` 1.54.1 has a `taskdump` feature** and `tokio-util` 0.7.20 has `TaskTracker` +
    `CancellationToken` — the structured-concurrency story the doc asks for ("supervision") has
    standard building blocks now; the doc does not name them.
13. **`crash-handler` 0.8.1 / `minidumper` 0.11.0 confirmed current** (the doc's versions are still
    right) — recorded so the re-verification is visible.
14. **`TypeScript` is at 7.0.2** (npm) — the native compiler. Relevant only to the CI step that
    type-checks generated bindings; pin it.

---

## 14. Proposed edits to `rebuild-core-architecture.md`

Proposed, **not applied**. Each is written as the replacement content so it can be applied mechanically.

**E1 — §2.3, transport row.** Replace `axum` 0.8 with pinned versions and name the stack:

> | transport | `axum` **0.8.9** (MIT) + `tower-http` **0.7.1** (MIT) on `tokio` **1.54.1**, bound to
> `127.0.0.1:0` (ephemeral port), HTTP/1.1 only, no TLS. A Unix-domain-socket / named-pipe binding on
> both OSes is a later addition for same-user tools (MCP, CLI); the wire format does not change. |

**E2 — §2.3, auth row.** Replace the hand-rolled `Origin` rule with the layer:

> `Host` must be exactly one of the bound loopback forms (`127.0.0.1:<port>`, `localhost:<port>`) —
> a custom guard, because `tower-http` has none and DNS rebinding is a Host problem. `Origin`/
> `Sec-Fetch-Site` are enforced by `tower_http::csrf::CsrfLayer` (the Go 1.25 `CrossOriginProtection`
> scheme: safe methods, trusted origins, `same-origin`/`none`, both-absent, and `Origin`-authority ==
> effective Host). Order: host guard → CSRF → token, so a foreign `Origin` is `403` **before** auth or
> side effects. The shell/CLI/MCP send neither header and pass rule 4 by design.

**E3 — §2.3, events row.** One ring, two bounds, and the reason:

> Bounded **single** event ring for all topics (topic is a filter, not a ring per topic): at most 4,096
> events **and** at most 32 MiB, evicting the oldest on either bound. `Last-Event-ID` replays from the
> ring; an id older than the ring yields `gap{reason:"replay_window_exceeded"}`, a newer id (engine
> restarted) yields `gap{reason:"engine_restarted"}`, and a lagged `broadcast` receiver yields
> `gap{reason:"dropped",dropped:N}` — never silence. A single ring is bounded in memory by
> construction (per-topic rings were unbounded in aggregate at 64 KiB × 4,096 × topics).

**E4 — §2.3, body bounds row.** Add the deadline:

> 16 MiB request cap (JSON), 1 MiB per-file write, 64 KiB per event payload, 30 s total request-body
> deadline (`RequestBodyDeadlineLayer`, new in `tower-http` 0.7 — a *total* deadline, not an idle
> timeout, so a trickled body cannot sit forever), 120 s per-request timeout (408), 64 concurrent
> requests, 8 SSE subscribers. Oversize is a typed `payload_too_large`, never a truncated success.

**E5 — §2.3, rejected list.** Amend the named-pipe bullet and add two:

> Named pipes / Unix sockets are the *second* binding for non-shell clients, scheduled after step 3;
> they need no crate (`tokio::net::UnixListener`, `tokio::net::windows::named_pipe`, `hyper_util`) and
> the wire format is identical. Rejected for the *first* binding because loopback HTTP is debuggable
> with every tool on the machine. Also rejected: `axum-extra` (typed headers we can write in 10 lines);
> `tower_governor`/`governor` (per-IP rate limiting means nothing with one loopback client).

**E6 — §2.5, Engine bullet.** Replace the `CreateFileW`/nonce design:

> **Engine.** Before serving, `codedond` takes an exclusive `fs4` file lock on
> `<data-dir>/engine.lock` (LockFileEx on Windows, flock/fcntl on macOS — one safe API, no `unsafe` in
> first-party code). The lock is released by the kernel when the process dies, so **stale locks cannot
> exist** and no nonce/start-time inference is needed. A second engine on the same data dir exits
> **20** (the terminald convention) after naming the owner from `engine.json`. `engine.json` is a
> discovery hint: `pid` is informational, and **no code path signals or kills a pid** —
> `codedond stop` is `POST /v1/shutdown` with the bearer token. `doctor` prints lock state, resolved
> paths and DB version.

**E7 — §2.4, new row.** The orphan case:

> | shell gone for a long time (uninstalled, force-quit) | the engine exits when it has had no connected
> client for 30 min **and** no running job, ACP session or terminal attachment (`idle_timeout`, logged
> as `engine_idle_exit`). It never exits on client loss alone, because the shell crashing must not kill
> agents (§2.4 row 1). |

**E8 — §3.4, release profile.** Remove `panic = "abort"` for the workspace:

> `panic = "unwind"` for the workspace release profile. Rationale: `codedond` is a long-lived daemon
> whose availability is the product promise; with `abort` a panicking handler kills every in-flight
> agent turn, job and SSE stream, and `tower_http::catch_panic` cannot answer with the error envelope.
> Measured cost of `unwind` on the step-3 server binary with `lto="fat", codegen-units=1,
> strip="symbols"`: **1,009,152 B vs 596,992 B (+41 %)**. If a future single-window helper has no
> state worth preserving, it can opt into `abort` in its own profile — but not the shared one.

**E9 — §8.2.** Version and pragma set:

> `rusqlite` **0.43.0** with `bundled` (MIT; SQLite **3.54.1**, public domain). `bundled` compiles
> SQLite from the amalgamation with **FTS5, FTS3, JSON1, RTREE, STAT4, column metadata and API armour
> enabled** — so step 8's index needs no second engine, and `bundled` is what keeps Windows/macOS from
> disagreeing about version, JSON1 and FTS5. Open with: `journal_mode=WAL` (verify it returned `wal`),
> `synchronous=NORMAL`, `foreign_keys=ON`, `busy_timeout=5000`, `wal_autocheckpoint=1000`,
> `temp_store=MEMORY`, `cache_size=-16000`, `trusted_schema=OFF`, `defensive=ON`, and `fullfsync=ON` on
> macOS. Reader connections are read-only + `query_only=ON`. Tier-0 batches (`agent_queue_items`,
> receipt seal, `audit_log`) run with `synchronous=FULL` set on the writer connection for that
> transaction and restored after.

**E10 — §8.2, migrations bullet.** Keep hand-rolled, rewrite the reason:

> … Rejected: `rusqlite_migration` 2.9.0 and `refinery` 0.10.0. **The licence question is closed**
> (Apache-2.0 and MIT respectively, both allowed); the reason is control: we require a
> `schema_migrations` checksum column (an edited *already-applied* migration must refuse to start), a
> refuse-newer `user_version`, a `VACUUM INTO` snapshot before any migration, and a fixture test per
> migration. That is ~150 lines we want to read and test.

**E11 — §8.7 S4.** Replace the mmap journal:

> **S4 crash-draft journal.** *Chosen:* a small per-buffer draft file with header + payload + CRC32,
> written temp→fsync→rename (`atomic-write-file`) on an edit-idle debounce plus on hide/quit — so a
> kill loses at most one debounce interval. **Not mmap'd** (the doc's original wording): `memmap2`
> needs `unsafe`, which `[workspace.lints] unsafe_code = "forbid"` forbids in `codedon-storage`, and a
> kilobyte-to-megabyte draft gains nothing from mmap while adding a SIGBUS failure mode on truncation.
> Recovery verifies the CRC and discards the whole file on mismatch — never a partial restore.

**E12 — §14 step 3 gate.** Add the tests this research shows are missing:

> … proves a bad token is 401 and a foreign `Origin` on `POST` is 403 **before** any side effect;
> proves a `Host` outside the loopback allow-list is 403 even with no `Origin`; proves a trickled
> request body is refused at the 30 s deadline; **proves `POST /v1/shutdown` with an open SSE
> subscription exits within 3 s with code 0 and delivers `server_shutdown`**; proves 100 half-open
> sockets do not prevent shutdown; proves the token string appears in no file except `engine.json`; a
> `doctor` run prints resolved paths, lock state and DB version.

**E13 — §14 step 4 gate.** Add:

> … a fresh-DB migration test; a "DB from a newer version refuses to open" test; a "modified applied
> migration refuses to stop" test; a migration fixture from the previous version applies and asserts
> rows; `PRAGMA journal_mode` returns `wal` after a reopen; a `PRAGMA compile_options` assertion that
> `ENABLE_FTS5` is present and a real `fts5` table round-trips; `VACUUM INTO` produces a snapshot that
> opens; a `TerminateProcess` test proves a typed draft is recovered (and a clean quit does not
> prompt); a non-local data dir is refused with `data_dir_not_local`.

**E14 — §2.2 / §3.1 crate list.** `codedon-platform` owns the lock/file-mode helpers; the engine
binary owns the `serve` command. No new crates: this research adds **zero** crates to the 16-crate
graph beyond what the dependency tables in §11 assign to existing crates.

**E15 — `docs/DECISIONS.md`.** Add a line under item 2 recording this research as the transport/storage
component decision, with the three deviations (E2, E6, E8) called out.

---

## 15. Sources

Primary (crates.io API and crate source/docs, fetched 2026-12-02):

- crates.io API per crate: `https://crates.io/api/v1/crates/<name>` and `/api/v1/crates/<name>/<version>`
  — latest stable, publish date, SPDX licence, MSRV, features, dependencies, downloads. The version
  table in §2 is the transcript of those calls.
- `tower-http` changelog: <https://raw.githubusercontent.com/tower-rs/tower-http/main/tower-http/CHANGELOG.md>
  (0.7.0 added `csrf` and `RequestBodyDeadlineLayer`; 0.7.1 fixes; MSRV 1.65; removed no-op `tokio`/
  `async-compression` features).
- `tower-http::csrf` docs: <https://docs.rs/tower-http/0.7.1/tower_http/csrf/index.html> (the five allow
  rules, the 403 + `ProtectionError`, the deployment caveat).
- `axum::response::sse` docs: <https://docs.rs/axum/0.8.9/axum/response/sse/index.html> (Event, Sse,
  KeepAlive, `EventDataWriter`; no built-in `Last-Event-ID` handling).
- axum pending-0.9 changelog: <https://raw.githubusercontent.com/tokio-rs/axum/main/axum/CHANGELOG.md>
  (`# Unreleased`: tower-log default, `serve` output type, `header_read_timeout`, `TCP_NODELAY`,
  `tower-serve`, `ListenerExt::limit_connections`, `ConnectionLifetimeLimits`, `sse::Event::raw`).
- `libsqlite3-sys` bundled flags: <https://raw.githubusercontent.com/rusqlite/rusqlite/master/libsqlite3-sys/build.rs>
  (`-DSQLITE_ENABLE_FTS5` and friends).
- rusqlite bundled SQLite version: <https://lib.rs/crates/rusqlite> / crate docs ("currently SQLite
  3.54.1 (as of rusqlite 0.43.0 / libsqlite3-sys 0.40)").
- `interprocess` 2.4.11 docs: <https://docs.rs/interprocess/2.4.11/interprocess/index.html> (modules:
  local_socket, unnamed_pipe, os — **no file_lock**; 0BSD OR Apache-2.0; anti-LLM notice).
- RUSTSEC-2025-0052 (async-std discontinued): <https://rustsec.org/advisories/RUSTSEC-2025-0052>.
- npm registry (`registry.npmjs.org/<pkg>/latest`): `json-schema-to-typescript` 16.0.0 (MIT),
  `typescript` 7.0.2 (Apache-2.0).

Repository sources:

- `docs/rebuild-core-architecture.md` §0 (P2, P7, P8, S1–S4), §2.1–§2.7, §3.1–§3.4, §8.1–§8.7,
  §9.6, §10 (V2), §14 (steps 3–4), §15 (R11).
- `docs/rebuild-ui-foundation.md` §3.2 (Tauri 2.12.5, MSRV 1.90), §4 (Tauri IPC boundary), §9.4
  (webview XSS surface).
- `docs/scaffold-step1-evidence.md` (toolchain path, gate commands, deny.toml allow-list gaps).
- `docs/DECISIONS.md` (implementation status).

## 16. Unverified and open items (each names the step that discharges it)

1. **`tokio-util` feature that gates `TaskTracker`** — the docs.rs feature list for 0.7.20 includes
   `rt`; the exact gating of `task::TaskTracker` must be confirmed by compiling at step 3
   (`[UNVERIFIED — step 3]`).
2. **`header_read_timeout` / slowloris** — axum 0.8.9's `serve` does not set it; the step-3 gate must
   measure 100 half-open sockets (`[UNVERIFIED — step 3]`).
3. **`fs4` on Windows against the real data dir** (LockFileEx semantics, a stale `engine.lock` file, and
   two processes racing) — step 3 gate (`[UNVERIFIED — step 3]`).
4. **`tower-http` 0.7 layers inside axum 0.8.9** — compile + contract-test at step 3; fallback to 0.6.11
   if any trait mismatch (`[UNVERIFIED — step 3]`).
5. **`rusqlite` bundled binary delta on macOS** — §8.8 measures Windows; repeat the same two-binary
   comparison on `macos-14` at step 4, and keep the `ENABLE_FTS5` assertion in the step-4 gate
   (`[UNVERIFIED — macOS measurement, step 4]`).
6. **macOS `fullfsync` cost** on the Tier-0 path — measure at step 4 (`[UNVERIFIED — step 4]`).
7. **`ts-rs` 12 export flow** into a committed bindings directory, and TypeScript 7 type-checking of the
   output — step 2/3 (`[UNVERIFIED — step 2/3]`).
8. **Idle-exit policy** (E7) — needs a product decision on the 30 min value and whether an unattached
   but previously-attached shell counts; step 3 can ship the mechanism with the value in settings.
9. **`taskdump` platform support** on Windows/macOS — verify before advertising the flag (§10.5).
10. **tokio worker-thread count** for the desktop daemon — measure with `doctor --threads` after step 5
    has real load; do not tune on a hello-world.
