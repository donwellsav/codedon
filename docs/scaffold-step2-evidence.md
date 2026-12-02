# Scaffold step 2 evidence — `codedon-model` + `codedon-api` and the `/v1` contract

Status: **complete locally, 2026-12-02.** The implementation is the commit
`scaffold step 2: codedon-model + codedon-api and the /v1 contract` on `main` (the hash is
recorded in the hand-off; a commit cannot contain its own hash).

This record covers §14 step 2 of [`rebuild-core-architecture.md`](rebuild-core-architecture.md):

> **Step 2 — `codedon-model` + `codedon-api`.** Ids, path algebra (absolute/root-relative/URI/
> display, normalisation, case rules on Windows), error code vocabulary, event envelope, `/v1`
> request/response types for `health`, `workspaces`, `files`, `events`. A `contract/` fixture
> directory with a version stamp.
> *Gate:* unit tests for path algebra including Windows drive/case/UNC cases and POSIX symlinks;
> serde round-trip goldens; a schema-diff test that fails on an unannounced breaking change.

`docs/rebuild-ui-foundation.md` §1.1 (permissive licences only, Windows+macOS first-class,
evidence over claims) is honoured by the dependency budget and the gate record below.

## Environment

| | |
| --- | --- |
| Host | Windows 11 Home, `Microsoft Windows NT 10.0.26200.0` |
| Build toolchain | `cargo 1.99.0 (5f94df478 2026-08-27)`, `rustc 1.99.0 (b940084d7 2026-09-28)` (pinned by `rust-toolchain.toml`) |
| Toolchain path | `C:\Users\dwell\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin` (cargo is **not** on `PATH` by default; the path below is prepended for every command) |
| MSRV toolchain | `1.98.0-x86_64-pc-windows-msvc` installed for the MSRV check (`rustup toolchain install 1.98.0`) |
| `cargo-deny` | `0.22.2` at `C:\Users\dwell\.cargo\bin\cargo-deny.exe` |
| Python | 3.12.10 (`python`) |
| Base commit | `654f34a docs: parity matrix — every old surface mapped to a rebuild step/phase` |

Reproduction preamble (PowerShell):

```powershell
cd "D:\ai projects\storytold\codedon"
$toolchain = "C:\Users\dwell\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin"
$env:PATH = "$toolchain;$env:USERPROFILE\.cargo\bin;$env:PATH"
$cargo = Join-Path $toolchain 'cargo.exe'
```

## Delivered

### `codedon-model` (`crates/model`)

Pure vocabulary crate: dependencies are exactly `serde`, `serde_json`, `thiserror`, `uuid`
(§3.2 rule 1), no IO, no clock, no filesystem/network calls. `unsafe_code = "forbid"`.

| module | contents |
| --- | --- |
| `id` | `WorkspaceId` (`ws-`), `SessionId` (`sess-`), `ReceiptId` (`rcpt_`), `JobId` (`job-`), `EventId` (`evt_`); validated `parse`/`mint`/`from_uuid`/`as_uuid`, `Display`/`FromStr`/`TryFrom`, transparent serde (fail-closed on bad prefix/body) |
| `time` | `Timestamp` — Unix milliseconds internally, canonical `YYYY-MM-DDTHH:MM:SS.mmmZ` on the wire, UTC-only, milliseconds, years 1–9999, leap-second free |
| `path` | `AbsolutePath`, `RootRelativePath`, `FileUri`, `PathStyle`, `PathError`, `PathResolver` + `confine_read`/`confine_write`, `MAX_PATH_TEXT` (32,767 chars) |
| `file` | `FileEntry`, `FileKind`, `FileMeta` (size, modified, mode, digest optional), `FileDigest` (64-hex SHA-256, validated, no hashing) |
| `diff` | `FileDiff`, `Hunk`, `DiffLine`, `DiffLineKind` (1-based unified-diff coordinates) |
| `workspace` | `Workspace`, `WorkspaceRoot` (path + `uri()`/`display()` derivations) |
| `event` | `EventEnvelope` (`id`/`seq`/`type`/`workspace`/`ts`/`payload`), `EventType` (14, closed), `EventFamily`, `EventPayload` + four typed payloads, `EventError` |
| `job` | `JobPhase` (queued/running/succeeded/failed/cancelled, closed) |
| `receipt` | **references only**: `ReceiptRef`, `ReceiptVerdict` (the five `receipt/1` names). No derivation rules, no reason codes, no in-toto logic — those belong to `codedon-receipt` |

