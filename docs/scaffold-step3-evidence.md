# Scaffold step 3 evidence — `codedond` skeleton (transport, auth, lifecycle, single instance)

Status: **complete locally, 2026-12-02.** The implementation is the commit
`scaffold step 3: codedond — engine skeleton, transport, auth, lifecycle, single instance` on
`main` (the hash is recorded in the hand-off; a commit cannot contain its own hash).

This record covers §14 step 3 of [`rebuild-core-architecture.md`](rebuild-core-architecture.md):

> **Step 3 — `codedond` skeleton (transport, auth, lifecycle, single instance).**
> Loopback bind, token file `0600`, `engine.json`, pid record + lock (exit 20 on a second
> instance), Host/Origin/token middleware, `/v1/health`, graceful shutdown,
> `codedond serve|status|stop|doctor`.
> *Gate:* integration test spawns the real binary, reads `engine.json`, health-checks, proves a
> second instance exits 20, proves a bad token is 401 and a foreign `Origin` on `POST` is 403
> **before** any side effect; a `doctor` run prints resolved paths.

The component decisions are
[`research/step-3-engine-stack.md`](research/step-3-engine-stack.md) (2026-12-02). This step
follows its pins and decisions, with two deviations recorded below (Q2 and the request deadline);
the architecture edits it required are applied and marked `*(updated by research E#)*`.

## Environment

| | |
| --- | --- |
| Host | Windows 11 Home, `Microsoft Windows NT 10.0.26200.0`, x86_64 |
| Build toolchain | `cargo 1.99.0 (5f94df478 2026-08-27)`, `rustc 1.99.0 (b940084d7 2026-09-28)` (pinned by `rust-toolchain.toml`) |
| Toolchain path | `C:\Users\dwell\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin` (cargo is **not** on `PATH` by default) |
| MSRV toolchain | `1.98.0-x86_64-pc-windows-msvc` (the declared `rust-version`) |
| `cargo-deny` | `0.22.2` at `C:\Users\dwell\.cargo\bin\cargo-deny.exe` |
| Python | 3.12.10 (`python`) |
| Base commit | `10b0a83 docs: research the step-3 engine stack (axum 0.8.9, tokio 1.54, fs4 lock, rusqlite 0.43)` |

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
| crate | `crates/engine/Cargo.toml`; `src/lib.rs`, `src/main.rs` |
| lifecycle | `src/config.rs` (limits + `ServeConfig`), `src/data_dir.rs`, `src/lock.rs`, `src/record.rs`, `src/token.rs`, `src/logging.rs`, `src/serve.rs`, `src/error.rs` (exit codes) |
| HTTP | `src/http/mod.rs` (state + router + middleware order), `src/http/middleware.rs` (Host guard, bearer guard, contract guard, CSRF rejection, panic response), `src/http/routes.rs` (health, shutdown, test hooks), `src/http/error.rs` (one error envelope) |
| CLI | `src/cli.rs` (`serve`/`status`/`stop`/`doctor`, exit codes), `src/client.rs` (blocking HTTP/1.1 client shared by the CLI and the gate), `src/doctor.rs` |
| gates | `tests/lifecycle.rs` (20 real-binary tests), `tests/support/mod.rs`, `tests/profile.rs` (release-profile + manifest tripwires) |
| workspace | `Cargo.toml` (members, exact pins, `panic = "unwind"`), `Cargo.lock` |
| contract | `crates/api/src/lifecycle.rs`, route table, 59th golden case, `contract/v1/{VERSION,schema.json,CHANGELOG.md,golden/*}` |
| tools | `tools/check_dag.py` (engine rule + self-test cases), new `tools/gen_third_party.py` (generator + `--check` drift gate) |
| policy/docs | `THIRD_PARTY.md` (generated tables), `LICENSES/BSD-3-Clause.txt`, `LICENSES/README.md`, `.github/workflows/ci.yml`, `README.md`, `docs/DECISIONS.md`, `crates/README.md`, architecture §2.3/§2.5/§3.1/§3.4/§8.1/§8.2/§8.7/§14 |

