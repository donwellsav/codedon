# Scaffold step 6 evidence — the Tauri shell, generated bindings and engine client

*Evidence record for scaffold step 6 (architecture §14 step 6, research
[`research/step-6-ui-stack.md`](research/step-6-ui-stack.md), UI decision
[`rebuild-ui-foundation.md`](rebuild-ui-foundation.md)). Written 2026-12-02 on the Windows host
`i9-12900KF / Windows 11 26200`, Node `v26.13.0`, pnpm `12.9.1`, Rust `1.99.0`, WebView2
`Chrome/158` — every number below was produced here unless it is labelled otherwise.*

The step's gate is: **the app launches and shows engine connection state; killing the engine moves
the window to `restarting` and back without losing it; the bindings check fails without
regeneration; Playwright runs the web UI with the command layer mocked and asserts an aria snapshot;
`pnpm licenses list` passes the allow-list.**

Status: **all five are met on this Windows host**, with the macOS half of the OS matrix configured in
CI but not executed here (no macOS hardware in this session — §9 says exactly what remains).

---

## 0. What was built, in one page

| layer | deliverable | where |
| --- | --- | --- |
| web UI (React 19.3.1) | activity bar, workspace/file tree (React Aria `Tree`), tab strip (`Tabs`), read-only preview + step-7 placeholder, status bar (engine state · contract pair · version · transport · workspaces · gap), command palette (`ComboBox`+`Dialog`), About/diagnostics dialog, dark-theme tokens | `apps/codedon/src/{components,styles}` |
| framework-free view-models | `ShellState` reducer, `UiAction` vocabulary, tabs/tree/palette/engine models, SSE gap→resync rule, controller (side effects only) | `apps/codedon/src/lib/model/**` |
| typed command layer | 19 allowlisted commands, typed from generated bindings; a transport abstraction (Tauri / E2E bridge / honest "no shell") | `apps/codedon/src/lib/api/**` |
| generated bindings | ts-rs 12 from `codedon-api` (wire projections) + shell-local payloads + `commands.json` from `tauri::command_metadata!`; drift gates | `apps/codedon/src/lib/api/generated/**`, `apps/codedon/scripts/bindings.mjs` |
| Tauri shell (Rust) | window, native role-based menu, single-instance/window-state/dialog/notification/clipboard/deep-link/opener/autostart (all Rust-only), strict CSP, machine-enforced command allowlist | `apps/codedon/src-tauri/**` |
| engine client + supervisor | `engine.json`/`engine.token` reader, reqwest HTTP/SSE client, four-state supervisor with 1-2-4-8-16-30 s backoff, 5/60 s failure budget, idle-gated restarts, diagnostics | `apps/codedon/src-tauri/src/engine/**` |
| tests | 76 Rust tests (incl. 7 that spawn a real child engine and kill it), 63 Vitest tests, Playwright Chromium+WebKit suite with aria snapshots and axe | `apps/codedon/src-tauri/tests/**`, `apps/codedon/src/**/__tests__`, `apps/codedon/e2e` |
| packaging config | identifiers, icons (PNG/ICO/ICNS), NSIS per-user primary + MSI secondary, universal DMG config, macOS 15 floor, no updater keys | `apps/codedon/src-tauri/tauri.conf.json` |
| gates in CI | `ui` job on `windows-2025` + `macos-14`; `launch-smoke` job on `windows-2025` | `.github/workflows/ci.yml` |

The real running app (real `codedond`, a registered workspace, WebView2):

![The codedon shell running on Windows with a real engine](evidence/step6/app-window.png)

The screenshot is not a mock: the tree is the engine's `GET /v1/files` listing of this repository
(note the dimmed `target` row from the ignore rules), the status bar reads
`Ready · shell v1 · engine v1 · 0.1.0 · desktop shell · 1 workspace · step 6 shell`.

---

## 1. Versions actually installed (and the pins)

Exact pins live in `apps/codedon/package.json` (`save-exact`) and
`apps/codedon/src-tauri/Cargo.toml`. Measured with `node --version`, `pnpm --version`,
`rustc --version`, and the files themselves.

**Web**

