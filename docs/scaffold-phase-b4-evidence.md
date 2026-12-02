# Phase B4 evidence — debugger (DAP), contract revision 11 and the terminal argv form

*2026-12-02. Phase B4 of [`PARITY.md`](PARITY.md). Scope: the new `codedon-dap` crate (first-party DAP
envelope/types pinned 1.71.x, the frame half reused from `codedon-lsp`, stdio + loopback-TCP
transport, five-adapter detection, the session machine with handshake order/deadlines/stop
generation), the engine's `/v1/dap/*` mount (adapter detection, per-workspace configuration, sessions,
breakpoints, stack/scopes/variables, evaluate/step/restart/source, `runInTerminal` through the
terminal daemon), contract revision 11, the Debug bottom dock with the CM6 breakpoint gutter, and the
terminal daemon protocol minor 4 (`exec-argv-v1`). Governing decisions:
[`rebuild-core-architecture.md`](rebuild-core-architecture.md) §2.4, §3, §4.1 E6, §4.3, §5, §8.2,
§10, §14; the research record [`research/phase-b4-debugger.md`](research/phase-b4-debugger.md); the
step-8 hand-off ([`scaffold-step8-evidence.md`](scaffold-step8-evidence.md) §9) and the step-9
`runInTerminal` hand-off ([`research/step-9-terminal-stack.md`](research/step-9-terminal-stack.md) §12).

**What B4 is.** The old product had a Debug dock with breakpoints, stack, variables, a console and a
watch list; a DAP client that shelled out to a bundled adapter; and no attach. The rebuild had the
crate boundary decided (step 8) and nothing behind it. B4 lands the client, the engine surface, the
contract and the UI, **without bundling an adapter** and **without claiming a limit it did not
measure**.

---

## 0. The result in one page