No Tauri/UI code, no workspaces/files/storage (steps 4–6), no SSE (step 5).

### Dependencies (exact pins, `[workspace.dependencies]`)

`axum = "=0.8.9"` (`http1, json, tokio, original-uri, matched-path, tracing`), `tower-http =
"=0.7.1"` (`catch-panic, csrf, timeout, trace`), `tokio = "=1.54.1"` (`rt-multi-thread, macros,
net, signal, sync, time, fs`), `tokio-util = "=0.7.20"` (`rt`), `tracing = "=0.1.44"`,
`tracing-subscriber = "=0.3.23"` (`fmt, env-filter, json, registry`), `tracing-appender =
"=0.2.5"`, `clap = "=4.6.10"` (latest stable, MIT OR Apache-2.0), `anyhow = "=1.0.105"`,
`getrandom = "=0.4.3"`, `subtle = "=2.6.1"` (BSD-3-Clause, allow-listed), `zeroize = "=1.9.2"`,
`fs4 = "=1.1.1"` (`sync`), `serde = "=1.0.229"`, `serde_json = "=1.0.154"`, `thiserror =
"=2.0.21"`, `uuid = "=1.29.3"` (`v4, v7`); dev-only `tempfile = "=3.27.0"`. Research's
`atomic-write-file`, `base64`, `tower`, `http`, `http-body-util` and `reqwest` were **not**
added: `engine.json`/token writes are ~25 lines of temp → `fsync` → rename, the token is hex (as
the brief specifies), the router layers need no `ServiceBuilder`, and the client is ~200 lines
over `std::net` so the daemon ships no HTTP client. See "Deviations".

## Route table and middleware order

Routes at step 3 (the contract table `codedon_api::ROUTES` is the source of truth):

| route | auth | body |
| --- | --- | --- |
| `GET /v1/health` | **none** (Host guard only) | `HealthResponse { ok, state, contract, engine, data_dir }` |
| `POST /v1/shutdown` | bearer + contract header | `ShutdownResponse { ok, state }` (`202 Accepted`) |
| `POST /v1/_test/effect` | bearer + contract (test hooks only) | marker file + `{ok, bytes}` |
| `GET /v1/_test/hold` | bearer + contract (test hooks only) | a request that ends only on cancellation |
| `GET /v1/_test/panic` | bearer + contract (test hooks only) | deliberate panic → 500 envelope |

Test hooks exist only when `CODEDON_TEST_HOOKS=1` (`crate::config::TEST_HOOKS_ENV`); in a
production launch the paths fall through to the authenticated/unknown-route envelope. They are
never in the contract table (`crates/engine/src/http/routes.rs` asserts that).

The security stack, outside → inside (`crates/engine/src/http/mod.rs`):

```
TraceLayer            request_id (uuid v7), method, path; headers never recorded
CatchPanicLayer       a handler panic becomes the 500 error envelope (panic = unwind)
host_guard            Host ∈ {127.0.0.1:<port>, localhost:<port>} else 403
  ── everything except GET /v1/health ──
token_guard           Authorization: Bearer <64 hex>, constant-time (subtle), else 401
contract_guard        x-codedon-contract: v1 exactly, else 426 (missing is a mismatch too)
CsrfLayer             Origin / Sec-Fetch-Site policy (Go 1.25 CrossOriginProtection), else 403
TimeoutLayer          total request deadline 30 s → 408
DefaultBodyLimit      16 MiB, enforced by the body extractors → 413
handler
```

Each outer-to-inner step must reject before the next runs, and all of it runs before a handler:
that is the "refused before any side effect" property. It is not asserted by inspection — the
gate proves it with the effect route (see "Security ordering proof").

### Security ordering proof