| package | installed | research pin | note |
| --- | --- | --- | --- |
| react / react-dom | 19.3.1 | 19.3.1 | exact |
| react-aria-components | 1.22.1 | 1.22.1 | exact; `Tree` renders as `treegrid`, item content **must** be inside `TreeItemContent` (regression-tested) |
| @tanstack/react-virtual | 3.14.31 | 3.14.31 | pinned now for step 8/9 lists |
| @tauri-apps/api | 2.13.0 | 2.13.0 | the only Tauri npm package in the webview |
| @tauri-apps/cli | 2.13.0 | 2.13.0 | dev/build tooling only |
| vite | 8.4.1 | 8.4.1 | Rolldown; build target `chrome124`/`safari17.4` |
| typescript | 6.0.3 | 6.0.3 | not 7.0.2: no compiler API / typescript-eslint peer `<6.1` |
| vitest / jsdom | 5.1.2 / 31.0.1 | same | |
| @testing-library/react / jest-dom | 16.3.3 / 8.0.0 | same | |
| @playwright/test / @axe-core/playwright | 1.65.2 / 4.14.1 | same | axe is dev-only MPL-2.0 |
| eslint / typescript-eslint / prettier | 10.16.0 / 8.74.0 / 3.10.1 | same | |
| @types/node | 26.6.11 | not pinned in research | needed for the config/e2e typecheck |
| node (runtime) | **26.13.0** | 26.14.0 | **deviation:** this host has 26.13.0; pinned as `engines: ">=26.13.0 <27"` and `26.13.0` in CI |
| pnpm | **12.9.1** | 12.25.1 | **deviation:** this host has 12.9.1; `packageManager` and CI pin 12.9.1. `minimumReleaseAge` is active in it (proved by the install error below) |

**Rust shell**

| crate | installed | research pin |
| --- | --- | --- |
| tauri / tauri-build | 2.13.0 / 2.8.0 | exact |
| tauri-plugin-single-instance / window-state / dialog / notification / clipboard-manager / deep-link / opener / autostart | 2.5.5 / 2.5.1 / 2.9.0 / 2.8.1 / 2.5.0 / 2.6.3 / 2.7.3 / 2.7.0 | exact |
| ts-rs | 12.0.1 | exact |
| reqwest | 0.13.5 | ≥0.12 in the architecture; 0.13.5 is the current stable at the pin date; built with `default-features = false` + `json`,`stream`,`query` (no TLS: loopback only) |
| tokio / serde / serde_json / thiserror / tracing / zeroize | 1.54.1 / 1.0.229 / 1.0.154 / 2.0.21 / 0.1.44 / 1.9.2 | workspace pins |
| rustc / cargo | 1.99.0 | 1.99.0 `rust-toolchain.toml` |

**Deliberate deviations, recorded because they change the letter of the research:**

1. **Node 26.13.0 / pnpm 12.9.1 instead of 26.14.0 / 12.25.1.** These are the installed toolchain on
   the machine that built the step. Pinning what is not installed would make the lockfile and CI
   disagree with the only evidence produced. The `engines`/`packageManager`/CI pins all say
   `26.13.0`/`12.9.1`; upgrading is a three-line change plus a lockfile regeneration.
2. **`minimumReleaseAge` exclusions are explicit, not a blanket disable.** The first
   `pnpm install` failed with `ERR_PNPM_NO_MATURE_MATCHING_VERSION` naming `vite@8.4.1`,
   `@vitejs/plugin-react@6.3.1` and `playwright*@1.65.2` as younger than 24 h. Those exact
   research pins are enumerated in `pnpm-workspace.yaml` under `minimumReleaseAgeExclude`; the
   policy is otherwise on.
3. **`ts-rs` 12 has no `no-bigint` feature** (checked against the 12.0.1 feature list): it emits
   `bigint` for every `u64`. The generated `u64`/`Option<u64>` fields are therefore annotated
   `#[ts(type = "number")]` / `#[ts(type = "number | null")]` individually, so the TypeScript sees
   JSON numbers, not `bigint`.