`#![forbid(missing_docs)]` and every public item carries a doc comment.

### `codedon-api` (`crates/api`)

`/v1` wire contracts. Dependencies: `codedon-model`, `serde`, `serde_json`, `thiserror` — **no
HTTP framework** (axum arrives with the engine, step 3) and no schema/codegen dependency.

| module | contents |
| --- | --- |
| `routes` | `HttpMethod`, `Route`, `ROUTES` (13 templates), `API_PREFIX = "/v1"` |
| `error` | `ErrorCode` (37-value closed vocabulary), `UnknownErrorCode`, `ApiErrorBody` (`{ok:false, code, message, details?}`, refuses `ok:true`), `ApiResult`, documented `http_status()`/`retryable()` per code |
| `health` | `EngineState` (starting/ready/degraded/stopping), `EngineInfo`, `HealthResponse`, `ContractInfo` |
| `workspaces` | `CreateWorkspaceRequest`, `WorkspaceListResponse`, `WorkspaceResponse`, `WorkspaceOpenResponse`, `WorkspaceCloseResponse` (5 routes: list/get/create/open/close) |
| `files` | `FileListQuery`/`Response`, `FileStatQuery`/`Response`, `FileReadQuery`/`Response`, `FileWriteRequest`/`Response`, `FileRenameRequest`/`Response` (5 routes; `base_digest` conditional write) |
| `events` | `EventStreamQuery`, `EventsReplayQuery`/`Response`, `SseEvent` (+ `render()`), `SSE_CONTENT_TYPE`, `LAST_EVENT_ID_HEADER`, `AFTER_QUERY_PARAM` |
| `contract` | `ContractInfo`, `ContractVersion`, `ContractManifest`/`ManifestEntry`, `GoldenCase`, `ContractError`, `ContractViolation`, `GateOutcome`, `GoldenChange`; `digest_of`/`digest_of_case`/`compare`/`gate`/`changelog_documents`; `CONTRACT_VERSION`, `SCHEMA_REVISION`, `CONTRACT_HEADER`, `CONTRACT_DIR`, `VERSION_FILE`, `MANIFEST_FILE`, `GOLDEN_DIR` |

### `contract/v1/` at the repository root

`VERSION` (contract id, wire version, schema revision 1, FNV-1a-128 digest of the golden set),
`README.md` (the change protocol), `CHANGELOG.md` (one section per revision), `schema.json`
(58 type entries + per-case digests), and `golden/<Name>.json` — one canonical JSON file for
every public wire type (58 cases; the registry is `crates/api/tests/support/fixtures.rs`).

### Tests

| suite | file | tests |
| --- | --- | --- |
| model unit tests (ids, time, paths, files, diff, workspace, events, receipt, job) | `crates/model/src/**` | 86 |
| **path algebra gate suite** (Windows drive/case, UNC, reserved names, trailing dot/space, `..` escape, POSIX symlink leaf/parent, root-relative vs absolute, URI round-trip) | `crates/model/tests/path_algebra.rs` | 31 |
| api unit tests (error vocabulary/envelope, routes, health, workspaces, files, events, contract mechanism) | `crates/api/src/**` | 36 |
| **contract gate integration test** (goldens, manifest/VERSION/revision/changelog consistency, route coverage, serde round-trip, fail-closed behaviour, schema-diff demonstration, bless) | `crates/api/tests/contract.rs` | 8 (+1 ignored `bless_contract`) |
| core skeleton (unchanged from step 1) | `crates/core/src/lib.rs` | 2 |

**163 tests pass, 0 failures, 1 ignored (the explicit bless test).**

## Path algebra rules (each has a test)