`GET /v1/health` is the only unauthenticated route. The gate (`tests/lifecycle.rs`) sends each
refusal to `POST /v1/_test/effect` — whose *only* effect is writing
`<data-dir>/test-effect.marker` — and asserts both the status/code **and** the absence of the
marker. The positive case proves the harness is meaningful:

| request | result | marker after |
| --- | --- | --- |
| no/missing bearer token | `401 unauthorized` | absent — `a_bad_token_is_401_before_any_side_effect` |
| `Origin: https://evil.example` (valid token) | `403 forbidden_origin` | absent — `a_foreign_origin_is_403_before_any_side_effect` |
| `Sec-Fetch-Site: cross-site` (valid token) | `403 forbidden_origin` | absent — same test |
| `Origin: http://127.0.0.1:<port>` (same-origin match) | `200` | present — documents the layer's allow rule |
| `Host: evil.example`, wrong port, `127.0.0.2` | `403 forbidden_origin` | absent — `a_foreign_host_is_403_before_any_side_effect` |
| foreign `Host` on `GET /v1/health` | `403` | — (rebinding cannot even read liveness) |
| `x-codedon-contract: v2` | `426 contract_mismatch` | absent — `a_wrong_or_missing_contract_is_426_before_any_side_effect` |
| missing contract header | `426 contract_mismatch` | absent — same test |
| everything valid | `200 {ok, bytes}` | present — `an_authorized_request_reaches_the_handler` |

Raw release-binary output (one `codedond serve` in a temp data dir, `curl.exe`):

```text
== health ==
{"ok":true,"state":"ready","contract":{"version":"v1","schema_revision":2},"engine":{"version":"0.1.0","pid":90512,...},"data_dir":"C:/Users/dwell/AppData/Local/Temp/..."}
HTTP 200
== bad token ==
{"ok":false,"code":"unauthorized","message":"a valid Authorization: Bearer token is required (the token is in engine.json's token_path)"}
HTTP 401
== foreign origin ==
{"ok":false,"code":"forbidden_origin","message":"cross-origin request refused: the Origin or Sec-Fetch-Site header did not match this engine"}
HTTP 403
== foreign host ==
{"ok":false,"code":"forbidden_origin","message":"the Host header is not a loopback alias for this engine (DNS rebinding guard)","details":{"host":"evil.example"}}
HTTP 403
== contract mismatch ==
{"ok":false,"code":"contract_mismatch","message":"this engine speaks contract v1; send it in the x-codedon-contract header","details":{"received":"v2"}}
HTTP 426
== marker exists? ==
False
```

## Lifecycle

### Paths

| what | where |
| --- | --- |
| data dir (explicit) | `--data-dir <absolute path>` (the integration gate uses a `tempfile::TempDir` per test) |
| data dir (override) | `CODEDON_DATA_DIR` (absolute; a relative override is a fatal configuration error, exit 1) |
| data dir (default, Windows) | `%LOCALAPPDATA%\codedon` |
| data dir (default, macOS) | `~/Library/Application Support/codedon` |
| data dir (dev-only, other Unices) | `$XDG_DATA_HOME/codedon` or `~/.local/share/codedon` |
| lock | `<data-dir>/engine.lock` (`fs4` exclusive; kernel-released on death; never deleted) |
| discovery | `<data-dir>/engine.json` (atomic temp → `fsync` → rename; removed on clean shutdown) |
| token | `<data-dir>/engine.token` (`0600` on Unix, per-user ACL on Windows; 32 random bytes, 64 hex chars; removed on clean shutdown) |
| log | `<data-dir>/engine.log`, JSON lines, 16 MiB × 5 files (our own size rotation) |
| bind | `127.0.0.1:0` — ephemeral port, never `localhost`, never a wildcard, no TLS |

`engine.json` is exactly the brief's six fields (compact JSON + newline):