4. **The bindings are a projection module, not `#[derive(TS)]` on the wire types.** Half the wire
   types live in `codedon-model` and implement `Serialize`/`Deserialize` by hand
   (`AbsolutePath`, `Timestamp`, `WorkspaceId`, `FileDigest`, `RootRelativePath`, `EventEnvelope`,
   `SseGap`), which `ts-rs` cannot see, and `codedon-model` must not take a codegen dependency
   (§3.2 rule 1). `crates/api/src/bindings.rs` (feature `ts-export`, private module) declares one
   view per wire type; its tests load **every contract golden** from `contract/v1/golden/`,
   deserialize it as the real type, then as the view, and require the re-serialized JSON to be
   identical. A wire change without a matching view/regeneration fails in Rust, not only in `git
   diff`.
5. **The shell crate is a separate cargo workspace** (`[workspace]` in
   `apps/codedon/src-tauri/Cargo.toml`, `exclude`d by the root). Its build embeds the web bundle
   (`tauri::generate_context!` reads `apps/codedon/dist`), so leaving it out keeps the existing
   root Rust gates (`cargo fmt/clippy/test --workspace`) unchanged and Node-free, exactly as the
   step brief asks; the UI CI job runs the shell's own `fmt/clippy/test/deny`.
   Consequence: `cargo build` in `src-tauri` requires a `pnpm build` first (documented in §8).

---

## 2. The Tauri shell

### 2.1 Security model (the four boundaries, actually wired)

1. **No plugin JS in the webview.** `package.json` has exactly two `@tauri-apps/*` packages
   (`api`, `cli`); there is no `@tauri-apps/plugin-*` import anywhere. All eight plugins are
   initialised from Rust (`src/platform.rs`) and used through Rust traits only.
2. **Machine-enforced command allowlist.** `build.rs` calls
   `tauri_build::AppManifest::new().commands(COMMAND_ALLOWLIST)`; `tauri-build` autogenerates
   `allow-<command>`/`deny-<command>` permissions; `capabilities/main.json` grants exactly those
   plus `core:event:allow-listen`/`allow-unlisten` and **no plugin/OS permission**
   (`tests/bindings.rs` parses the capability file and fails if a `plugin:`/`fs:`/`shell:`/`window:`
   permission appears).
3. **No `fs`/`shell`/`http`/`log` plugin.** Not direct dependencies (`policy.test.ts` asserts it;
   `cargo deny` audits the graph). `tauri-plugin-fs` appears **transitively** through
   `tauri-plugin-dialog` (its file-path helper) — it is not initialised, not granted and not
   reachable from JS; recorded here so the G6-10 reading is precise.
4. **Strict CSP.** Release `app.security.csp` is
   `default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self';
   connect-src ipc: http://ipc.localhost; media-src 'none'; object-src 'none'; frame-src 'none';
   worker-src 'self' blob:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'` — and the
   policy test asserts `script-src` contains no `data:`/`blob:` (the Tauri advisory makes nonce
   hardening void), no `'unsafe-eval'`, no `'unsafe-inline'`. `devCsp` is a documented superset
   (`'unsafe-inline'` for the Vite preamble, `ws://localhost:1420` for HMR) and is never the release
   policy. `withGlobalTauri: false`, `freezePrototype: true`,
   `dangerousDisableAssetCspModification: false`, asset protocol disabled.
   **Measured:** the packaged-asset path was exercised by the launch smoke; the webview reported
   `cspViolations: 0` (§5).
5. Navigation/window hardening: no remote content is rendered; no `asset:` protocol; devtools off in
   the window config and behind a `devtools` cargo feature (never enabled by a release build).

The Tauri isolation pattern is **not** adopted (research §3.3 records the same decision and its
re-open trigger).

### 2.2 Commands (the complete allowlist, 19)

Registered in `src/commands/mod.rs`, listed in `src/commands/allowlist.rs`, checked three ways
(`tauri::command_metadata!` names *and* argument names, capability identifiers, TS client keys):

```
engine_status  engine_health  engine_restart
workspace_list  workspace_create  workspace_open  workspace_close  workspace_trust
files_list  files_stat  files_read  files_write
events_subscribe  events_unsubscribe
app_info  app_ready  dialog_pick_folder  clipboard_write_text  notification_show
```

Argument names as the webview passes them (`commands.json`): `request` (create/write/clipboard/
notification), `workspace` (id string), `query` (list/stat/read), `report` (app_ready), `channel` +
`request` (events_subscribe), `subscriptionId` (unsubscribe), and argument-less commands. Injected
`State`/`AppHandle` arguments are filtered out by the Rust generator.