| rule | behaviour |
| --- | --- |
| absolute syntax | POSIX: leading `/`; Windows: drive `X:/` or UNC `//server/share`; everything else `NotAbsolute` (including drive-relative `C:` / `C:foo`) |
| canonical form | forward slashes, no trailing separator except a root, `.` dropped, duplicate separators collapsed; `\\?\` / `\\?\UNC\` prefixes normalised away; `\\.\` device namespace refused |
| display form | native separators (`C:\Users\dev`, `\\server\share\x`, `/home/dev`); `display_with_home` abbreviates under home with `~` |
| Windows drive case | drive letter uppercased for storage; the whole path compares ASCII-case-insensitively (`C:/Users/Dev` == `c:/users/dev`), POSIX compares case-sensitively |
| UNC | server + share required (root); incomplete UNC refused; `..` cannot climb above the share; server/share join URI authority |
| reserved names | `CON PRN AUX NUL COM1–9 LPT1–9 CONIN$ CONOUT$`, case-insensitive, in any directory, with or without extension (`CON.txt` refused); ordinary POSIX names |
| trailing dot/space | refused on every Windows component (`name.`, `name `) because Win32 would silently strip them |
| invalid characters | Windows `< > : " | ? *`, control characters, NUL refused; POSIX allows them (except NUL) |
| `..` | resolved in absolute paths; climbing above the root is `EscapesRoot`; a relative path containing `..` is refused outright (`Traversal`) even when it would stay inside |
| root-relative | never absolute, never `..`, canonical forward slashes; root is `""` on the wire and `.` in `Display`; joining to a Windows root re-validates reserved names under the Windows dialect |
| symlink-aware containment | pure crate, no IO: `PathResolver` trait (`resolve`, `is_symlink`) is injected. `confine_read` resolves root and target and requires resolved containment; `confine_write` resolves the parent and refuses a leaf symlink. A link escaping the root is `EscapesRootAt`; a leaf link is `SymlinkRefused`. Fake-resolver tests cover leaf link inside/outside, parent link inside/outside, symlinked root, sibling-prefix attack |
| file URI | `file:///C:/x`, `file://server/share/x`, `file:///home/x`, `file://localhost/…`; percent-encoding per segment, space and non-ASCII encoded; encoded separators (`%2F`, `%5C`) and `%00` refused; non-`file` schemes refused; round-trips all three shapes |

## Event vocabulary (closed)

`workspace.created|opened|closed`, `file.created|changed|deleted|renamed`,
`job.queued|started|finished|failed`, `agent.started|event|finished` — 14 types. Payload families:
`WorkspaceEventPayload`, `FileEventPayload`, `JobEventPayload`, `AgentEventPayload`.

`EventEnvelope` is flat (`id`, `seq`, `type`, `workspace` — `null` when not workspace-scoped —
`ts`, `payload`). The envelope deserializer is hand-written: the `type` selects the payload
struct, the payload must deserialize exactly (unknown fields refused), and any mismatch is a
hard error. The claim "typed payloads" is therefore enforced, not decorative.

## Error vocabulary (closed, 37 codes)

| group | codes (HTTP status) |
| --- | --- |
| request/transport | `invalid_request` 400, `invalid_json` 400, `invalid_query` 400, `not_found` 404, `method_not_allowed` 405, `payload_too_large` 413, `unsupported_media_type` 415, `unauthorized` 401, `forbidden_origin` 403, `contract_mismatch` 426, `engine_not_ready` 503 (retryable), `unavailable` 503 (retryable), `internal` 500 |
| paths | `invalid_path` 400, `path_not_absolute` 400, `path_not_relative` 400, `path_escapes_root` 400, `symlink_refused` 400 |
| workspaces | `workspace_not_found` 404, `workspace_exists` 409, `workspace_limit` 409, `workspace_path_missing` 400, `workspace_path_not_directory` 400, `workspace_path_forbidden` 403, `workspace_not_trusted` 409 |
| files | `file_not_found` 404, `file_exists` 409, `file_conflict` 409, `file_is_directory` 400, `file_not_directory` 400, `file_too_large` 413, `file_binary` 422, `file_secret_refused` 403, `file_encoding_unsupported` 422 |
| events | `event_cursor_invalid` 400, `events_gap` 409, `event_type_unknown` 400 |

The envelope is `{ "ok": false, "code": …, "message": …, "details": {…}? }`; `details` is
omitted when empty. `ErrorCode::parse`/`Deserialize` fail on an unknown code; an envelope with
`ok: true` fails to deserialize.

## Contract mechanism and version policy

Mechanism choice: **hand-written canonical goldens**, not `schemars`/codegen. Rationale recorded
under "Deviations": the contract is 58 instances and one digest, the wire crate stays at four
dependencies, and the golden *bytes* are the assertion (a generated schema would still need
goldens to catch field order and optional-field policy). `serde_json`-based canonical JSON is
deterministic: struct declaration order, no whitespace, one trailing newline per file.

`contract/v1/VERSION` (parsed by `ContractVersion::parse`, unknown keys fail closed):