| gate | result |
| --- | --- |
| **G-B4-1 framing** | the DAP envelope (`{seq,type,request/response/event}`) is first-party; only `codedon_lsp::jsonrpc`'s `Content-Length` frame half is reused (32 MiB / 16 KiB caps, byte-at-a-time tests) — `cargo test -p codedon-dap` |
| **G-B4-2 shape contract** | `contract/dap/shapes.json` (spec **1.71**, snapshot SHA-256 `ff8ae4c6…f5818`, 192 definitions) + `crates/dap/tests/fixtures/bodies.json` (37 message fixtures); the conformance test proves `src/types.rs` ↔ `rust_types` cannot drift and every fixture validates; an opt-in full-schema job needs `CODEDON_DAP_SCHEMA` |
| **G-B4-3 session machine** | handshake order enforced (`Created → Initializing → Configuring → Configured/Running/Stopped`), both adapter orderings accepted (debugpy sends `initialized` only after `launch`, lldb-dap sends it immediately), 5 s interactive / 30 s lifecycle deadlines, duplicate `terminated` ignored, adapter exit classified as a crash — real fake process |
| **G-B4-4 stop-generation fence** | every `stopped`/`continued` bumps the generation; a `variables` request with an older generation is refused **before** the adapter (`dap_request_failed`), proven over the wire |
| **G-B4-5 adapters** | five registry rows (debugpy, lldb-dap, codelldb, dlv, netcoredbg): PATH/PATHEXT + Go/bin + dotnet tools + LLVM + codelldb VSIX, npm `.cmd` shim resolution, 3 s probe, 60 s cache; on this host **debugpy 1.8.22 was detected and driven** while the other four reported `not_installed` with the searched paths |
| **G-B4-6 transports** | stdio and **loopback-only** TCP (`dlv dap`'s `DAP server listening at:` line); a non-loopback announcement is refused; a TCP adapter that never announces is killed with a typed error; process supervision is the step-8 argv-only guard (scrubbed env, Windows Job Object / Unix process group) |
| **G-B4-7 launch/attach + breakpoints** | `${workspaceFolder}`/`${file}`/`${relativeFile}`/`${fileBasename}` substitution, cwd-inside-workspace refusal, typed attach pid; `setBreakpoints` sends the whole per-source set with the source digest; verified/unverified/relocated rows and `breakpoint` events map by adapter id; stale digest marks the row |
| **G-B4-8 output** | five categories; ANSI stripped defensively (no new dependency); bounded 4,000-line/512 KiB buffer; `telemetry` never reaches the user console — proven through the fake's five-category burst |
| **G-B4-9 reverse requests** | `runInTerminal` creates a **real** terminal session with the argv form (protocol minor 4), capped at 2 per debug session, cwd inside the root; `argsCanBeInterpretedByShell:true` is refused and the empty-argv/cwd-escape cases are unit-tested; `startDebugging` is refused typed and the parent session continues |
| **G-B4-10 contract** | revision **11**: +16 routes (141), +8 events (35 event types, new `dap` family), +12 error codes (153), 37 new goldens (362 total); `contract/v1/VERSION` digest `fnv1a128:63ea1a38ee9672cbdfef267848d8f061`; CHANGELOG section written |
| **G-B4-11 engine** | `DapService` mounts all 16 routes, persists per-workspace `debug.json` (launch configs, last, watches, breakpoints, adapter overrides) atomically, publishes the `dap.*` SSE frames, enforces trust (`dap_launch_refused` 403) and the session cap (1/workspace, 2/engine), and closes every session at shutdown |
| **G-B4-12 bindings** | 37 TypeScript types generated from the contract (`pnpm bindings:export`); the command registry gained the 16 `dap_*` commands, allowlist and capability grants agree (the shell bindings test now covers the B3 commands too — the pre-existing drift is fixed) |
| **G-B4-13 UI** | Debug bottom-dock tab (Ctrl+Shift+D, activity bar, `aria` labelled regions), transport toolbar with per-verb disabled reasons, call stack/threads, scopes/variables tree with paging, watch, breakpoint table (condition/log/hit options, verification, staleness), console/REPL with history and inline adapter errors, launch-configuration JSON; the CM6 gutter shows verified/unverified/disabled/stale dots + the stopped line, `F9` toggles at the caret and announces |
| **G-B4-14 UI tests** | Vitest: 15 new view-model cases (222 total); Playwright in **both** webviews (Chromium/WebView2 proxy, WebKit/WKWebView proxy): 3 new Debug tests (aria snapshot, axe-clean, keyboard F10/F5/F9) — full suite **76 passed, 2 skipped** |
| **G-B4-15 terminal minor 4** | `PROTOCOL_MINOR=4`, feature `exec-argv-v1`, `createOrAttach.argv` executed verbatim (no shell), `argv`+`command`/empty argv/WSL+argv refused; the client requires the feature before sending; vendored tests 35 pass |
| **G-B4-16 real adapter (opt-in)** | `cargo test -p codedon-dap --test real_adapters -- --ignored --nocapture` on this host: debugpy 1.8.22 **PASS** — breakpoint hit in `add` at `main.py:2`, locals `a=1 b=2`, `evaluate a + b -> 3`, continue, exit 0 (46 messages, 6.04 s); the other four adapters reported `SKIP reason=not_installed` |
| **G-B4-17 gates** | `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo test --workspace` (green), `cargo deny check`, DAG gate (15 crates), `tools/gen_third_party.py --write` (row set unchanged), licence gate (AGPL fixture rejected), `pnpm licenses:check`, `pnpm third-party:web:check`, `pnpm bindings:export`, `pnpm typecheck`, `pnpm lint`, `pnpm fmt:check`, `pnpm test:e2e` |
| **G-B4-18 macOS CI** | the existing `windows-2025` + `macos-14` matrix gained named steps: fake-adapter build, `codedon-dap` gate, `codedond --test dap` gate, and summary rows; the vendored-terminal job already runs on both OSes and covers minor 4 |

---

## 1. The crate — `codedon-dap` (new workspace member, 15 crates total)

| module | contents |
| --- | --- |
| `types` | the DAP envelope (`Message::parse`/`to_body`, typed `Request`/`Response`/`Event`) and ~40 typed command/response/event objects written against 1.71; unknown vendor fields tolerated, the type discriminator fail-closed |
| `frame` | `read_message`/`write_message`/`frame_message` over `codedon_lsp::jsonrpc`'s frame half; a framed JSON-RPC body is a typed envelope error |
| `transport` | `AdapterLaunch` (argv-only), stdio, TCP `ListenLine` (dlv) and `ExplicitPort`; `parse_loopback_address` refuses `0.0.0.0`/non-loopback; stdout drained into a 64 KiB log |
| `detect` | the five-adapter registry (data), `/v1/dap/adapters` detection, PATH/PATHEXT + known directories + VSIX + npm shim, probe timeout/cache, launch argv |
| `session` | `DapState`, `SessionMachine` (pure, tested), `DapSession` (correlation by `request_seq`, deadlines, reverse requests, trace ring, output buffer, breakpoint store), `redact_argv` |
| `ansi` | the defensive escape scanner (~60 lines, no dependency) |
| `config` | `LaunchConfig` validation, `${…}` substitution, workspace auto-detection |
| `bin/codedon-fake-dap` | the real-wire double: 10 behaviour modes over stdio **and** TCP (normal, paging, crash-after-initialize/launch/stopped, run-in-terminal, start-debugging, vendor-fields, big-frame, seq-reuse, slow command) |

**No new third-party crate.** The frame layer, process guard and detection helpers are reused from
`codedon-lsp` (the DAG gate's new rule: `codedon-dap → {model, core, lsp}`), which is exactly what
step-8 E81 intended. `cargo deny check` reports unchanged licence/advisory results; `THIRD_PARTY.md`
regeneration changed **one summary count line** (572 → 573 graph packages: the new workspace crate is
counted where registry rows are not) with **no registry row changed**.

---

## 2. Contract revision 11 (measured)

```text
contract=v1  schema_revision=11
schema_digest=fnv1a128:63ea1a38ee9672cbdfef267848d8f061
goldens: 362 (was 314); routes: 141 (was 125); error codes: 153 (was 141);
event types: 35 (was 27); event families: 10 (new `dap`)
```

- **16 routes**: `GET /v1/dap/adapters`, `GET|PUT /v1/dap/config`,
  `POST|GET /v1/dap/sessions`, `GET|DELETE /v1/dap/sessions/{id}`,
  `POST …/breakpoints`, `GET …/threads|stack|scopes|variables`,
  `POST …/evaluate|step|restart|source`.
- **8 events** with dedicated payloads: `dap.stopped`, `dap.continued`, `dap.output`, `dap.exited`,
  `dap.terminated`, `dap.breakpoints_changed`, `dap.threads_changed`, `dap.terminal`.
- **12 error codes**: `dap_adapter_not_found`, `dap_adapter_failed`, `dap_adapter_not_ready`,
  `dap_session_not_found`, `dap_session_limit`, `dap_request_failed`, `dap_timeout`,
  `dap_launch_refused`, `dap_attach_denied`, `dap_reverse_request_unsupported`,
  `dap_reverse_request_failed`, `dap_config_invalid` (with documented HTTP status projection).
- **Model**: `DapSessionId` (`dap_` prefix) and the `dap` event family.
- `pnpm bindings:export` generated 37 `Dap*.ts` types and the 16-command registry entry.

The DAP **message** vocabulary is not on the wire: `crates/dap`'s types are pinned by
`contract/dap/shapes.json`, which is a verification fixture, not the `/v1` contract (the official
schema is not vendored; its provenance is the pinned SHA-256).

---

## 3. The engine composition root

- `crates/engine/src/dap.rs` (≈2,000 lines): adapter detection (`spawn_blocking` for the 3 s probes),
  per-workspace `debug.json` (atomic temp→rename), trust gate, session cap, spawn/handshake,
  configuration phase, breakpoint persistence, event loop (`dap.*` publishing, output buffer,
  reverse-request handling), `runInTerminal` (blocking terminal client on the blocking pool), close
  and shutdown.
- The **handshake quirk that mattered**: real debugpy sends `initialized` only *after* it has seen
  `launch`/`attach` (measured with a raw probe: initialize response, telemetry events and no
  `initialized` until launch). The session machine therefore accepts `launch` in `Initializing` as
  well as `Configuring`, and the engine sends `launch` immediately after the initialize response;
  configuration still opens on `initialized`. This is the difference between "works on the fake" and
  "works on debugpy", and it is why the opt-in job exists.
- The engine test hook `CODEDON_TEST_DAP_ADAPTER` (+ `_ARGS`, `_TRANSPORT`) points detection at the
  fake binary exactly like `CODEDON_TEST_LSP_SERVER`; it is never set by the product.
- `startDebugging` is answered `success:false` and surfaced as an `important` console line; no new
  event type was added for it (the 8-event vocabulary is kept).
- **Deferred**: the engine does not expose a process browser for attach (typed pid only, as
  researched) and does not auto-import VS Code `launch.json` (B4b); both are named in §7.

---

## 4. Terminal protocol minor 4 — `exec-argv-v1`

`vendor/terminald`:
- `PROTOCOL_MINOR = 4`, `MINOR_EXEC_ARGV = 4`, advertised feature `exec-argv-v1`;
- `CreateOrAttachPayload.argv: Option<Vec<String>>`; the daemon gates it on the negotiated minor with
  the typed `unsupported_in_protocol_minor` error;
- `resolve_exec` runs `argv[0]` + args **verbatim** (no shell, no splitting) and refuses:
  `argv` + `command` together, an empty argv, an empty `argv[0]`, and `argv` with a WSL distro;
- the upstream shell/command path is unchanged (additive minor).

`crates/terminal`: `CreateRequest.argv` + `env_to_delete`, `caps.require("exec-argv-v1")` before
sending, `DaemonCaps` test for an older daemon. Vendored daemon tests: **35 passed**; terminal crate
tests: **54 passed** (including the new argv/caps cases).

This is the form `runInTerminal` uses, so a DAP argument like
`C:\Program Files\Fake Debuggee\fake-debuggee.exe` or `$HOME \`quoted\`` reaches the debuggee as one
argv element and never becomes a shell command.

---

## 5. The Debug dock (UI)

- `src/components/dap/DebugView.tsx`: the dock inside the main area above the status bar (the shell's
  bottom-dock region); adapter/configuration pickers, transport group, threads + call stack, scopes
  and a flattened variables tree with paging (`start`/`count`, generation fence), watch list,
  breakpoint table with per-row options/state/removal, console/REPL with history and inline adapter
  errors, launch-configuration JSON, capability-gap notes.
- `src/lib/model/dap.ts`: pure view models (state/verb gating with the disabled reason, stop summary,
  frame label, breakpoint tone, grouping, variable flatten/paging merge, ANSI stripper, transcript,
  history, adapter install hint).
- `src/lib/editor/dapGutter.ts` + `extensions.ts`/`Editor.tsx`: CM6 gutter markers (verified filled,
  unverified hollow, disabled faint, stale amber), the stopped-line decoration, `F9` at the caret and
  an `EditorView.announce` for screen readers (the CM6 gutter is `aria-hidden`, so the table is the
  AT path — as the step-7 record requires).
- Keyboard: `Ctrl+Shift+D` toggles the dock, `F5` continue / `Shift+F5` stop, `F9` breakpoint,
  `F10` step over, `F11`/`Shift+F11` step in/out.
- Tests: `src/lib/model/__tests__/dap.test.ts` (15 cases), `e2e/debug.spec.ts` (3 scenarios × 2
  webviews = 6 tests: aria snapshot of the transport group, axe-clean, keyboard-only F10/F5/F9 with
  recorded engine calls, adapter-missing state).
- **Mount decision**: the shell had no global bottom dock (step-6/9 hand-off), so B4 adds a
  conditionally-rendered dock region inside `.cd-main` (above the status bar) and a Debug activity
  item; a closed dock adds nothing to the accessibility tree. It is a real bottom dock, not a
  main-area destination.

---

## 6. Test matrix (fake adapter)

| mode | what it proves |
| --- | --- |
| `normal` (stdio) | full handshake, debugpy's late `launch` response, five output categories with ANSI, breakpoint verification/relocation event, threads/stack/scopes/variables, evaluate success/error, continue→exited→terminated |
| `paging` | a 1,000-child container pages to the end; a 100 KiB string arrives intact (the engine caps it at 64 KiB for the frame) |
| `--transport=tcp --listen-line` | the `dlv` listen-line handshake, loopback connect, full session |
| `crash-after-launch` | adapter exit is `Failed`/`adapter_crashed` with the exit code, never a paused state |
| `big-frame` | a 40 MiB Content-Length is refused on the header and the tree is killed |
| `seq-reuse` | a duplicate response is counted stale, never matched |
| `vendor-fields` | unknown adapter fields tolerated end-to-end |
| `run-in-terminal` | reverse `runInTerminal` argv arrives verbatim (spaces/quotes/`$`/non-ASCII), env null→delete, the shell-interpreted variant is refused |
| `start-debugging` | typed refusal, the parent session continues to a stop |
| `slow-command=threads` | the 5 s interactive deadline surfaces as `dap_timeout` |

Engine route test (`crates/engine/tests/dap.rs`, real binary + fake): adapters/config, untrusted
refusal, session cap, unknown session, a live session through the whole waterfall, stale generation,
breakpoint relocation, step/continue/terminate, close and persisted configuration.

---

## 7. Honest limits and what B5 (and B4b) still owe

1. **`runInTerminal` execution is not end-to-end tested against the terminal daemon** in the gate
   (the unit tests prove the refusals and the argv form; the vendor/terminal tests prove the daemon's
   argv exec). The wiring path is the engine's blocking terminal client, the same one `/v1/terminal/*`
   uses; a job with a live daemon is owed.
2. **Real adapters**: only debugpy was installed on the measuring host. The opt-in job is the proof
   for lldb-dap/codelldb/dlv/netcoredbg and is allowed to be a reported skip; their full session
   paths are unmeasured.
3. **Attach** is typed-pid-only; the Windows/macOS denial mapping exists (`dap_attach_denied`) but was
   not exercised on a real denial.
4. **`ExplicitPort` TCP transport** exists in the crate but no engine path selects it (listen-line is
   the only TCP route used). Adapter-specific TCP overrides are B4b.
5. **VS Code `launch.json` import, function/data breakpoints, `setVariable`, exception-filter UI,
   `startDebugging`, and `dap.source` rendering** are not in B4 (the source route exists and is
   bounded; the UI does not render it).
6. **`adapter_overrides`** are per-workspace and used by `create`; `GET /v1/dap/adapters` reports the
   un-overridden detection (the route has no workspace parameter in revision 11).
7. **Performance** was not re-measured as a new budget: the session adds no hot path (polled typed
   GETs + SSE), the fake matrix runs in **5.15 s** and the real debugpy session in **6.04 s**
   (startup probing included). A per-request latency table is owed if the dock ever streams.

---

## 8. B5 start (tools / computer use)

- **Reuse, do not fork**: the argv-only spawn + scrubbed environment + tree-kill guard
  (`codedon-lsp::transport`, used by B4) is the same boundary a computer-use driver needs; the
  terminal daemon already owns a PTY and process inspection (`vendor/terminald/process_inspect.rs`)
  and its minor-4 argv form is the non-shell exec path.
- **Contract shape**: B5 adds `tool.*` routes/events the same way B4 added `dap.*`; the revision is
  now 11, so B5 starts at 12 with the golden/bless/CHANGELOG loop already exercised twice.
- **UI**: the bottom dock exists now; a Tools dock tab can be added without a second layout change.
  The command registry/allowlist/capability triple and the `commandClient` test are the template.
- **Trust**: B4's `dap_launch_refused`/`dap_attach_denied` are the precedent for a tool that runs
  OS-level actions; B5's AMSI/Defender note in `PARITY.md` still stands.
- **Open item handed on**: a real-adapter CI matrix job (debugpy on the runners is available via pip;
  lldb-dap via the Xcode CLT on macOS) so G-B4-16 stops being opt-in.

---

## 9. Commands actually run (the numbers above)

```text
cargo fmt --all --check                                  ok
cargo clippy --workspace --all-targets --locked -D warnings   ok
cargo test --workspace --locked                           ok (all suites)
cargo test -p codedon-dap --locked                       38 unit + 16 fake matrix + 4 conformance
cargo test -p codedond --test dap --locked               3 route tests (real binary + fake adapter)
cargo test -p codedond --test core --locked              10 (revision 11 assertion updated)
cargo test -p codedon-terminal --locked                  54
cargo test --manifest-path vendor/terminald/Cargo.toml   35
cargo test -p codedon-dap --test real_adapters -- --ignored --nocapture
                                                         debugpy 1.8.22 PASS; 4 adapters SKIP
cargo deny check                                         advisories/bans/licenses/sources ok
python tools/check_dag.py                                15 crates, every edge points down
python tools/gen_third_party.py --write                  one summary count line changed; rows identical
pwsh tools/check-licence-gate.ps1                        AGPL fixture rejected (exit 4)
cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml   67 + 7 + ... (allowlist/capability agree)
pnpm licenses:check                                      79 shipped / 285 total within the allowlist
pnpm third-party:web:check                               79 shipped / 206 dev-only
pnpm bindings:export                                     37 Dap*.ts + 16 dap_* commands
pnpm typecheck / lint / fmt:check                        ok
pnpm test                                               222 passed (23 files)
pnpm test:e2e                                           76 passed, 2 skipped (both webviews)
```

---

## 10. Files (the B4 slice)

- new crate: `crates/dap/{Cargo.toml, src/lib.rs, src/types.rs, src/frame.rs, src/transport.rs,
  src/detect.rs, src/session.rs, src/ansi.rs, src/config.rs, src/bin/codedon-fake-dap.rs,
  tests/{conformance.rs, fake_matrix.rs, real_adapters.rs, fixtures/bodies.json}}`;
  `contract/dap/shapes.json`.
- workspace: `Cargo.toml` member, `Cargo.lock`, `tools/check_dag.py` (rule), `.github/workflows/ci.yml`
  (named B4 gates on the Windows/macOS matrix).
- contract: `crates/api/src/{dap.rs, routes.rs, error.rs, lib.rs, contract.rs, bindings.rs}`,
  `crates/api/tests/support/fixtures.rs`, `crates/model/src/{id.rs, event.rs, lib.rs}`,
  `contract/v1/{VERSION, CHANGELOG.md, schema.json, golden/*}`.
- engine: `crates/engine/src/dap.rs`, `crates/engine/src/http/dap.rs`, `http/{mod,error}.rs`,
  `lib.rs`, `serve.rs`, `Cargo.toml`, `tests/dap.rs`, `tests/core.rs` (revision assertion).
- terminal: `vendor/terminald/src/{protocol,session,server}.rs`, `crates/terminal/src/{client,caps}.rs`.
- UI: `apps/codedon/src/components/dap/{DebugView.tsx, dap.css}`, `src/lib/model/dap.ts`,
  `src/lib/editor/dapGutter.ts`, `extensions.ts`, `Editor.tsx`, `AppShell.tsx`, `ActivityBar.tsx`,
  `shellReducer.ts`, `shell.css`, `src/lib/api/commands.ts`, `__tests__/{dap,commandClient}.test.ts`,
  `src-tauri/src/commands/dap.rs` + registration/allowlist/capabilities + `tests/bindings.rs`,
  `e2e/{bridge.ts, debug.spec.ts}`, generated `Dap*.ts` and `commands.json`.
- docs: this record; `docs/THIRD_PARTY-WEB.md` regenerated (pre-existing step-9 xterm drift fixed).
