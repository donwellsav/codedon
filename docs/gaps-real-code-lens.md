# Gap record — real code lenses (workspace/configuration, resolve, confirmed runnable → job)

*Closes the two follow-ups named in [`gaps-real-lsp.md`](gaps-real-lsp.md) §7 items 1–2:
"code-lens `resolve` and `workspace/executeCommand` for rust-analyzer are covered by the fake matrix
only" and "`workspace/configuration` is answered with `null`s". The previous real-server round had
to record `code lenses: 0`; this round makes a real rust-analyzer emit, resolve and run its lenses
through the real client and the real `codedond` engine.*

**Contract: no change.** No route, wire type, `VERSION`, golden, `SCHEMA_REVISION` or `ErrorCode`
was added or altered. Everything the run result needs rides in the existing opaque
`LspExecuteCommandResponse.result` value; the runnable preview is derived in the editor from the
lens's existing `arguments`; the execution plan is re-derived (and bounded) by the engine, never
trusted from the client. This round ran while a sibling batch owned the combined contract bless;
it contributes nothing to the golden set.

---

## 1. Why rust-analyzer returned no lenses (the actual two causes)

The previous record hypothesised that the null `workspace/configuration` answer was the whole
cause. Driving the real server with a purpose-built LSP probe found **two independent gates**:

1. **The client never advertised `experimental.commands`.** rust-analyzer's code-lens handler
   emits a runnable lens only when `ClientCommandsConfig.run_single` (or `debug_single`) is true,
   and that is derived from the *client capability* list
   (`experimental.commands.commands`, `crates/rust-analyzer/src/config.rs::client_commands`). With
   no list, the runnable annotation produces no `CodeLens` at all. That is why the earlier run saw
   zero lenses even for a fixture with tests, and why a real `workspace/executeCommand`
   `rust-analyzer.runSingle` answers `-32601 unknown request`: the command is **client-side**, the
   editor owns the run.
2. **The reference lenses are setting-gated and the client answered `null`.** rust-analyzer's
   `lens.references.{adt,enumVariant,method,trait}.enable` fall back to `false`, and it only
   fetches `workspace/configuration` when the client sends `workspace/didChangeConfiguration`
   (not during the handshake). A client that only answers requests therefore keeps the server's
   defaults forever (legal, but no reference lens).

The rust-analyzer 1.99.0 config schema (`rust-analyzer --print-config-schema`) was dumped to
confirm the exact keys and fallbacks; the probe then produced **7 lenses** (4 unresolved reference
lenses + 3 resolved `Run Test` runnables) once both gates were addressed.

## 2. What changed

### 2.1 LSP crate — configuration provider (`crates/lsp/src/configuration.rs`, `registry.rs`, `client.rs`)

- New [`Configuration`] type: one server's settings keyed by the LSP configuration section
  (`rust-analyzer`, `formattingOptions`, …). `answer` returns one value per `workspace/configuration`
  item, in request order; a missing section is `null` (legal: the server keeps its default). A
  missing/unknown `section` is `null` too.
