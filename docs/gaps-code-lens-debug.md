# Gap record — code-lens debug and update-test actions (real RA lens → bounded build + DAP launch / snapshot-update job)

*Closes the two follow-ups named in [`gaps-real-code-lens.md`](gaps-real-code-lens.md) §6 items 1–2:
"`rust-analyzer.debugSingle` is not advertised, so rust-analyzer emits no Debug lens" and
"`rust-analyzer.updateTest` is disabled in the compiled defaults".*

**Contract: no change.** No route, wire type, `VERSION`, golden, `SCHEMA_REVISION` or `ErrorCode`
was added or altered. Both actions ride in the existing opaque
`LspExecuteCommandResponse.result` value (like the run job before them), and their confirmation
tokens are values of the existing `LspExecuteCommandRequest.confirm: string` field. The engine
re-derives every plan from the lens arguments and never trusts the client.

---

## 1. What the real server advertises (rust-analyzer 1.99.0)

The installed server is the same one the previous round used (outside the tree, not committed):
**rust-analyzer 1.99.0 (b940084d 2026-09-28)**, `workspace/configuration` answered from the merged
client settings, position encoding UTF-16.

A purpose-built LSP probe (Node, raw JSON-RPC over stdio, no repository code) drove the server with
the client's capability list plus `rust-analyzer.debugSingle`, and with the compiled lens defaults
(`lens.enable`, `lens.run.enable`, `lens.debug.enable`, `lens.updateTest.enable` all true,
references on). Against a crate with `#[test]` fns and a local `expect_test` path dependency it
returned **17 lenses**, including every shape this round maps:

```text
rust-analyzer code lenses: 17
  rust-analyzer.runSingle        ← ▶ Run Tests / ▶ Run Test
  rust-analyzer.debugSingle      ← ⚙ Debug
  rust-analyzer.runSingle        ← ↺ Update Tests (Expect)
  <needs resolve> × 4            ← reference/impl lenses (codeLens/resolve)
  ...
workspace/configuration requests: 1
```

Exact wire facts (captured, then encoded as unit-test fixtures):

- **Debug lens**: command `rust-analyzer.debugSingle`, title `"⚙\u{fe0e} Debug"`, and its one
  argument is the **same cargo `Runnable`** the `▶ Run Test` lens carries. The server emits it only
  when `lens.debug.enable` is on **and** `experimental.commands.commands` contains
  `rust-analyzer.debugSingle`; `can_debug` excludes doctests.
- **Update Tests lens**: command `rust-analyzer.runSingle` (not a new command id), title
  `"↺\u{fe0e} Update Tests (Expect)"`, runnable label `"test snapshot_test + ↺ Update Tests
  (Expect)"` and `args.environment = { "UPDATE_EXPECT": "1", "RUSTC_TOOLCHAIN": … }`. The
  environment is the only machine-readable marker that separates it from a plain run
  (`crates/ide/src/runnables.rs::UpdateTest::env`: `UPDATE_EXPECT`, `INSTA_UPDATE`, `SNAPSHOTS`).
- Both commands are **client-side**: `workspace/executeCommand` with either returns JSON-RPC
  `-32601 unknown request` (re-verified in the real test, printed below). The editor owns both
  actions; the engine maps them, never forwards them.
- A crate-root `test-mod` runnable carries `executableArgs: ["", "--nocapture"]`: the empty entry is
  the "all tests" filter. The planner normalizes that empty filter away for test/bench runnables
  (`cargo test -- --nocapture` is the same run); it is still refused for a `run` binary, where an
  empty argv would be a real program argument.

## 2. What changed

### 2.1 LSP crate (`crates/lsp`)

- `client.rs`: `CLIENT_COMMAND_IDS` gained `rust-analyzer.debugSingle` — the capability gate without
  which rust-analyzer never emits the Debug lens. The list stays the closed set the engine can
  honour.
- `registry.rs`: compiled rust-analyzer defaults now enable `lens.debug.enable` and
  `lens.updateTest.enable` (both were deliberately off while the actions were unwired). The user
  layer still wins (the existing merge test was extended).