```json
{"pid":90512,"port":56525,"token_path":"C:/Users/dwell/AppData/Local/Temp/.../engine.token",
 "contract_version":"v1","started_at":"2026-12-02T12:33:15.975Z","version":"0.1.0"}
```

`pid` is informational: **no code path signals or kills a pid**. `stop` is
`POST /v1/shutdown`; `status` is a record read plus an unauthenticated health check; the lock is
the authority for "an engine owns this directory".

### Serve order and shutdown (research §4.4, adapted for no SSE/DB yet)

```text
create data dir → take engine.lock (busy ⇒ exit 20, nothing else touched) → open log
→ generate + write token (0600) → bind 127.0.0.1:0 → write engine.json atomically
→ state = ready, serve
shutdown (Ctrl-C / SIGTERM on macOS / POST /v1/shutdown):
  cancel the root CancellationToken   (held requests/streams end here, before we wait)
  → axum stops accepting, waits for in-flight responses with a 3 s deadline
  → drain the supervised TaskTracker (3 s) → remove engine.json → remove engine.token
  → flush the log → release the lock (last)
```

The integration gate proves the two things that are easy to get wrong:

- `shutdown_cancels_an_open_long_request`: an open `GET /v1/_test/hold` (which would otherwise
  run 30 s) does not delay shutdown; the process exits 0 in under 5 s and the held connection is
  closed. This is the research §4.4 warning — cancel *before* awaiting the drain barrier.
- `half_open_sockets_do_not_prevent_shutdown`: 100 sockets that send no bytes (the slowloris
  header case axum 0.8.9 does not itself bound, research risk Q14) cannot keep the daemon alive;
  the 3 s deadline fires, the engine logs `engine_shutdown_forced` and exits 0 with the record
  removed.

A panicking handler is contained: `GET /v1/_test/panic` returns the `500 internal` envelope and
`GET /v1/health` still answers `200`. Verified on the **release** profile too (the only profile
where `panic = "unwind"` matters):

```text
== panic (release, panic=unwind) ==
{"ok":false,"code":"internal","message":"the engine hit an internal error while handling this request; it is still running"}
HTTP 500
== health after panic ==
HTTP 200
```

### Exit codes (contract with the shell and the CLI)

| code | meaning | where |
| --- | --- | --- |
| 0 | clean shutdown; `status` says running; `stop` stopped it; `doctor` passed | `serve`, `status`, `stop`, `doctor` |
| 1 | fatal: relative/invalid data dir, unreadable record/token, bind failure, stop timed out | all |
| 3 | no engine running for this data directory (including a stale `engine.json` whose engine answers nothing) | `status`, `stop` |
| 4 | the engine answered but refused us: 401/403/426 (bad token, foreign origin/host, contract mismatch) | `status`, `stop` |
| 5 | `doctor` completed and at least one check failed | `doctor` |
| 20 | another engine owns this data directory (the terminald convention for "endpoint occupied") | `serve` |