```text
contract=codedon-api
version=v1
schema_revision=1
schema_digest=fnv1a128:c6aa9cf334e23b1380433fb8400a75b8
```

**Enforcement loop** (`crates/api/tests/contract.rs`):

1. every golden file equals the live canonical JSON (byte compare) and there are no orphan
   files — a type change without re-blessing fails here;
2. `schema.json`'s digest and per-case entries equal the live set;
3. `VERSION`'s digest/revision equal `schema.json`'s and `SCHEMA_REVISION` in
   `crates/api/src/contract.rs`;
4. `CHANGELOG.md` has a `## schema_revision 1` section;
5. `gate()` proves the policy: a changed golden set with an unchanged revision is refused as
   `Unannounced` (naming the changed types); a changed set with a bumped revision **and** a new
   changelog section and the recomputed digest is accepted as `Announced`.

The digest is FNV-1a-128 over `name\0canonical\n` sorted by name. It is a **change detector, not
a security hash**: no adversary, no secret, and no crypto dependency in the wire crate. Canonical
JSON is the authority; the digest only makes "the golden set is identical" a single comparable
value.

**Policy (normative, mirrored in `contract/v1/README.md`).**

- Additive change (new optional field, new type, new error/event value): bump `schema_revision`,
  add the CHANGELOG section, re-bless. Clients are fail-closed on unknown event types and error
  codes, so even additive wire values take a revision.
- Breaking change (rename/remove/retype a field, remove an error code or event type, change a
  route/path shape or status mapping): bump the wire version (`v1` → `v2`) and keep serving `v1`
  until the UI ships the regenerated bindings. The golden gate cannot judge semantic intent, so
  this is a review rule; the enforcement that *can* be mechanical is the route prefix plus the
  handshake refusal (`contract_mismatch`) added with the engine.
- The digest is derived output and is never hand-edited; the bless test prints it.

**Bless workflow:**

```text
cargo test -p codedon-api --test contract -- --ignored bless_contract --nocapture
# copies the printed digest into contract/v1/VERSION, bumps schema_revision and
# SCHEMA_REVISION, adds a CHANGELOG section, then:
cargo test -p codedon-api --test contract
```

## Gate evidence

### Local gate table

| # | Command | Exit | Result |
| --- | --- | --- | --- |
| 1 | `cargo fmt --all --check` | 0 | clean |
| 2 | `cargo clippy --workspace --all-targets --locked -- -D warnings` | 0 | clean, no warnings |
| 3 | `cargo test --workspace --locked` | 0 | 163 passed, 0 failed, 1 ignored (bless) |
| 4 | `cargo deny check` | 0 | `advisories ok, bans ok, licenses ok, sources ok` (**no `deny.toml` change needed**) |
| 5 | `python tools/check_dag.py --cargo <toolchain>\bin\cargo.exe` | 0 | 3 crates; `api → model`, `core → model`, `model → (none)` |
| 6 | `python tools/check_dag.py --self-test` | 0 | 7 checks (incl. model→api and model→core rejections) |
| 7 | `pwsh -NoProfile -File tools/check-licence-gate.ps1 -Cargo <toolchain>\bin\cargo.exe` | 0 | AGPL-3.0-only fixture rejected (exit 4) |
| 8 | `rustup run 1.98.0 cargo check --workspace --all-targets --locked` | 0 | MSRV 1.98 builds |
| 9 | golden-drift demonstration (below) | — | mutated golden fails; restored golden passes |

Raw output for 1–8 is in the run log captured for this step; the key lines:

```text
### format        [exit code: 0]
### clippy        [exit code: 0]
### tests         test result: ok. 163 tests (86 model unit, 31 path algebra, 36 api unit,
                  8 contract, 2 core); 0 failed; 1 ignored (bless_contract)
### cargo deny    advisories ok, bans ok, licenses ok, sources ok
### dag self-test ok step-2 workspace (model <- api, model <- core) is accepted
                  ok codedon-model depending on codedon-api is rejected -> ... (3.2 rule 1)
                  ok codedon-model depending on codedon-core is rejected -> ...
                  DAG SELF-TEST PASSED: 7 checks.
### dag gate      codedon-api -> codedon-model
                  codedon-core -> codedon-model
                  codedon-model -> (none)
                  DAG GATE PASSED: 3 workspace crates, every edge points down (3.2).
### licence gate  PASS: cargo-deny rejected the AGPL-3.0-only fixture (exit code 4).
### msrv 1.98     Finished `dev` profile ... [exit code: 0]
```