- `features.rs`:
  - `RUST_ANALYZER_DEBUG_SINGLE` / `is_debug_command` / `is_client_runnable_command`.
  - `RUNNABLE_UPDATE_ENV` and update classification in `runnable_plan`: an update runnable keeps
    its test/bench/`insta` cargo plan **and** the allow-listed update variables; a runnable that
    carries an update variable with a non-test subcommand is `runnable_update_not_test`; a runnable
    without one never receives an update variable.
  - `DebugPlan` + `debug_plan`: the bounded build plan derived exactly like the rust-analyzer VS
    Code extension's `Cargo.artifactSpec` (`run` → `build`; `test`/`bench` gain `--no-run`; the
    cargo invocation gains `--message-format=json`; `executableArgs` are appended). Refusals:
    `debug_not_cargo`, `debug_unsupported_subcommand`, `debug_update_runnable`, plus the shared
    override/malformed/argument/length tokens.
  - `executableArgs` validation now allows and normalizes rust-analyzer's empty root-module test
    filter; cargo flags still refuse an empty entry.

### 2.2 Engine (`crates/engine`)

- **New `src/debug_lens.rs`** (pure, unit-tested): parses cargo's `--message-format=json` stream
  into compiled artifacts (the VS Code extension's `Cargo.getArtifacts` rule: binary, not a build
  script, or a test-profile artifact), requires **exactly one** candidate
  (`debug_target_unresolved` / `debug_target_ambiguous`), selects the detected Rust debugger from
  `codedon_dap::detect::ADAPTERS` in preference order **codelldb → lldb-dap** (a detected `debugpy`
  is Python-only and is never chosen), composes the CodeLLDB/lldb-dap `launch` configuration, and
  proves the compiled program is inside the trusted workspace.