Clap usage errors exit 2 (clap's own convention, not a codedond code). Raw checks:

```text
second instance exit code: 20
stop exit code: 0
stop when not running exit code: 3
```

and the loser's stderr names the owner from the record:

```text
codedond: another codedond (pid 102532) already owns this data directory; use `codedond status` or `codedond stop`
```

### `status` / `stop` / `doctor` in one real run

```text
== doctor while running ==
codedond doctor — engine 0.1.0, contract v1 (schema revision 2)
  ok    platform         windows x86_64 (Windows and macOS are the supported targets)
  ok    data_dir         C:/Users/.../codedon-step3-demo-... (source: --data-dir)
  ok    data_dir_writable writable
  ok    lock             held by a running engine (single instance is working)
  ok    record           .../engine.json (pid 102532, port 52372, engine 0.1.0, contract v1)
  ok    token            .../engine.token (per-user ACL (no POSIX mode))
  ok    health           127.0.0.1:52372 answered: state ready, uptime 176 ms
  ok    contract         engine and codedond both speak v1 (schema revision 2)
  ok    log              .../engine.log (bounded, rotating)
9 checks: 9 ok, 0 info, 0 warn, 0 failed
doctor exit: 0
== status while running ==
codedond is running on 127.0.0.1:52372 (pid 102532, engine 0.1.0, contract v1 schema 2, state ready, uptime 195 ms)
data directory: C:/Users/.../codedon-step3-demo-...
status exit: 0
== stop ==
codedond: shutdown accepted by 127.0.0.1:52372 (state stopping)
codedond: stopped
stop exit: 0
```

`doctor` never prints the token (the gate greps the output for it); `--json` emits
`{ok, engine_version, contract, checks[], summary}`.

## Contract change: schema revision 2

The step-2 contract gate requires any wire change to be announced. Step 3 adds the lifecycle
route, so revision 2 is recorded in all four places the gate cross-checks:

- `crates/api/src/lifecycle.rs` — `ShutdownResponse { ok, state }`;
- `crates/api/src/routes.rs` — `POST /v1/shutdown` (14 routes, was 13);
- fixture registry — 59 cases (was 58);
- `contract/v1/VERSION` — `schema_revision=2`, `schema_digest=fnv1a128:5f41657e91df14eefedb60d160624363`;
- `contract/v1/CHANGELOG.md` — a `## schema_revision 2` section;
- `crates/api/src/contract.rs` — `SCHEMA_REVISION = 2`.

Re-blessing was done with the documented flow (bless → copy digest → bump revision → new
changelog section), and the two contract unit tests that had hard-coded revision 1 were made
relative to `SCHEMA_REVISION` so a real revision can never break the mechanism's own tests.

## Gate evidence

### Local gate table

| # | Command | Exit | Result |
| --- | --- | --- | --- |
| 1 | `cargo fmt --all --check` | 0 | clean |
| 2 | `cargo clippy --workspace --all-targets --locked -- -D warnings` | 0 | clean, no warnings |
| 3 | `cargo test --workspace --locked` | 0 | **229 passed, 0 failed, 1 ignored** (the explicit contract bless test) |
| 4 | `cargo deny check` | 0 | `advisories ok, bans ok, licenses ok, sources ok` — **no `deny.toml` change needed** |
| 5 | `python tools/check_dag.py --self-test` | 0 | 11 checks, including `codedond → codedon-core` rejected and `codedon-api → codedond` rejected |
| 6 | `python tools/check_dag.py` | 0 | 4 crates; `codedond → api, model`, all edges down |
| 7 | `pwsh -NoProfile -File tools/check-licence-gate.ps1` | 0 | AGPL-3.0-only fixture rejected (cargo-deny exit 4) |
| 8 | `python tools/gen_third_party.py --check` | 0 | `THIRD_PARTY.md` tables match `Cargo.lock` + `cargo tree` |
| 9 | `rustup run 1.98.0 cargo check --workspace --all-targets --locked` | 0 | MSRV 1.98 builds (9.6 s incremental) |
| 10 | `cargo build --release -p codedond` | 0 | 48.5 s first release build; stripped binary **3,194,880 B** |

Test breakdown (all suites, `--locked`):

| suite | tests |
| --- | --- |
| `codedon-model` unit | 86 |
| `codedon-model` path algebra gate | 31 |
| `codedon-api` unit | 38 |
| `codedon-api` contract gate | 8 (+1 ignored bless) |
| `codedon-core` skeleton | 2 |
| **`codedond` unit** | **42** |
| **`codedond` real-binary integration (`tests/lifecycle.rs`)** | **20** |
| **`codedond` config gates (`tests/profile.rs`)** | **2** |
| total | **229** |

Raw lines from the runs:

```text
### format        [exit code: 0]
### clippy        [exit code: 0]
### tests         test result: ok. 42 passed (engine unit)
                  test result: ok. 20 passed (engine integration)
                  test result: ok. 2 passed (engine config gates)
                  test result: ok. 38 / 8 / 2 / 86 / 31 passed (model, api, core)
### cargo deny    advisories ok, bans ok, licenses ok, sources ok
### dag self-test  11 checks (incl. codedond -> codedon-core rejected,
                              codedon-api -> codedond rejected)
### dag gate      codedond -> codedon-api
                  codedond -> codedon-model
                  DAG GATE PASSED: 4 workspace crates, every edge points down (3.2).
### licence gate  PASS: cargo-deny rejected the AGPL-3.0-only fixture (exit code 4).
### third party   THIRD-PARTY CHECK PASSED: THIRD_PARTY.md tables match Cargo.lock + cargo tree.
### msrv 1.98     Finished `dev` profile ... [exit code: 0]
### release       Finished `release` profile ... [exit code: 0]; target/release/codedond.exe = 3,194,880 B
```

### Discharged research open items (research §16)

| # | item | discharge |
| --- | --- | --- |
| 1 | `tokio-util` feature gating `TaskTracker` | `rt` feature provides `task::TaskTracker`; used as the supervised-task drain barrier in `serve.rs` |
| 2 | slowloris header timeout in axum 0.8.9 | `half_open_sockets_do_not_prevent_shutdown`: 100 headerless sockets, shutdown still exits 0 within the bounded deadline (forced-abort path, logged) |
| 3 | `fs4` on Windows against a real data dir, racing processes | `exactly_one_of_three_racing_engines_wins` (3 concurrent spawns: two exit 20, one owns the lock and is healthy); unit tests cover re-acquire after drop and a leftover lock file |
| 4 | tower-http 0.7 layers inside axum 0.8.9 | `csrf`, `trace`, `timeout` and `catch-panic` compose; the request-body layers do not — see Q2 below |
| 9 | `taskdump` platform support | not adopted at step 3 (research says verify before advertising); still open for the diagnostics step |

## Deviations from the step-3 brief and from the research

1. **Q2 — tower-http 0.7's request-body layers do not compose with an axum 0.8 `Router`.**
   `RequestBodyLimitLayer` maps `Request<Body>` to `Request<Limited<Body>>` and returns
   `Response<ResponseBody<Body>>`; `RequestBodyDeadlineLayer` maps the body to
   `DeadlineBody<Body>`. An axum `Router` has a fixed `Request<Body>`/`Response<Body>` type, so
   neither layer can wrap it (this is exactly research risk Q2, and the research asked for it to
   be found at step 3, not step 6). Mitigation, the cheapest faithful one:
   - 16 MiB cap → axum's native `DefaultBodyLimit::max` (the layer axum provides for exactly this;
     every built-in body extractor — `Bytes`, `Json`, `String`, `Form` — honours it and answers
     413). Proven by `an_oversized_body_is_refused`.
   - total 30 s request deadline → `tower_http::timeout::TimeoutLayer` with 408. This is a
     *total* deadline, not an idle timeout, so it covers the same slowloris-body attack the
     research's `RequestBodyDeadlineLayer` was chosen for (no reset on bytes). Proven by
     `a_trickled_body_is_refused_at_the_deadline`, which trickles a 1000-byte body past a 400 ms
     test-only deadline and asserts a non-200/closed refusal and no side effect.
   The pinned `tower-http` 0.7.1 and the `timeout` feature (which contains both layers) are still
   used; the `limit` feature was dropped because the axum-native guard replaces it. The research's
   suggested Q2 fallback (pin tower-http 0.6.11 + hand-rolled CSRF) was **not** needed: CSRF, trace,
   timeout and catch-panic all compose.