Every command is a thin proxy: validate → engine call or OS adapter → typed result. The
mutating commands (`workspace_*`, `files_write`) hold an **activity lease** so the supervisor's idle
gate defers a restart while they are in flight.

### 2.3 Error mapping

One envelope across both hops: the engine's `{ok:false, code, message, details?}` plus `retryable`
(the engine derives it from its closed code vocabulary; the shell computes it for shell codes).
`ShellError` is generated to TypeScript; `toCommandFailure` normalises any rejection; unknown shell
codes are a closed list in `src/error.rs` (unit-tested for snake_case uniqueness).

---

## 3. Generated bindings and the drift gate

Generation: `pnpm bindings:export` runs

1. `cargo test -p codedon-api --features ts-export --lib export_bindings` → the wire projections
   (`HealthResponse`, `Workspace*`, `File*`, `ApiError`, `EngineState`, `ContractInfo`, …);
2. `cargo test --manifest-path src-tauri/Cargo.toml --lib --features custom-protocol export_bindings`
   → shell-local payloads (`EngineStatus`, `ShellError`, `UiAction`, `EngineEventFrame`, …);
3. `cargo test --manifest-path src-tauri/Cargo.toml --test bindings export_commands_registry` →
   `commands.json`.

Drift: `pnpm bindings:check` regenerates and then fails on any
`git status --porcelain apps/codedon/src/lib/api/generated` output. Additional gates in the same
Rust test file: registry == allowlist (order included, no duplicates), capability == allowlist, and
no `plugin:`/OS permission.

**TypeScript side:** `src/lib/api/__tests__/commandClient.test.ts` invokes every wrapper against a
recording transport and compares the command name and **argument keys** with `commands.json`. So
renaming a Rust command argument fails in Rust *and* TypeScript.

Path shape, generated at step 6 (41 type files + `commands.json`), committed.

---

## 4. The engine client and the restart supervisor

### 4.1 Discovery and the token boundary

- Data directory: explicit `--data-dir` → `CODEDON_DATA_DIR` → platform default
  (`%LOCALAPPDATA%\codedon`, `~/Library/Application Support/codedon`). The shell always passes
  `--data-dir` to the engine, so the two cannot disagree; a relative path is refused
  (`engine/data_dir.rs`, unit-tested with an injected environment reader).
- `engine.json`: parsed by a `deny_unknown_fields` mirror; **a committed fixture captured from a
  real engine run** (`apps/codedon/src-tauri/tests/fixtures/engine.json`) is the drift tripwire. A
  missing record is `NotRunning`; a malformed/stale record falls through to a spawn.
- `engine.token`: 64 lowercase hex chars, held in `zeroize::Zeroizing`, `Debug` redacted, deliberately
  neither `Serialize` nor `PartialEq` (the type cannot leak through a command result). A test asserts
  the token string appears in no status payload and that even the token *path* does not.