- New `ServerDescriptor::configuration_sections` / `default_settings` and
  `LspConfig::configuration(id)`: compiled per-server defaults are deep-merged under the user layer's
  `settings` object (a section map, or the primary section's value for a single-section server).
  Compiled defaults exist only for rust-analyzer — the minimal lens toggles:
  `lens.enable=true`, `lens.run.enable=true`, `lens.references.{adt,enumVariant,method,trait}.enable=true`,
  `lens.debug.enable=false`, `lens.updateTest.enable=false`. Nothing else is invented.
- The client answers `workspace/configuration` from that snapshot (installed **before** `initialize`
  so the first server request is already configured) and exposes
  `did_change_configuration()` → `workspace/didChangeConfiguration` with the section-keyed settings.
- The client advertises `experimental.commands.commands = ["rust-analyzer.runSingle",
  "rust-analyzer.showReferences", "rust-analyzer.gotoLocation"]` (the closed set this app honours).
- The client records dynamic `client/registerCapability` registrations and merges
  `workspace/executeCommand` command lists with the static `executeCommandProvider`
  (`client/unregisterCapability` removes them). rust-analyzer has **no** static provider; a client
  that only answers `null` could never make its commands executable.

### 2.2 LSP crate — bounded runnable classifier (`crates/lsp/src/features.rs`)

`runnable_plan(arguments) -> Result<RunnablePlan, RunnableRefusal>` turns a
`rust-analyzer.runSingle` argument into a shell-free cargo plan:

- `kind` must be `cargo`; `overrideCargo` must be absent/`null`/`cargo`;
- the first `cargoArgs` entry must be one of `test|run|bench|check|build|clippy|nextest`;
- `executableArgs` are appended after `--` (and refused for subcommands that do not take them);
- every argv entry must be non-empty, ≤ 1 KiB, control-character-free, ≤ 64 entries;
- `environment` keeps only `RUSTC_TOOLCHAIN` / `RUSTUP_TOOLCHAIN` (a server can never redirect
  `PATH`, `LD_PRELOAD`, `RUSTC_WRAPPER`, …);
- `cwd`/`workspaceRoot` are carried for the engine to check (it accepts only the workspace root).

Every failure is a stable token (`runnable_malformed`, `runnable_not_cargo`,
`runnable_override_cargo`, `runnable_unsupported_subcommand`, `runnable_invalid_argument`,
`runnable_too_long`), mapped to the existing `lsp_capability_missing` (422) wire code with
`reason`/`command` details — no new `ErrorCode`.

### 2.3 Engine (`crates/engine/src/services.rs`, `http/mod.rs`)

- `POST /v1/lsp/code_lenses` classifies each command. A `runSingle` lens is **executable** even
  though the server does not advertise it (it is client-side); an unplannable runnable is a
  read-only row with its reason; an advertised server command keeps the old confirmed path; an
  unknown command keeps the `client_command` refusal (the editor maps the known navigational ones).
  A run lens is always `mutating`, so the UI must confirm.
- `POST /v1/lsp/execute_command` intercepts `rust-analyzer.runSingle` **before** contacting any
  server:
  1. `confirm` must be exactly `"run"` (otherwise `lsp_confirmation_required`, 403);
  2. the runnable is classified with the bounded plan; a refusal is the typed 422;
  3. the cwd must be the workspace root (`runnable_cwd_outside_workspace` otherwise);
  4. the argv is submitted as a durable B3 job (`kind:"lsp_runnable"`, the runnable label, the
     allow-listed environment), so it appears in `/v1/jobs` with a bounded log, cancel and retry;
  5. the response's opaque `result` is
     `{"codedon":{"kind":"job","argv":[…],"job":{…JobView…}}}`.
  The command is **never** forwarded to the server. Other advertised server commands keep the
  documented confirmed/preview-plan path.
- `LspService` now takes the job service (composition order changed in `AppState`: B3 jobs are
  built before the LSP service) so a lens run is a real job, not an engine-owned child.
- The engine's LSP config layers parse a per-server `settings` object
  (`<data>/lsp.json` / `<root>/.codedon/lsp.json`), so `workspace/configuration` answers the user's
  settings merged over the compiled defaults; `LspPool::reconfigure` pushes the new snapshot to
  every running client and sends `workspace/didChangeConfiguration`.

### 2.4 UI (`apps/codedon`)

- The lens button's tooltip names the server title, the command id and the action class
  ("runs project code; confirmation required" / "editor command; navigates in the app"); the
  read-only span's tooltip includes the refusal reason *and* the command id.
- A run lens opens a confirmation dialog that previews the **exact cargo argv** (derived from the
  lens arguments, display-only) and the working directory; the button says "Run job".
- After the run, an editor banner shows `label: job <id> — <phase> (exit N)` and links to the Jobs
  panel ("Open Jobs"), polling the real `GET /v1/jobs/{id}` phase until it settles.
- Buttons are native `<button>` elements (focusable, Enter/Space activation) and the browser test
  asserts the tooltip/aria-label/data attributes. A runnable's preview parser
  (`runnablePreview`) and the job-result parser (`runnableJobId`/`runnableResultArgv`) are pure and
  unit-tested.

## 3. Fixtures and exact runner

The real-server jobs are still `#[ignore]`d, and still report (not fake) a missing server:

```text
# Windows (this workstation)
$env:PATH = "$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;" +
            "$env:USERPROFILE\.codedon-lsp\node_modules\.bin;" + $env:PATH
cargo test -p codedon-lsp  --test real_servers --offline -- --ignored --nocapture --test-threads=1
cargo test -p codedond     --test real_lsp     --offline -- --ignored --nocapture --test-threads=1

# Unix: rust-analyzer and typescript-language-server on PATH, then the same two commands.
```

The Rust fixture now contains a struct, an impl, a free function, two call sites **and two
`#[test]` functions** (the only shape where rust-analyzer emits a runnable lens). The TypeScript
project is unchanged (an interface, a class, a method and a function).

## 4. Real-server results (recorded)

Installed servers (unchanged from the previous round; outside the tree, not committed):
rust-analyzer **1.99.0** (`b940084d 2026-09-28`), typescript-language-server **6.1.0**, TypeScript
**6.0.3**.

### 4.1 Protocol half — `crates/lsp/tests/real_servers.rs`

```text
running 7 tests (5 existing + 2 new; all PASS)
rust-analyzer: Some("rust-analyzer 1.99.0 (b940084d 2026-09-28)") (path)
rust-analyzer: initialized, encoding Utf16, source path
rust-analyzer code lenses: 7 (<needs resolve>, <needs resolve>, <needs resolve>, <needs resolve>,
                            rust-analyzer.runSingle, rust-analyzer.runSingle, rust-analyzer.runSingle)
codeLens/resolve: <needs resolve> -> rust-analyzer.showReferences
runnablePlan: label="test-mod tests"
              argv=["cargo","test","--package","real_lens_fixture","--lib","--","tests","--nocapture"]
              cwd=Some("C:\\Users\\…\\Temp\\.tmp…") env=["RUSTC_TOOLCHAIN"]
typescript-language-server: Some("6.1.0") (npm_shim), initialized Utf16
typescript execute commands: ["_typescript.applyRefactoring", "_typescript.configurePlugin",
  "_typescript.organizeImports", "_typescript.applyRenameFile", "_typescript.goToSourceDefinition",
  "_typescript.applyCodeActionCommand", "_typescript.applyFixAllCodeAction",
  "typescript.tsserverRequest"]
typescript code lenses: 0
```

### 4.2 Engine half — `crates/engine/tests/real_lsp.rs`

```text
running 2 tests (1 existing + 1 new; all PASS)
engine code lenses: 3 ([(Some("rust-analyzer.showReferences"), Some("client_command")),
                         (Some("rust-analyzer.runSingle"), None),
                         (Some("rust-analyzer.runSingle"), None)])
run result: {"codedon":{"kind":"job",
  "argv":["cargo","test","--package","real_lsp_fixture","--lib","--","tests","--nocapture"],
  "job":{"id":"job-01a23f…","kind":"lsp_runnable","label":"test-mod tests","phase":"running",
         "cwd":"workspace:ws-01a2…","env_names":["RUSTC_TOOLCHAIN"], …}}}
job job-01a23f… phase=running argv=[…]
unclassifiable runnable → 422 lsp_capability_missing, detail reason="runnable_not_cargo"
```

The existing `the_real_servers_drive_every_lsp_route` test now records `code lenses: 6
(resolved=true)` for its own fixture (a lib with no tests): the reference lenses appear because the
client advertises the commands and pushes the configured settings; it still has no runnable to
offer, which is why the dedicated test above is the runnable→job evidence.

## 5. New deterministic coverage (the gate that always runs)

- `crates/lsp/src/configuration.rs`: one value per item in order, `null` for an unknown/missing
  section, `didChange` params section-keyed, deep merge keeps unsaid base values.
- `crates/lsp/src/registry.rs`: rust-analyzer's compiled lens defaults exist and enable
  run/reference lenses; a user `settings` object merges over them; a section map configures
  secondary sections (`formattingOptions`/`typescript`) for tsserver.
- `crates/lsp/src/client.rs`: the advertised capability set contains `experimental.commands`
  (incl. `rust-analyzer.runSingle`); a `workspace/configuration` request is answered from the
  configured snapshot (incl. the unconfigured `null`); dynamic `workspace/executeCommand`
  registrations are recorded, merged with the static provider and removed on unregister.
- `crates/lsp/src/features.rs`: a captured real 1.99.0 `runSingle` argument becomes the exact
  bounded cargo test argv with only `RUSTC_TOOLCHAIN` in the environment; shell / `overrideCargo` /
  unsupported subcommand / control-character / malformed arguments are typed refusals.
- `crates/lsp/tests/fake_matrix.rs` (+2): the real server→client `workspace/configuration`
  request is answered from the configured snapshot and `workspace/didChangeConfiguration` is
  pushed (observed via `fake.echo`); a `--runnable-lens` response classifies the safe cargo lens and
  refuses the shell runnable. The fake's executeCommand list gained `fake.echo`.
- `crates/engine/tests/index_lsp.rs` (+2): a safe code lens becomes a durable job whose
  `/v1/jobs/{id}` row has `kind:"lsp_runnable"` and the exact argv (and a shell runnable is a 422
  with `reason:"runnable_not_cargo"`, and a run without `confirm` is a 403); a workspace-layer
  `settings` object is merged over the compiled defaults and actually answered to the fake server
  (`--request-configuration`), with the same tree in `didChangeSettings`.
- UI: Vitest model tests for the argv preview and the job-result parser; the browser-mode editor
  test asserts the run lens is a real focusable button with the confirmation tooltip.

## 6. Remaining (named, not hidden)

1. **`rust-analyzer.debugSingle` is not advertised**, so rust-analyzer emits no Debug lens. Wiring a
   lens to the DAP session (launch/attach) is a separate surface; the debug lens is explicitly
   disabled in the compiled defaults rather than shown as a dead control.
   **Closed by [`gaps-code-lens-debug.md`](gaps-code-lens-debug.md):** the command is advertised,
   `lens.debug.enable` defaults on, and the lens maps to a bounded cargo build followed by a real
   DAP launch (typed `dap_adapter_not_found` when no codelldb/lldb-dap is installed).
2. **`rust-analyzer.updateTest` is disabled** in the compiled defaults: it runs the same cargo
   command with `UPDATE_EXPECT=1`, which mutates snapshot expectations; enabling it needs a
   dedicated "update snapshots" confirmation/tone, not the generic run dialog.
   **Closed by [`gaps-code-lens-debug.md`](gaps-code-lens-debug.md):** `lens.updateTest.enable`
   defaults on; the update runnable is classified by its `UPDATE_EXPECT`/`INSTA_UPDATE`/`SNAPSHOTS`
   environment, requires the dedicated `update-test` confirmation token and becomes a durable
   `lsp_update_test` job. Items 3–8 below stand.
3. **Tsserver commands are executed through the confirmed generic path, not mapped to jobs.** They
   are editor/TS-server commands (`typescript.tsserverRequest`, `_typescript.*`), not
   `cargo`-shaped runnables; the engine classifies them by the existing command policy and the
   server executes them (confirmed when the policy says mutating). A tsserver-native "run test"
   mapping does not exist in the protocol this server exposes.
4. **Other language servers** get the configuration provider (their descriptor sections) but no
   compiled settings: a section with no user value is answered `null`, so their defaults are
   preserved. Only rust-analyzer's lens defaults were added because only rust-analyzer's lenses are
   wired this round.
5. **The workspace/language cwd rule is strict:** a runnable whose `cwd` is not the workspace root
   is refused (`runnable_cwd_outside_workspace`). rust-analyzer always names the workspace root for
   a Cargo project, so this is a safety bound rather than a known functional gap; a linked project
   outside the root would be refused.
6. **Settings are edited through the LSP config JSON layers** (`lsp.json` / `.codedon/lsp.json`),
   not a dedicated settings-form field: the wire config route has no `settings` field this round
   (adding one would be an additive contract change, deliberately avoided while the batch bless was
   in flight). The config watcher applies an external edit and restarts the server.
7. **The UI e2e suite still runs against the deterministic bridge**, not real servers; real-server
   evidence stops at the engine HTTP boundary (the same boundary the Tauri shell calls).
8. **A run job's completion is visible, not awaited by the dialog:** the editor banner polls
   `/v1/jobs/{id}` and links to Jobs; a failed test run is reported by the job (exit code/phase),
   not by a test-result UI of its own.

## 7. Files

- lsp crate: `src/{configuration.rs (new),client.rs,registry.rs,features.rs,error.rs,pool.rs,lib.rs}`,
  `src/bin/codedon-fake-lsp.rs`, `tests/{fake_matrix.rs,real_servers.rs}`
- engine: `src/services.rs`, `src/http/mod.rs`, `tests/{index_lsp.rs,real_lsp.rs}`
- UI: `apps/codedon/src/lib/lsp/model.ts`, `apps/codedon/src/components/editor/lspExtensions.ts`,
  `apps/codedon/src/components/Editor.tsx`,
  `apps/codedon/src/lib/lsp/__tests__/model.test.ts`,
  `apps/codedon/src/lib/editor/__tests__/editorView.browser.test.ts`
- docs: this file, [`PARITY-GAPS.md`](PARITY-GAPS.md),
  [`gaps-real-lsp.md`](gaps-real-lsp.md) §7 items 1–2

## 8. Repository gates run for this round

The full gate set (fmt / clippy / workspace tests / deny / DAG / licence / THIRD_PARTY / UI) was run
on this worktree; results are recorded in the batch hand-off. This round **did not** touch
`contract/v1/**` (the sibling batch owned the combined bless).