2. **The brief's `request-deadline` is a layer name, not a feature.** tower-http 0.7.1's features
   are `csrf`, `limit`, `timeout`, `trace`, `request-id`, `catch-panic`, …; the total-body-deadline
   layer is `tower_http::timeout::RequestBodyDeadlineLayer` behind `timeout`. The manifest enables
   `timeout` and the deviation above explains why the layer itself is not used.
3. **The token lives in its own file.** The brief specifies `engine.json` carrying `token_path`
   and a separate token file with 32 random bytes hex; the research/architecture (E6) had the
   token inside `engine.json`. The brief is implemented: `engine.token` beside the record, `0600`
   on Unix, path in `engine.json`. This is also strictly better for log/support-bundle hygiene:
   the discovery file is shareable-ish, the token file is a separate permission boundary.
   The architecture's §2.3 discovery row was updated to match.
4. **`engine.json` field set is the brief's six fields**, not the research's richer shape
   (`nonce`, `build`, `data_dir`, `schema`). The nonce is obsolete with a kernel lock (E6); build
   identity is reported by health; `schema.db_user_version` arrives with storage (step 4). The
   record is validated fail-closed (`deny_unknown_fields`, port non-zero, token path absolute).
5. **No idle-exit (research E7).** The research's E7 says step 3 must add an idle exit for an
   orphaned daemon; the research itself lists it as needing a product decision (open item #8) and
   the mechanism needs connected-client tracking that belongs with the SSE client layer (step 5).
   Deferred and recorded as an open item; §2.4 was **not** edited with E7 so the architecture does
   not claim a mechanism that does not exist.
6. **`atomic-write-file`, `base64`, `tower`, `reqwest` not added.** The record/token writes are
   temp → `fsync` → rename (`record.rs`, including a Unix parent-directory `fsync`); the token is
   hex per the brief; the router uses axum's layer composition directly; and the CLI/HTTP gate
   client is a ~200-line blocking HTTP/1.1 client over `std::net` (`client.rs`), so the daemon
   ships no HTTP client. Consequence: no `ServiceExt::oneshot` in-process router harness yet —
   the step-3 gate drives the real binary over a real socket, which is the stronger evidence the
   brief asks for. Add `tower`'s `oneshot` harness when a handler-level test needs it (step 5).
7. **Auth refusal order is the brief's order, not research §6.1's.** The brief orders
   trace → Host → token → contract → CSRF → body guards; research §6.1 had Host → CSRF → token.
   Both put every refusal before any side effect (proven above); the brief's order means an
   unauthenticated cross-origin request is `401` before the origin is examined, and only a
   request with a valid token reaches the origin check. Architecture §2.3 was updated with the
   implemented order rather than claiming the unimplemented one.
8. **Windows token permissions are ACL inheritance, not `0600`.** `%LOCALAPPDATA%\codedon` is
   per-user ACL'd by inheritance (user + SYSTEM + Administrators), which is the same trust
   boundary; `doctor` reports `per-user ACL (no POSIX mode)` there and the strict `0600` assertion
   in `token.rs` is `#[cfg(unix)]`. The gate ran on Windows; the Unix branch is covered by unit
   tests and will execute on `macos-14` in CI once a remote exists.
9. **CI still not observed running.** The repository has no remote; `.github/workflows/ci.yml` now
   also runs the `THIRD_PARTY.md` drift check, and the engine integration tests spawn the real
   binary on both runners, but the first push is still the gate that closes this item.
10. **No SSE and no `/v1/whoami`.** SSE is step 5 (event ring) and `whoami` is not needed by the
    step-3 gate; the shutdown test uses the long-request hook rather than an SSE placeholder, which
    proves the same cancel-before-drain property without shipping a half-built event bus.

## Open items for later steps

- Idle exit (research E7) — needs connected-client tracking (step 5) and a product decision on the
  30-minute value (research §16 #8).
- Extractor rejections (`Json`, `Bytes` failures) are axum's own status/body, not yet the one error
  envelope; step 5's first real JSON handlers should add a custom extractor that maps rejections to
  `ApiErrorBody`. (Guard refusals, 404/405, panics and CSRF rejections already use the envelope.)
- `engine.json` should gain `schema: {db_user_version}` and the DB-storage fields when step 4 lands,
  and volume-type refusal (`data_dir_not_local`) must run **before** the lock.
- `auth_failed` rate accounting (10/60 s → 250 ms delay) from research §6.3 is not implemented; it
  is a resource guard, not a gate, and belongs with the security hardening before step 6.
- `codedond doctor --threads` / `--bundle` (research §10.3, §10.5) are not implemented.
- Lockfile-drift CI job: `THIRD_PARTY.md --check` now covers the dependency-table half; a
  `Cargo.lock`-only-change rule still belongs with the release/packaging work.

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

# the step-3 gate alone (spawns the real binary 20 times):
cargo test -p codedond --test lifecycle
```

## Step 4 starting point

Step 4 is `codedon-storage` (§14 step 4, §8.2/§8.5/§8.7/§8.9): SQLite open/create, WAL, the
hand-rolled migration runner, initial tables, the write-behind skeleton with the single-writer
lease, and the crash-draft journal format (`rusqlite = "=0.43.0"` + `bundled`, `tempfile` for
fixtures). It starts from these interfaces:

- **Crate:** new `crates/storage` (`codedon-storage`), depending on `codedon-model` only. Add the
  DAG rule for it in `tools/check_dag.py` **in the same change** (the gate fails on an unplanned
  crate), and add the `rusqlite`/`libsqlite3-sys` pins to `[workspace.dependencies]`.
- **Data dir:** `codedond::data_dir::resolve`/`ensure` and `ServeConfig.data_dir` are the resolved,
  validated `AbsolutePath` (canonical forward slashes; `display()` when touching the filesystem).
  Step 4 must add the volume-type check **before** `EngineLock::acquire` (research §8.9 order:
  resolve → volume type → lock → open → WAL-verify).
- **Lifecycle slots in `codedond::serve`:** open the DB after the lock and before
  `EngineRecord::write_atomic`; on shutdown, after the HTTP drain, flush the write-behind queue,
  `PRAGMA wal_checkpoint(TRUNCATE)`, write the clean-shutdown marker, then remove the record and
  release the lock (the current order already has the record removal and the "lock last" rule).
- **Errors/exit codes:** map `db_from_newer_version`, `db_migration_modified`,
  `db_migration_failed` and `data_dir_not_local` to `StartupError` variants that exit **1**
  (fatal startup); keep 20/3/4/5 as they are. The CLI's `doctor` gains DB `user_version`,
  `journal_mode`, `wal_checkpoint` and the crash-dir line (`src/doctor.rs` is a flat list of
  `Check`s — add entries, do not restructure).
- **`engine.json`:** extend the record with `schema: {db_user_version}` once migrations exist, and
  keep its validation fail-closed; the gate's record tests will need the new field.
- **Contract:** nothing to add for storage itself in step 4; the `HealthResponse` already carries
  `contract`/`engine`/`data_dir`, and `schema_revision` is advisory until step 6's bindings drift
  gate. If a wire field is ever needed, use the bless flow (revision 3).
- **Reuse, do not rebuild:** `codedond::token` for the token file, `codedond::record` for atomic
  writes (`record.rs`'s temp→fsync→rename is the pattern the journal should follow),
  `codedond::lock`, `codedond::logging` (the log writer is generic `Write`), and
  `tests/support/mod.rs` for real-binary tests (`EngineProcess`, `authenticated`, `run_cli`).
- **Gate:** implement the §14 step-4 gate exactly as updated by research E13 (fresh DB, newer-version
  refusal, modified-migration refusal, previous-version fixture, `journal_mode` after reopen,
  `ENABLE_FTS5` + real `fts5` round-trip, `VACUUM INTO`, `TerminateProcess`/`kill -9` draft
  recovery, non-local data dir refusal), and keep the step-3 gate green.