- **Windows for the shell only:** `connect-src` allows `ipc:` (plus Tauri's `http://ipc.localhost`),
  never `http://127.0.0.1:<port>`; a page `fetch` to the engine is blocked by CSP. The token never
  enters JS (`policy.test.ts` scans every generated binding for `engine.token`/`token_path`/
  authorization headers).

### 4.2 Supervisor state machine (the step-6 observable)

`connecting | ready | restarting | failed`, with:

- backoff **1, 2, 4, 8, 16, 30 s cap** (`BackoffPolicy::default_ladder`, unit-tested);
- **5 failures in 60 s** → `failed` with diagnostics (data dir, record path, log path, last 20 stderr
  lines, engine binary, failure count);
- **contract mismatch is fatal immediately** (no retry loop) — the engine version pair is shown and
  the shell refuses to drive a different major;
- **idle gate:** a restart is deferred while any activity lease is held; a manual restart request is
  *refused with `restart_deferred`* (retryable) instead of being silently queued;
- `connecting` only for the first-ever attempt; once the engine has been ready, every attempt is a
  `restart` (a UI that says "connecting" after a crash would be lying);
- attached engines (a record that already answers) are **attached, not duplicated**, and stopped with
  `POST /v1/shutdown`; only a child the shell spawned itself is killed via its own process handle —
  no pid is ever signalled.

### 4.3 Proof: real child process, real HTTP, real kill

`src-tauri/tests/supervisor.rs` (7 tests) drives the **production supervisor** against
`codedon-fake-engine`, a small test double that writes the real discovery files and speaks the real
`/v1/health` JSON; the tests are ordinary `cargo test` (no mocks at the supervisor boundary):

| test | what it proves |
| --- | --- |
| `spawns_the_engine_reads_the_record_and_becomes_ready` | spawned child → record+token read → `ready`; the shell can no longer enqueue work after shutdown |
| `attaches_to_an_engine_it_did_not_start_and_stops_it_over_http` | attach path; `shutdown()` is `POST /v1/shutdown` (the child exits 0) |
| `kills_the_engine_and_recovers_through_restarting` | `taskkill /F` the engine mid-run; a 5 ms state sampler observes **`ready → restarting → ready`** (not just the end state); a new pid is spawned |
| `a_contract_mismatch_is_fatal_without_retries` | `v2` engine → `failed`, `engine_contract_mismatch`, not retryable, no retry loop |
| `three_failures_end_in_failed_with_diagnostics` | failure budget/backoff exhaustion with `failures == threshold` and diagnostics |
| `restart_is_deferred_while_an_activity_lease_is_held` | `restart()` refuses with `restart_deferred`; after the lease is released a **new** engine pid is observed |
| `the_token_never_appears_in_the_status_payload` | status JSON contains neither the token nor the token path |

That is the §2.4 gate in executable form. The UI's side of it (banner, status-bar label, diagnostics
dialog) is covered by the component and browser tests in §6.

### 4.4 SSE forwarding