### The schema-diff gate bites (demonstrated end to end)

`contract/v1/golden/ApiErrorBody.json` was temporarily edited to rename the `message` field
(`"message":` → `"msg":`) and the contract test was run:

```text
---- goldens_are_current stdout ----
thread 'goldens_are_current' panicked at crates\api\tests\contract.rs:118:9:
golden drift in ApiErrorBody:
  committed: {"ok":false,"code":"workspace_not_found","msg":"no workspace with that id",...}
  live:      {"ok":false,"code":"workspace_not_found","message":"no workspace with that id",...}
If this change is intended, re-bless the contract and bump the schema revision (contract/v1/README.md).
test result: FAILED. 0 passed; 1 failed
```

The file was restored and the test passed again. In the test suite the same policy is proven
without mutating checked-in files: `breaking_change_fails_without_a_version_bump` (bumping only
the digest is refused too) and `breaking_change_passes_once_announced` (bumped revision + new
changelog section + recomputed digest passes). Unknown error codes and unknown event types are
proven fail-closed by `unknown_error_codes_fail_closed` / `unknown_event_types_fail_closed` and by
unit tests in `codedon-api`/`codedon-model`.

### Fail-closed detail (the specific tests)

| behaviour | evidence |
| --- | --- |
| unknown error code string | `ErrorCode::parse("future_code")` → `Err`; serde `"future_code"` → error; error envelope with an unknown code → error |
| unknown event type string | `EventType::parse("file.exploded")` → `Err`; envelope JSON with `"type":"file.exploded"` → error |
| payload shape/family mismatch | envelope with `workspace.created` + file payload → error; unknown payload field → error; unknown envelope field → error |
| wrong id prefix/body | `JobId` parsing a `ws-` id → error; malformed uuid body → error; serde → error |
| error envelope claiming success | `{"ok":true,…}` → deserialization error |
| path traversal/escape | relative `..` → `Traversal`; absolute `..` above root → `EscapesRoot`; resolved symlink outside root → `EscapesRootAt`; leaf symlink for write → `SymlinkRefused` |
| absolute path in a files query | `FileListQuery` JSON with `/etc/passwd` or `../escape` → deserialization error |

## MSRV decision (resolves step-1 open item #3)

§3.4 says the MSRV is "current stable minus one release". Step 1 declared
`rust-version = "1.99"` while its own evidence flagged the conflict. Step 2 resolves it:

- **declared MSRV: 1.98** (`[workspace.package] rust-version`), the contract for downstream
  builds;
- **build toolchain: 1.99.0**, pinned by `rust-toolchain.toml`, the compiler the repository
  formats, lints and tests with;
- a CI job (`msrv`, `windows-2025`) installs 1.98.0 and runs
  `cargo +1.98.0 check --workspace --all-targets --locked`, and the same command was run
  locally (gate 8). The two numbers are one release apart and neither moves without the other.

`docs/rebuild-core-architecture.md` §3.4 is unchanged because the implementation now follows it.

## Deviations from the step-2 brief and open items

1. **`schemars` was not used.** The brief allowed "`schemars` MIT, or hand-written canonical
   goldens". Hand-written goldens were chosen: the wire crate keeps four dependencies (§3.2
   rule 1 budget, and the UI bindings arrive in step 6), the assertion is the canonical bytes
   themselves rather than a derived schema, and the golden set also serves as the serde
   round-trip suite. `schemars` would add a producer crate plus a second representation to keep
   in sync; it remains a viable step-6 input for the JSON-Schema artefact if one is wanted.
2. **The contract digest is FNV-1a-128, not SHA-256.** It is a change detector over bytes that
   are themselves committed; a cryptographic hash would add a dependency to the pure wire crate
   with no threat model behind it. It is labelled (`fnv1a128:` prefix) and documented as such;
   nothing depends on digest *values* except equality.
3. **`EventId` (`evt_`) was added** to the brief's four prefixes. SSE requires a per-event `id`
   for `Last-Event-ID`; deriving it from `(stream, seq)` would make the wire field non-unique
   across streams and make the SES replay contract ambiguous.
4. **`FileKind::Directory` (not `dir`)** and `directory`/`file` strings: the old engine's file
   routes used `file`/`dir`; the new vocabulary is spelled out. This is a new API, and the
   model's `FileKind` is also used for watcher events where `dir` reads poorly.