- `services.rs`:
  - `code_lenses` classifies `debugSingle` through `debug_plan` exactly like `runSingle`: executable
    when the plan is safe, otherwise a read-only row with the stable refusal token. Unknown
    commands keep the `client_command` refusal; nothing is forwarded to the server.
  - `execute_command` intercepts both client commands **before any server contact**. Confirmation
    tokens: `"run"` (plain run), `"update-test"` (snapshot update) and `"debug"` (build + DAP
    launch); missing or wrong token → the existing `lsp_confirmation_required` (403). A runnable
    the planner refuses → the existing `lsp_capability_missing` (422) with `reason`.
  - The run job path now submits `kind:"lsp_update_test"` (instead of `lsp_runnable`) for an update
    plan, keeps the update environment in the job (`env_names` proves it), and echoes
    `"update_test": true` in the opaque result.
  - The debug path (`run_debug`): trust + cwd checks → adapter detection through the DAP service
    (no adapter = the DAP crate's typed `dap_adapter_not_found`, HTTP 404) → the bounded cargo build
    (180 s, 8 MiB combined output, `kill_on_drop`) → one compiled artifact → workspace containment
    → `DapService::create` with the validated launch configuration. The response carries the build
    argv, the launch config, and the real `DapSessionView`. The adapter/session/event path is the
    same one the Debug dock uses.
  - `LspService` now holds the `DapService` (composition order in `http/mod.rs` changed: the debug
    service is built before the LSP service).
- No new error code: the debug route reuses the DAP codes and the LSP command-refusal codes.

### 2.3 UI (`apps/codedon`)

- `lib/lsp/model.ts`: `debugLensPreview` (the exact bounded build argv the engine will run, display
  only), `updateTestLensPreview` (argv + the update environment names), `codeLensAction`
  (`run | debug | update-test | command | navigate | read-only`), `debugLensResult` (session id,
  adapter, program, state) and `runnableIsUpdateTest`.
- `components/editor/lspExtensions.ts`: the lens button's tooltip/aria-label/`data-action` now name
  the action class — a Debug lens says it builds then starts a debug session, an update lens says it
  rewrites test snapshots. Native `<button>` (focusable, Enter/Space) as before.
- `components/Editor.tsx`: two dedicated confirmation dialogs (`role="alertdialog"`, labelled by the
  lens title) preview the **build + debuggee** for a Debug lens and the **cargo argv + update
  environment** for an update lens; the confirmation sends `debug` / `update-test` respectively. A
  started Debug session gets a banner with the session id, adapter and program and an **Open Debug**
  link (`dock.debug`); a started update job gets the existing polling job banner plus
  "(snapshot update)".

## 3. Real-server results (recorded)

Runner (Windows host; the servers are outside the tree, not committed):

```powershell
$env:PATH = "$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;" +
            "$env:USERPROFILE\.codedon-lsp\node_modules\.bin;" + $env:PATH
cargo test -p codedon-lsp  --test real_servers --offline -- --ignored --nocapture --test-threads=1
cargo test -p codedond     --test real_lsp     --offline -- --ignored --nocapture --test-threads=1
```

### 3.1 Protocol half — `crates/lsp/tests/real_servers.rs` (PASS)

```text
rust-analyzer: Some("rust-analyzer 1.99.0 (b940084d 2026-09-28)") (path)
rust-analyzer code lenses: 17 (rust-analyzer.runSingle, rust-analyzer.debugSingle,
  rust-analyzer.runSingle, <needs resolve> × 4, rust-analyzer.runSingle,
  rust-analyzer.debugSingle, rust-analyzer.runSingle, … , rust-analyzer.runSingle)
codeLens/resolve: <needs resolve> -> rust-analyzer.showReferences
runnablePlan: label="test-mod " argv=["cargo","test","--package","real_lens_fixture","--lib",
              "--","--nocapture"] env=["RUSTC_TOOLCHAIN"]
debugPlan:    label="test-mod " build_argv=["cargo","test","--package","real_lens_fixture",
              "--lib","--no-run","--message-format=json","--","--nocapture"]
              executable_args=["--nocapture"] wants_test=true
executeCommand debugSingle: language server rejected `workspace/executeCommand`:
              ResponseError { code: -32601, message: "unknown request", data: None }
updatePlan:   label="test-mod  + ↺ Update Tests (Expect)"
              argv=["cargo","test","--package","real_lens_fixture","--lib","--","--nocapture"]
              env=["RUSTC_TOOLCHAIN", "UPDATE_EXPECT"]
```

### 3.2 Engine half — `crates/engine/tests/real_lsp.rs` (PASS)

```text
engine code lenses: 12 ([(Some("rust-analyzer.runSingle"), None),
  (Some("rust-analyzer.debugSingle"), None), (Some("rust-analyzer.runSingle"), None),
  (Some("rust-analyzer.showReferences"), Some("client_command")), … ])
run result: job kind lsp_runnable argv ["cargo","test","--package","real_lsp_fixture",
            "--lib","--","--nocapture"] label "test-mod "
debug lens: executable=true refused=None
debug refusal (no adapter on this host): ApiErrorBody { code: DapAdapterNotFound,
  message: 'no usable debug adapter "codelldb": no Rust debug adapter detected
  (codelldb or lldb-dap); install CodeLLDB or lldb-dap' }
update lens: label="test-mod  + ↺ Update Tests (Expect)"
update job: job-01a240b2c7de… argv cargo test … -- --nocapture (kind lsp_update_test,
  env_names [RUSTC_TOOLCHAIN, UPDATE_EXPECT])
```

The debug **launch path** itself is proven separately with the real separate fake-DAP process
(`crates/engine/tests/index_lsp.rs`, §4): a real tiny cargo crate is built, the compiled artifact is
resolved from cargo's JSON stream, and a session starts in state `initializing` on the
codelldb-configured adapter. On this verification host neither codelldb nor lldb-dap is installed, so
the *real* engine run refuses with the typed DAP code above — an honest refusal, not a fake run. The
installed `debugpy` adapter is Python-only and cannot debug a Rust test binary, so it is never a
candidate for a rust-analyzer lens.

## 4. Deterministic coverage (the gates that always run)

- `crates/lsp/src/features.rs`: the captured real debug/update arguments become the exact bounded
  build/update plans; the root-module empty filter normalizes; `insta`'s `cargo insta test` keeps
  its subcommand + `INSTA_UPDATE`; `SNAPSHOTS=overwrite` marks an update; a shell debug runnable,
  a `check` debug runnable, an update-marked debug runnable, an override-cargo, malformed and
  over/empty-argument inputs are typed refusals; the token strings are asserted.
- `crates/lsp/src/registry.rs`: the compiled defaults enable debug/update lenses; the user layer
  wins over them.
- `crates/lsp/src/client.rs`: the advertised capability list contains `rust-analyzer.debugSingle`.
- `crates/lsp/src/bin/codedon-fake-lsp.rs`: new `--debug-lens` matrix returning the real 1.99.0
  shape (Run + Debug share a runnable, Update carries `UPDATE_EXPECT=1`, a shell Debug lens is the
  refusal).
- `crates/engine/src/debug_lens.rs` (unit): artifact parsing (binary vs test vs build script),
  zero/several candidates, adapter preference (codelldb → lldb-dap; debugpy never), launch config,
  workspace containment, and that both adapter ids really register `rust` in the DAP registry.
- `crates/engine/tests/index_lsp.rs`: the four-lens matrix classifies (Debug + Update executable,
  shell debug refused `debug_not_cargo`); every client action is 403 without the exact token
  (`run` is not accepted for `update`/`debug`); the update becomes a `lsp_update_test` job whose
  `env_names` contains `UPDATE_EXPECT`; the debug action runs a **real cargo build** and starts a
  **real DAP session** (`codelldb`, state `initializing`), and a shell debug runnable stays a 422
  `debug_not_cargo`.
- UI: Vitest model tests (build preview, run→build, empty filter, update detection, action
  classification, session/job result parsers); CM6 browser tests (Debug and update lenses expose
  their `data-action` and their own tooltips); Playwright `gaps.lsp-remaining.spec.ts` — a Debug
  lens is activated with the keyboard, its dialog previews the build, the confirmation sends
  `confirm:"debug"`, and the banner names the real session; an update lens warns, sends
  `confirm:"update-test"` and shows the snapshot-update job banner. Both browsers, axe 0.

## 5. Bounds and refusals (explicit)

| boundary | rule |
| --- | --- |
| server commands | only the closed client-command set (`runSingle`, `debugSingle`, the two navigational ones) is interpreted; every other command keeps the read-only `client_command`/`capability_missing` refusal; nothing arbitrary is forwarded |
| confirmation | `run` / `update-test` / `debug` are distinct tokens; a missing or wrong token is 403 `lsp_confirmation_required` before any process starts |
| debug build | `cargo` only (`overrideCargo` refused), cwd must be the workspace root, 180 s timeout, 8 MiB stdout+stderr cap, kill on drop, exit status checked |
| debuggee | exactly one compiled artifact, canonicalized inside the trusted workspace, arguments from the runnable's bounded `executableArgs` |
| adapter | detected codelldb/lldb-dap only; none installed = typed `dap_adapter_not_found` (HTTP 404), never a guessed debugger |
| update job | durable B3 job `kind:"lsp_update_test"`, update variables allow-listed (`UPDATE_EXPECT`, `INSTA_UPDATE`, `SNAPSHOTS`), `cargo insta` requires `cargo-insta` (a normal job failure with its bounded log otherwise) |
| lens fetch | classification does not probe adapters (lens latency stays unchanged); the adapter refusal happens at execution, where the confirmation dialog already warns about it |

## 6. Remaining (named, not hidden)

1. **No codelldb/lldb-dap on the verification host**, so the real-server engine test records the
   typed refusal; the full launch path is proven with the real separate fake-DAP process and would
   use an installed CodeLLDB unchanged. Installing CodeLLDB (VSIX/extension directory or
   `CODEDON_DAP_ADAPTER_CODELLDB`) needs no code change.
2. **`debugpy` is installed but irrelevant to these lenses**: it debugs Python, and a
   rust-analyzer lens names a Rust cargo target. The adapter choice is language-driven.
3. **The debug build is synchronous and has no progress UI** (bounded 180 s). A very large cold
   build can hit `debug_build_timeout`; a job-based build phase would be a separate UX change.
4. **Only `launch` is mapped**, not a user-supplied attach configuration: a debug lens names a
   compiled artifact, not a process.
5. **`insta` update lenses depend on `cargo-insta`** being installed; the plan and environment are
   right, the job reports the missing subcommand honestly.
6. **Lens classification is host-independent**: a Debug lens is executable even when no adapter is
   installed (the confirmation dialog and the typed execution refusal carry that information);
   pre-probing during `code_lenses` was deliberately avoided to keep lens fetches fast.
7. **The UI e2e suite still uses the deterministic bridge**, not real servers; real-server evidence
   stops at the engine HTTP boundary (the same boundary the Tauri shell calls).

## 7. Files

- lsp crate: `src/{features.rs,client.rs,registry.rs,lib.rs}`, `src/bin/codedon-fake-lsp.rs`,
  `tests/real_servers.rs`
- engine: `src/{debug_lens.rs (new),services.rs,http/mod.rs,lib.rs}`, `tests/{index_lsp.rs,real_lsp.rs}`
- UI: `apps/codedon/src/lib/lsp/model.ts`,
  `apps/codedon/src/lib/lsp/__tests__/model.test.ts`,
  `apps/codedon/src/components/editor/lspExtensions.ts`,
  `apps/codedon/src/lib/editor/__tests__/editorView.browser.test.ts`,
  `apps/codedon/src/components/Editor.tsx`, `apps/codedon/e2e/{bridge.ts,gaps.lsp-remaining.spec.ts}`
- docs: this file, [`PARITY-GAPS.md`](PARITY-GAPS.md),
  [`gaps-real-code-lens.md`](gaps-real-code-lens.md) §6 items 1–2

## 8. Repository gates run for this round

| gate | command | result |
| --- | --- | --- |
| fmt (Rust) | `cargo fmt --all --check` | PASS (only this round's files needed formatting before the check) |
| fmt (UI) | `pnpm fmt:check` | PASS for this round's files; the check still flags a **concurrent sibling's untracked** `apps/codedon/e2e/ux-refinement.spec.ts` (not part of this round) |
| clippy | `cargo clippy --workspace --all-targets -- -D warnings` | PASS |
| tests (affected crates) | `cargo test -p codedon-lsp` (64 unit + 23 fake-matrix, 7 opt-in ignored); `cargo test -p codedond --lib` (187 + 1 ignored); `cargo test -p codedond --test index_lsp` (22); `cargo test -p codedon-dap` (49 + 25 + 4); `cargo test -p codedond --test dap` (12 + 1 ignored); `cargo test -p codedon-api` (87 + 8) | PASS |
| real-server opt-in | the two tests in §3 | PASS |
| `cargo test --workspace` | one command | **NOT COMPLETED**: the parallel all-targets build failed with the host's "paging file is too small" (`os error 1455`) while a sibling was compiling; the per-crate suites above are the CI matrix's gates for the touched crates |
| deny | `cargo deny check` | advisories ok, bans ok, licenses ok, sources ok |
| DAG | `python tools/check_dag.py` | PASS — 19 workspace crates, every edge downward |
| licence | `pwsh tools/check-licence-gate.ps1` | PASS — the AGPL-3.0-only fixture is rejected (exit 4) |
| THIRD_PARTY | `python tools/gen_third_party.py --check` | PASS — no drift |
| UI typecheck/lint | `pnpm typecheck`, `pnpm lint` | PASS |
| UI unit/browser | `pnpm test` (49 files, 582 tests), `pnpm test:browser` (4 files, 64 tests) | PASS |
| UI e2e (this round) | `pnpm exec playwright test e2e/gaps.lsp-remaining.spec.ts --grep "debug lens\|update-test lens"` | **4 passed** (Chromium + WebKit), axe 0 |
| full e2e | `pnpm test:e2e` | **not a clean signal on this shared worktree**: a concurrent sibling's UI refactor (untracked `e2e/ux-refinement.spec.ts`, modified `Icons`/`ChromeResizers`/tokens) was in flight during the run. The first run recorded 421 passed / 15 flaky / 75 skipped; two unrelated WebKit Help tests failed twice but pass when rerun in isolation (`3 passed`, 1 skipped). The second run was further disturbed by the same concurrent edits. This round's own Playwright tests pass in isolation (row above). |

The full e2e capture tests also rewrote committed `docs/evidence/**` snapshots to the current
(concurrently edited) tree; those artefact diffs are not part of this round's feature work.

## 9. Follow-up (schema revision 44) — the debug build is a durable job

§6 item 3 above ("the debug build is synchronous and has no progress UI") is **closed** by a
separate job-based flow; the synchronous `execute_command confirm:"debug"` path stays for
compatibility only.

- **Contract (schema revision 44).** `POST /v1/lsp/code_lens/debug/start`
  (`LspDebugLensStartRequest {workspace, arguments, confirm}`) re-derives the same
  `codedon_lsp::debug_plan`, requires the same `confirm:"debug"` token, detects the same
  CodeLLDB/lldb-dap adapter **before** any build (so `dap_adapter_not_found` is still immediate),
  submits a `kind:"debug_lens"` job with the plan's argv/environment and returns **`202`**
  `LspDebugLensStartResponse {job, plan}` — no build runs inside the request.
  `GET /v1/lsp/code_lens/debug/{id}` returns `LspDebugLensStatusResponse {job, plan?, outcome}`;
  `outcome.state` is `pending|started|refused|failed|cancelled|interrupted`, `outcome.session` is
  the real `DapSessionView` and `outcome.refusal` the typed token.
- **Engine.** The mapper waits for the job through `GET /v1/jobs/{id}` (500 ms poll, bounded), reads
  the finished job's bounded log (the runner finishes the log before committing the terminal phase),
  strips the `[stdout]` prefixes and resolves the one artifact with the **same**
  `debug_lens::compiled_artifacts` rule — no second cargo parser. A truncated log is refused with
  `debug_build_output_too_large` instead of guessing. A failed (`debug_build_failed` /
  `debug_build_timeout`), cancelled or interrupted build starts **no** session. A successful build
  with zero/several artifacts or outside the workspace keeps the existing typed refusals
  (`debug_target_unresolved`, `debug_target_ambiguous`, `debug_program_outside_workspace`), and an
  adapter that vanished between start and launch reports `dap_adapter_not_found` /
  `debug_session_failed`. The session is started **at most once** and the mapping is idempotent;
  after an engine restart the durable job row is authoritative and a settled successful build
  reports `debug_lens_session_lost` rather than creating a session out of band.
- **Cancellation.** The UI's Cancel button calls the existing `POST /v1/jobs/{id}/cancel`; the mapper
  observes the settled `cancelled` phase and starts nothing.
- **UI.** `apps/codedon/src/components/Editor.tsx` starts the job after the (unchanged) build
  confirmation, shows the job id/phase with **Cancel** while queued/running, then the real session
  (Open Debug) or the typed refusal; `lib/lsp/model.ts` gained `debugLensOutcome` /
  `debugLensOutcomeSettled`. Shell commands `lsp_debug_lens_start` / `lsp_debug_lens_status` proxy
  the two routes; the generated bindings are re-exported.
- **Limitations (named).** The job->session mapping is in memory by design (a DAP session cannot
  outlive the engine), so a restart mid-build reports `interrupted` / `debug_lens_session_lost`; a
  `debug_lens` row retried from the Jobs panel runs the build but starts no session (start the lens
  again); the bounded 500 KB job log makes a very large JSON artifact stream a typed
  `debug_build_output_too_large` refusal.