`events_subscribe` opens `GET /v1/events` (filter query + `Last-Event-ID`), parses SSE frames
incrementally in Rust, and forwards a typed `Channel<EngineEventFrame>` (`event | gap`). The channel
is dropped on unsubscribe — an explicit end-of-stream signal, never "the promise resolved" (the
research's E42 trap). Gap frames pass through unchanged and the UI's rule is "a gap always means
refresh"; there is no silent continuity. The event views are parsed from the **contract goldens** in
`tests/event_view.rs` (EventEnvelope, SseGap, the six-value GapReason vocabulary).

---

## 5. The launch smoke (a real app, a real engine)

`codedon --smoke --smoke-report <file> [--data-dir <dir>] [--engine-bin <path>]` boots the same
`main` a user runs, then waits for **both** (a) the supervisor to reach `ready` and (b) the webview to
call `app_ready` (React root painted, CSP violations counted), writes a JSON report, stops the
engine, and exits 0/3.

Measured report (`apps/codedon/.smoke/smoke-real-engine.json`, real `target/debug/codedond.exe`,
WebView2):

```json
{
  "ok": true,
  "engineState": "ready",
  "health": {
    "engineVersion": "0.1.0", "engineState": "ready",
    "contractVersion": "v1", "schemaRevision": 3, "dbUserVersion": 1,
    "pid": 77928, "startedAt": "2026-12-02T14:24:36.884Z", "uptimeMs": 114,
    "dataDir": "…/apps/codedon/.smoke/data",
    "registeredWorkspaces": 0, "openWorkspaces": 0, "watcherRoots": 0, "ringEntries": 0
  },
  "webview": {
    "rendered": true, "cspViolations": 0, "renderMs": 59, "theme": "dark",
    "viewportWidth": 1280, "viewportHeight": 780,
    "userAgent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) … Chrome/158.0.0.0 Safari/537.36 Edg/158.0.0.0"
  },
  "elapsedMs": 1569, "failure": null
}
```

Reading it honestly: the window is WebView2 (Edg/158 UA), the React root painted in 59 ms after
`performance.now()` in the page, **zero CSP violations**, the engine was the real daemon with a real
SQLite database (`dbUserVersion: 1` from the step-4 migration), and the whole process start → ready →
exit took **1.57 s** (inside the ≤2 s cold-start gate, on this machine; CI asserts only that the
smoke completes, not a wall-clock threshold).

The screenshot in §0 was captured from a second run with a real pre-registered workspace, so the
tree/status bar show real engine data.

CI runs the same smoke on `windows-2025` (`launch-smoke` job: build `codedond`, build the shell, run
`--smoke`, then `scripts/check-smoke.mjs` asserts `ok`, `ready`, rendered, `cspViolations === 0` and
the contract pair). **macOS is not smoke-tested here**: this session had no macOS hardware, and a
WKWebView launch on GitHub's macOS runners is not proven by this step. It is the WDIO layer's job
(step 12 plan), and the evidence says so rather than implying parity.

---

## 6. Accessibility and browser evidence

Widgets are React Aria (APG implementations); no hand-rolled `role="tree"`/`role="menu"`.

| layer | evidence |
| --- | --- |
| Vitest view-models | 63 tests: engine-state mapping (incl. deferred/degraded/failed), reducer purity, tabs, tree flattening, palette ranking, SSE frame effect rule, error mapping, **plus policy tests** (CSP, no plugin npm deps, token-free bindings, capability grants) |
| Vitest component tests | the real `AppShell` over the real reducer: landmarks (`navigation`/`main`/`contentinfo`), status-bar honesty before data, engine failure banner + Diagnostics button, gap notice, tree rows from the mocked engine listing, read-only preview, Ctrl+K palette with the shared action list |
| Playwright **Chromium** (WebView2 proxy) | 7 tests: shell render with engine data, aria snapshots (`navigation`, `contentinfo`), keyboard palette (Ctrl+K → filter → run → command invoked), file → preview, **axe zero violations** on the shell *and* with the palette open, and the honest "no shell" state |
| Playwright **WebKit** (WKWebView proxy) | the same suite, second project (see §9 for the one environment note) |
| Regression tripwire | `rac.tree.test.tsx` pins the RAC 1.22 contract that `TreeItem` content renders only inside `TreeItemContent` and that `Tree` exposes `treegrid`; without it the tree would silently render empty rows |

Honest limits: axe/aria snapshots prove the *browser* accessibility tree, not NVDA/VoiceOver speech;
the recorded screen-reader scripts remain the gate for that (research §8.3, re-run at steps 7/9).
No colour-contrast violation remains (the step found and fixed one: `--text-muted` at 4.34:1 →
`#8b98a6`, now > 4.5:1 on the sidebar/palette surfaces).

---

## 7. Gates run for this step (commands + results)

Web (`apps/codedon`):

| command | result |
| --- | --- |
| `pnpm install --frozen-lockfile` | OK (after the documented `minimumReleaseAge` exclusions) |
| `pnpm fmt:check` | All matched files use Prettier code style |
| `pnpm lint` (ESLint 10 + typescript-eslint 8, boundary rules) | OK |
| `pnpm typecheck` (app + tests + tooling, TS 6.0.3) | OK |
| `pnpm test` | 7 files, **63 tests passed** |
| `pnpm exec playwright test` (chromium + webkit) | **14 passed** (7 per project) |
| `pnpm build` | OK; initial shell ~11.4 KiB gzip + vendor-react 64.8 KiB + vendor-aria 81.2 KiB (research measured 144.1 KiB for the same layer) |
| `pnpm licenses:check` | passed: 19 shipped, 208 total packages; MPL-2.0 only for dev-only axe + Vite's lightningcss |
| `pnpm third-party:web:check` | `docs/THIRD_PARTY-WEB.md` matches the installed graph |
| `pnpm bindings:check` | clean (generated files committed) |

Shell (`apps/codedon/src-tauri`, separate workspace):

| command | result |
| --- | --- |
| `cargo fmt --all --check` | OK |
| `cargo clippy --all-targets --features custom-protocol -- -D warnings` | OK |
| `cargo test --features custom-protocol` | **76 passed** (62 lib + 4 bindings/allowlist + 3 event-view goldens + 7 supervisor) |
| `cargo deny --config ../../../deny.toml check` | `advisories ok, bans ok, licenses ok, sources ok` |

Root workspace (unchanged gates, plus the new licence pins):

| command | result |
| --- | --- |
| `cargo fmt --all --check` / `cargo clippy --workspace --all-targets --locked -- -D warnings` | OK |
| `cargo test --workspace --locked` | all suites pass (api, core, model, storage, engine; ~500 tests in total) |
| `cargo deny check` | ok (licences incl. the recorded MPL exceptions) |
| `python tools/check_dag.py [--self-test]` | self-test 16 checks; gate passes (5 crates, all edges down) |
| `python tools/gen_third_party.py --check` | passes after regeneration (adds `ts-rs`/`ts-rs-macros`/`termcolor`) |
| `pwsh tools/check-licence-gate.ps1` | PASS — the AGPL fixture is rejected by cargo-deny |

### Licence footprint change

- npm: no new licence family. `lightningcss*` (MPL-2.0) is a **dev-only** Vite 8 CSS minifier; the
  licence gate allows MPL-2.0 only for it and the axe packages, never in the shipped graph.
- Rust: Tauri 2.13's `tauri-utils`/`dirs` graph brings five **unmodified, transitive** MPL-2.0
  crates: `cssparser`, `cssparser-macros`, `dtoa-short`, `selectors` (HTML parsing for Tauri's
  build-time CSP injection — not removable) and `option-ext` (platform directories). They are
  recorded as **per-crate exceptions with reasons** in `deny.toml`, not as a global allow-list entry;
  `cargo deny` still rejects any other MPL crate. This is the one policy deviation in the step and it
  is deliberate; reversing it means dropping Tauri's HTML/CSP pipeline or forking `dirs`.

---

## 8. Dev loop (G6-18)

Documented in [`ui-dev.md`](ui-dev.md). In short:

- `pnpm install && pnpm dev` → the shell UI in a browser at `http://localhost:1420`. In a plain
  browser there is **no desktop shell**, so the status bar says "no shell" and engine panels explain
  the state — it never fakes connectivity.
- `pnpm tauri dev` → the real shell + the real engine, HMR over the Vite websocket (this is the loop
  with the ≤1 s view-edit gate; not measured here, see §9).
- Rust-only work: `pnpm build` (writes `dist/`) then `cargo build/run` in `src-tauri` — required
  because the shell embeds the bundle at compile time.
- Tests: `pnpm test`, `pnpm test:e2e`, `pnpm bindings:check`, `pnpm licenses:check`.

---

## 9. What this step did **not** prove (and who does)

| item | status |
| --- | --- |
| macOS real WKWebView launch, real-engine restart, first-frame timing | not run (no macOS host). CI config for `macos-14` runs the web/shell tests, but the *real app* on macOS needs the WDIO layer (deferred with step 12). The WebKit Playwright project is a proxy, not WKWebView. |
| `pnpm tauri dev` HMR ≤1 s (G-11) | not measured here (would need the Tauri CLI dev loop); the config is in place (`devUrl`, `beforeDevCommand`, port 1420). |
| WDIO embedded-WebDriver real-app suite (G6-12) | deliberately not added: no `tauri-plugin-wdio*` dependency in the tree at step 6 (research §8.4 planned it for the real-app layer; the plan must land with the feature-gated release exclusion). |
| CodeMirror / editor, terminal, LSP panels | step 7/8/9; the editor area is an explicitly-labelled placeholder and reads files through the engine only for a read-only preview. |
| Signing, notarization, updater install/rollback, installer size, idle RSS | step 12 (config only here: identifiers/icons/NSIS+MSI+DMG targets, no updater keys, no signing). |
| Installer payload scan for axe/lightningcss, and idle-RSS budget | step 12 release scan; the *dependency graphs* are already gated here. |
| `THIRD_PARTY.md` coverage of the shell's Rust crates | **gap, stated:** the root generator audits the root workspace only. The shell's graph is audited by `cargo deny` in the UI CI job (licences/bans/sources/advisories) but is not listed in `THIRD_PARTY.md`; extending `tools/gen_third_party.py` to a second manifest is the follow-up (it needs a manifest-path flag plus a table marker for the shell). |
| Root `cargo test --workspace` on the app crate | by design: the shell is a separate workspace (see §1.4); the UI job runs its tests. |

---

## 10. Step-7 hand-off (what to build on, what not to duplicate)

1. **Editor seam.** `src/components/EditorPlaceholder.tsx` is the whole editor surface today: a tab
   (`src/lib/model/tabs.ts`) whose active id selects a read-only preview from `files_read`. Step 7
   replaces the preview body with a `CodeMirror 6` mount; it must keep the tab model and mount CM6
   *eagerly once opened* (no `React.lazy` on the keystroke path) inside the same `Tabs` panel.
2. **View-models stay framework-free.** Add `src/lib/model/document.ts` for save/conflict state and
   key it off `UiAction`s; do not put product rules in components or in the shell command layer.
3. **Commands and bindings.** Step 7's document commands become five edits: a `#[tauri::command]`
   handler, the allowlist entry, the registry in `tests/bindings.rs`, a TS wrapper in
   `lib/api/commands.ts`, and `pnpm bindings:export`. `pnpm bindings:check` will fail until all are
   present. Keep the command-error envelope and the `retryable` flag.
4. **Save/conflict contract.** `files_write` already sends `base_digest` (engine → `file_conflict`
   code) and returns `{entry, created, changed}`; step 7's `codedon-document` design (E1.2) should be
   wired through this command rather than a new transport.
5. **CSP/nonce.** The release CSP is `style-src 'self'`; CM6's runtime `<style>` injection will need
   Tauri's release nonce via `EditorView.cspNonce` (research §5.6 / U1). The smoke's
   `cspViolations: 0` is the baseline that must stay 0 once CM6 mounts; add a packaged-build probe
   for the nonce's readability before wiring it.
6. **Accessibility.** Keep the tab list/`.cd-status` landmarks; the editor must expose CM6's
   contenteditable a11y (not a paged canvas); extend the recorded screen-reader plan (research §8.3)
   to the editor journeys.
7. **Do not** add `@codemirror/*` to the initial bundle: keep `manualChunks` splitting (research
   §5.1) and the initial shell near the measured 144 KiB gzip.
8. **macOS:** before step 7 closes, either run the real app on macOS or explicitly carry the gap into
   step 8/12 with the WDIO plan; do not treat the WebKit Playwright project as WKWebView evidence.

---

## 11. File map (new/changed for this step)

```
apps/codedon/
  package.json  pnpm-lock.yaml  pnpm-workspace.yaml  .npmrc  .prettierrc.json  .prettierignore
  index.html  vite.config.ts  vitest.config.ts  playwright.config.ts
  eslint.config.js  tsconfig.json  tsconfig.test.json  tsconfig.node.json
  scripts/{bindings,check-licences,gen-third-party-web,check-smoke}.mjs
  src/
    main.tsx
    components/  (AppShell, ActivityBar, Sidebar, EditorPlaceholder, StatusBar, CommandPalette,
                  EngineBanner, AboutDialog, useShell.tsx, shell.css, __tests__/)
    lib/api/     (transport.ts, commands.ts, events.ts, generated/*, __tests__/)
    lib/model/   (shellReducer, shellController, engineModel, tabs, tree, palette, store, __tests__/)
    lib/platform/ (reserved for webview-difference branches; the UI needs none yet)
    styles/      (tokens.css, global.css)
    test/        (setup.ts, fakes.ts)
  e2e/shell.spec.ts
  src-tauri/
    Cargo.toml  build.rs  tauri.conf.json  capabilities/main.json  icons/*
    src/{lib,main,app,menu,platform,smoke,error}.rs
    src/engine/{mod,data_dir,record,token,binary,client,event_view,status,supervisor}.rs
    src/commands/{mod,allowlist,app,engine,workspaces,files,events}.rs
    src/bin/fake_engine.rs          (test double; not in the product path)
    tests/{supervisor,event_view,bindings}.rs  tests/fixtures/engine.json
docs/{scaffold-step6-evidence.md,ui-dev.md,THIRD_PARTY-WEB.md,evidence/step6/app-window.png}
.github/workflows/ci.yml            (ui + launch-smoke jobs added; the Rust gates job is unchanged)
deny.toml                           (five recorded per-crate MPL-2.0 exceptions)
Cargo.toml                          (the shell workspace is excluded from the root workspace)
crates/api/{Cargo.toml,src/lib.rs}  (optional `ts-export` feature)
crates/api/src/bindings.rs          (wire projections + golden round-trip tests)
THIRD_PARTY.md                      (regenerated: ts-rs et al.)
```