5. **Windows reserved-name/trailing-dot strictness applies on *construction***, including paths
   that only want to read an existing file. This is deliberate fail-closed behaviour for a
   security-relevant type; a path that Win32 cannot address unambiguously is not representable.
   `\\?\Volume{…}` paths are refused rather than half-supported (documented in `path` module).
6. **The symlink resolver is a trait, not a function.** §3.2 rule 5 forbids filesystem IO in
   pure crates, so `confine_read`/`confine_write` take a `PathResolver`. `codedon-core` (step 5)
   implements it over `std::fs::canonicalize`; tests implement it as a map. The *policy* (parent
   resolved, leaf symlink refused, resolved containment) lives in the model so step 5 cannot
   re-implement it differently.
7. **The receipt crate is not created.** The model carries only `ReceiptId`, `ReceiptRef` and the
   five verdict names (reference types), exactly as instructed; `codedon-receipt` and its
   derivation engine are a separate step/phase. The parity row for receipts was clarified
   accordingly in `docs/PARITY.md`.
8. **No engine/UI code.** No axum, no `codedond`, no Tauri, no app/UI, no HTTP types. The API
   crate is types + the contract gate only; step 3 mounts the routes.
9. **Lockfile-drift CI job (§3.4) is still not implemented.** It belongs with the first
   dependency change — i.e. now — but the step-2 brief did not ask for it and the deny +
   `--locked` gates cover the failure mode today. Recorded as an open item for step 3/4.
10. **CI has still not been observed running** (no remote, pushing out of scope). The MSRV job
    and the contract test are wired into `.github/workflows/ci.yml`; the first push must show
    green on `windows-2025` + `macos-14` and the MSRV job.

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
pwsh -NoProfile -File tools/check-licence-gate.ps1
rustup run 1.98.0 cargo check --workspace --all-targets --locked

# contract re-bless (only after an intentional wire change)
cargo test -p codedon-api --test contract -- --ignored bless_contract --nocapture
```

## Step 3 starting point

Step 3 is the `codedond` engine skeleton (transport, auth, lifecycle, single instance). It
starts from these interfaces:

- **Routes to mount:** `codedon_api::ROUTES` (13 templates) and `codedon_api::API_PREFIX`.
  `GET /v1/health` returns `HealthResponse::new(state, EngineInfo { … })` with
  `ContractInfo::current()`; the engine version comes from its own crate version.
- **Error mapping:** every handler returns `ApiResult<T>` (`ApiErrorBody`); the engine must set
  `code.http_status()` and the token/Origin middleware uses `ErrorCode::Unauthorized` /
  `ErrorCode::ForbiddenOrigin` **before** any side effect (§14 step 3 gate).
- **Contract handshake:** send `CONTRACT_HEADER: v1`, and refuse a mismatched client with
  `ErrorCode::ContractMismatch`. `schema_revision` is advisory until step 6's bindings drift
  check.
- **SSE:** `SseEvent::from_envelope(envelope).render()` produces `id:`/`event:`/`data:` frames;
  `LAST_EVENT_ID_HEADER` and `AFTER_QUERY_PARAM` are the resume inputs; replay answers with
  `EventsReplayResponse` and reports a gap via `ErrorCode::EventsGap` rather than skipping.
- **Events to emit:** construct `EventEnvelope::new(id, seq, EventType::…, workspace, ts,
  EventPayload::…)`; the sequence counter and clock live in the engine (`codedon-model` has no
  clock by design). `EventEnvelope::new` refuses a payload whose family does not match the type.
- **Paths for the fs routes (step 5):** parse user input with `AbsolutePath::parse_host` for
  local form input, use `RootRelativePath` for `(workspace, path)` requests, and implement
  `codedon_model::PathResolver` over `std::fs::canonicalize` for `confine_read`/`confine_write`.
  Map `PathError` variants to the `path_*`/`symlink_refused` codes at the handler boundary.
- **Single instance, token, lifecycle (§2)** are not modelled here: `engine.json`/`engine.lock`
  and the token file are step-3 work; the health response's `data_dir` field is where the
  resolved path is reported.
- **Do not** add UI bindings: the generated TS bindings are step 6 and should be generated from
  `codedon-api` (the crate is dependency-light precisely so that generator can be codegen-only).
