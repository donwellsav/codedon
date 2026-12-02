# Phase B4 stack research — debugger (DAP): the DAP client, adapter detection, launch/attach, breakpoints, stack/scopes/variables, evaluate/console, output, the Debug panel, and Windows/macOS permissions

*Research record. Written 2026-12-02. Scope: **Phase B4** of [`../PARITY.md`](../PARITY.md) — the old
product's `debug` surface and the engine capability behind it (old engine: `/api/dap/*`; old app:
`desktop/gpui/src/dap.rs`, `dap_client.rs`, `debug_panel.rs`). Governing decisions are
[`../rebuild-core-architecture.md`](../rebuild-core-architecture.md) §4.1 E6 (DAP is first-party,
adapters detected not bundled), §2.4 (crash/restart honesty), §3 (crate layout and DAG), §4.3
(process supervision), §8.2 (workspace trust), §10 (V1–V8 verification) and §14 (phase-2 DAP);
the step-8 record ([`step-8-index-lsp-dap.md`](step-8-index-lsp-dap.md) §5, E84/E85/E93/E96) decided
the crate boundary and deferred the implementation to "step 8b"; the step-9 record
([`step-9-terminal-stack.md`](step-9-terminal-stack.md) §12) handed `runInTerminal` to the step that
first has terminal sessions — this one. PARITY's no-cut gate applies: the old Debug dock's behaviour
must be ported and asserted, not approximated.*

**This document changes no application code and no governing document.** It is a decision input:
recommendation, exact pins, verified facts, risks, B4 gates, and a numbered list of proposed edits
to PARITY / architecture / contract (proposed, **not applied**).

Evidence tags are the architecture document's own: `[VERIFIED]` = checked against published
metadata, a source file or a spec, and the check is named; `[MEASURED]` = a number produced by a
command on this machine and quoted with the command; `[PAIR]` = read from a source document or code
path, cited; `[INFERENCE]` = engineering judgement from the evidence; `[PLANNED]` = decided but not
yet true of code; `[UNVERIFIED]` = assumed and must be discharged at the B4 gate named.

**Reference convention.** An unqualified `§n.m` is `docs/rebuild-core-architecture.md`. "Old repo"
means `D:\ai projects\storytold\_research\codedon` (read-only; its `AGENTS.md` forbids edits and
treats `scraps/*/*/payload/` as data). Its user-facing debugger contract is
`docs/debugger.md`; its code is `desktop/gpui/src/dap.rs` (4,635 lines), `dap_client.rs` (1,848),
`fixtures/dap/fake_adapter.py` and `fixtures/dap/transcript.json`. "New repo" is
`D:\ai projects\storytold\codedon` at scaffold steps 1–10 + B1 + B2 + (uncommitted) B3. New-repo
paths are cited as `crates/…`, `apps/codedon/…`, `contract/…`.

---

## 0. The stack in one page

| layer | chosen | version (2026-12-02) | licence | why in one line |
| --- | --- | --- | --- | --- |
| DAP protocol reference | **the official machine-readable schema, pinned by SHA-256 and used as a *verification fixture only* (not vendored)** + a first-party `contract/dap/shapes.json` written from it | spec **1.71.x** changelog; schema snapshot SHA-256 `ff8ae4c6…f5818`, 192 definitions | docs CC-BY-3.0-US / code MIT (both avoided by not vendoring) | the schema is the only authority for 192 definitions; our `~40` messages are a first-party subset and the conformance test is the gate (§4.1) |
| DAP client crate | **`codedon-dap`**, first-party session machine + first-party DAP envelope and types | new crate | MIT OR Apache-2.0 | every Rust DAP crate is dead, types-only, alpha, or one release old (§2.2); the used surface is ~40 messages |
| framing | **reuse `codedon-lsp::jsonrpc`'s `Content-Length` frame half** (`read_frame`/`write_frame`, 32 MiB cap, 16 KiB header cap, byte-at-a-time tests) — **not** its JSON-RPC envelope | pins unchanged | MIT OR Apache-2.0 | DAP is **not** JSON-RPC 2.0 (§4.2); sharing only the framing is exactly what step-8 E81 intended, and DAP gets the same cap/tests for free |
| transport | **stdio default; loopback TCP where the adapter requires it**, owned by the engine; `Transport::{Stdio, Tcp}`; TCP always loopback, never off-host | `tokio 1.54.1` (pinned) | MIT | verified transports do not agree: 4 of 5 adapters default to stdio, `dlv` is **TCP-only**, and `debugpy`/`codelldb`/`netcoredbg` also offer TCP (§4.3) |
| process supervision | **reuse `codedon-lsp::transport::ServerProcess`** (argv-only, scrubbed env, Windows Job Object kill-on-close / Unix process group, 8 KiB stderr tail) | `win32job =2.1.0`, `rustix =1.1.6` (pinned) | MIT OR Apache-2.0 | the exact guard the adapter tree needs already exists, is tested, and has no `unsafe`; a second tree-kill path is the defect (§4.10) |
| adapter detection | **reuse `codedon-lsp::detect`'s generic helpers** (`find_in_directory`, `default_pathext`, `known_directories`, `read_cmd_shim_script`) with a **new adapter registry** (data) and the same 3 s probe / 60 s cache; precedence user setting → env → known dirs → PATH | `which =8.0.6` (pinned) | MIT | one probe code path, two registries (§5.2); `codelldb` lives in a VSIX so it is user-configured only |
| adapters (detected, **never bundled**) | **debugpy**, **lldb-dap**, **codelldb**, **dlv**, **netcoredbg** | debugpy **1.8.22**; LLVM **23.1.7**; codelldb **v1.12.3**; dlv **v1.27.2**; netcoredbg **3.2.0-1092** | MIT / Apache-2.0 WITH LLVM-exception / MIT / MIT / MIT | a bundled LLDB is a 45–55 MB signed platform artifact and a licence boundary; the registry shows installed/missing honestly (§5.1) |
| session machine | `Created → Initializing → Configuring → Configured → Stopped ⇄ Running → Terminated \| Disconnected \| Failed`; handshake order **enforced**, adapter-order tolerant where the spec allows; per-request deadlines 5 s interactive / 30 s launch-attach-disconnect | — | — | debugpy answers `launch` only **after** `configurationDone` [PAIR old repo, recorded transcript], so waiting for the launch response before configuring deadlocks; the state machine must model the *initialized-event* boundary, not request order |
| reverse requests | **`runInTerminal` implemented through the step-9 terminal daemon** (new `argv` form on the terminald protocol: minor 3→4, feature `exec-argv-v1`); **`startDebugging` refused** with a typed error and `supportsStartDebuggingRequest:false` | `codedon-terminal`, vendored `terminald` protocol 67 / minor 4 | MIT OR Apache-2.0 / MIT (terminald) | codelldb's default `terminal: integrated` and lldb-dap's `console: integratedTerminal` need `runInTerminal`; `terminald`'s `command` is run **through a shell** and DAP requires argv to arrive verbatim, so the argv form is mandatory (§4.9) |
| breakpoints | per `(session, workspace-relative source)`; adapter verification recorded (`requested_line`/`verified_line`/`verified`/`message`); conditions/hitCondition/logMessage accepted; persisted per workspace with the source digest that was current when set | — | — | the old product's model was right but its UI could only set conditions through a file; B4 ports the model and adds the table editor (§4.6) |
| stack/scopes/variables | `threads → stackTrace(start, levels ≤ 20) → scopes → variables(reference, start, count)` waterfall; **paged variables** (100/page, 200 hard per page), string values truncated at 64 KiB with `truncated`; stale `variablesReference` is a typed refresh, not an error state | — | — | DAP 1.71 clarifies `start`/`count`; a debugger returns megabytes and the SSE ring caps a frame at 64 KiB (`crates/core/src/event.rs`), so paging is mandatory |
| evaluate / console / output | `evaluate(expression, frameId?, context ∈ watch/repl/hover/variables/clipboard)`; a REPL with history; `output` mapped by category (`stdout`/`stderr`/`console` → console tab, `telemetry` → engine log only, `important` → notice); ANSI stripped unless both sides advertise `supportsANSIStyling` | — | — | the old product had no REPL (a recorded limit); the console is the most-used debugging surface and is cheap here |
| launch configs | **engine-owned JSON** at `<data-dir>/workspaces/<ws>/debug.json` + user defaults at `<data-dir>/debug.json`; auto-detection (Cargo/Python/netcoredbg project); `.vscode/launch.json` **import is deferred (B4b)** with a named policy | `serde_json =1.0.154` (pinned) | MIT OR Apache-2.0 | the old file was `~/.codedon/debug.json`; the new data dir is engine-owned, per-workspace and survives a checkout move; importing VS Code configs is a separate trust decision |
| UI | **React 19.3.1 + `react-aria-components` 1.22.1 + `@tanstack/react-virtual` 3.14.31** (all pinned; **no new UI dependency**); Debug tab in the bottom dock, CM6 breakpoint gutter, status-bar segment | pinned | MIT / Apache-2.0 | every widget is an existing RAC primitive (Toolbar/Tree/Table/Tabs/Select/TextField/Disclosure/Dialog); the CM6 gutter API is `@codemirror/view` 6.44.2 |
| tests | **`codedon-fake-dap`** workspace binary speaking real DAP over real stdio **and** TCP; schema-shape goldens; Vitest view models; Playwright `debug` parity capture through the **real engine + real fake adapter process**; real adapters opt-in (`#[ignore]`d, report reasons) | Vitest 5.1.2, Playwright 1.65.2, axe 4.14.1 (pinned) | MIT / Apache-2.0 / MPL-2.0 dev-only | the repo's V3 rule: the fake speaks the real wire; a mocked channel proves nothing about framing, handshake order or process death |
| contract | **schema revision N+1, additive**: DAP session/adapters/config routes, 8 event types, ~12 error codes, bindings regen | next free revision: **11 if B3 lands first**, else 10 (see §6.0 — B2 took 9 and B3 labels itself 10 in the working tree) | — | the closed event/error vocabularies are fail-closed; a revision is the mechanism |
| security | debug sessions are **trust-gated per workspace, explicit user action per session, scrubbed environment, argv/env redaction, typed attach denial**; no process browser; no sandbox claim | — | — | §4.1 E6/E96: debugging is arbitrary code execution; attaching widens the privilege boundary |

**The three findings that change decisions rather than confirm them** (expanded in §4.2, §4.3/§5.4, §4.9):

1. **DAP is not JSON-RPC 2.0, so the step-8 "one framing implementation" is narrower than it sounds.**
   The shared `codedon-lsp::jsonrpc::Message` (jsonrpc/id/method/params/result/error) cannot carry a
   DAP frame: DAP messages are `{seq, type: "request"|"response"|"event", command/request_seq/success/event, arguments/body}`.
   Only `read_frame`/`write_frame`/`encode_frame`/`parse_headers`/`FramingError` are shared. B4 therefore
   has its own envelope, its own `seq` allocator, and a correlator keyed on **`request_seq`**
   (§4.2). Finding it late would have produced a "reuse" that silently serialises every message wrong.
2. **The step-8 transport table was wrong for `dlv` and incomplete for `debugpy`, and that changes the
   connection model.** `dlv dap` is **TCP-only** (it logs `DAP server listening at: <host>:<port>` to
   stdout; [PAIR delve docs + `service/dap/server.go`]) and defaults to `--only-same-user` (same-UID
   check). `debugpy`'s adapter speaks DAP **stdio when `--port` is absent** (`clients.Client("stdio")`
   in `src/debugpy/adapter/__main__.py`) *and* TCP-server mode with `--host/--port` + a
   `DEBUGPY_ADAPTER_ENDPOINTS` file [VERIFIED source; the old repo live-measured the TCP route
   2026-11-29]. So B4 prefers stdio for debugpy (one code path, no port-file race), keeps the TCP
   route as an override, and must implement the **dlv listen-line handshake** (§4.3) — a transport
   detail that only appears when you read the adapter's own output.
3. **`runInTerminal` requires a `terminald` protocol addition, because the terminal's `command` runs
   through a shell.** DAP says argument strings "must arrive verbatim" and puts the escaping burden on
   shell-using clients; `terminald`'s `CreateOrAttachPayload.command` is executed as
   `sh -c <command>` on Unix (`vendor/terminald/src/session.rs:1916-1924`) and as a shell command line
   on Windows. Joining DAP argv into that string is an injection path and breaks any argument with a
   space or quote. The step-9 freeze is "protocol major frozen at 67, only the minor moves", so B4 adds
   an optional `argv: Vec<String>` (and reuses the existing `env`/`env_to_delete`) under a negotiated
   minor (§4.9, §6). This was invisible in step 8 and is decidable now because step 9 exists.

---

## 1. Method

1. Read the governing documents first: `docs/PARITY.md` (`debug` row, no-cut gate, B4), §4.1 E6, §2.4,
   §3.1–§3.4 (crate layout/DAG/lints), §4.3 (process supervision), §8.2 (trust), §10 V1–V8,
   §12 (licence gate), §14 (DAP is phase 2, after step 10).
2. Read the step-8 record in full for the DAP design it decided (§5.1–§5.5, E84/E85/E92/E93/E96) and
   the step-9 record for the terminal daemon's create/attach surface and the hand-off note that
   `runInTerminal` belongs to the step that first has terminal sessions (§12). Read the step-10 record
   for the spawn guard and the log/transcript redaction rules B4 reuses (§4.3, §8), and the step-7
   record for the CM6 extension composition and the step-6 record for the UI stack and RAC contracts.
3. Read the old product's contract and code, read-only: `docs/debugger.md` (its honest status,
   adapter discovery, launch configs, dock, live proof, limits), `desktop/gpui/src/dap.rs` (framing,
   correlator, capabilities, events, breakpoint store, variable tree, watches, session state machine,
   startup sequence, launch-config detection, adapter discovery/overrides, endpoint file, transcript
   replay), `dap_client.rs` (transport, probes, tree-kill, `--dap-check`), `fixtures/dap/*`.
4. Read the new repo's actual code where B4 must reuse or extend it: `crates/lsp/src/{jsonrpc,
   transport,detect,client}.rs`, `crates/terminal/src/client.rs` (`CreateRequest`/`AttachResult`),
   `vendor/terminald/src/{protocol,session}.rs` (`command` semantics), `crates/engine/src/services.rs`
   + `http/*` (service/handler pattern), `crates/model/src/event.rs` (closed `EventType`),
   `contract/v1/VERSION` + `CHANGELOG.md` (revision history), `apps/codedon/src/commands/*`
   (command proxy + allowlist), the TS view-model/transport layout and the e2e specs.
5. Fetched the primary sources on 2026-12-02 and read the parts that decide behaviour:
   the DAP `changelog.md` (current **1.71.x**) and the official `debugAdapterProtocol.json`
   (192 definitions, SHA-256 recorded, licence files read); npm `@vscode/debugprotocol` metadata
   (1.68.0); crates.io metadata for `dap`, `dap-types`, `emmy_dap_types`; GitHub release metadata for
   `llvm/llvm-project` (23.1.7), `vadimcn/codelldb` (v1.12.3), `go-delve/delve` (v1.27.2),
   `Samsung/netcoredbg` (3.2.0-1092); PyPI `debugpy` (1.8.22); the `lldb-dap` README, the CodeLLDB
   MANUAL, `debugpy`'s adapter `__main__.py`, delve's `Documentation/api/dap` and
   `service/dap/server.go`, netcoredbg's README; Microsoft Learn on `SeDebugPrivilege`; Apple's
   debugging-tool entitlement (`com.apple.security.cs.debugger`) and the Python docs' macOS remote
   debugging note; the CodeMirror `@codemirror/view` gutter source.
6. **No adapter was installed or run in this pass, no debug session was measured here, and nothing was
   measured on macOS.** The old repo's live debugpy session (2026-11-29, Windows 11, 4.7 s,
   31-message transcript, exit 0) is cited as `[PAIR]` old evidence, not re-measured. Every claim that
   depends on a real adapter on a real OS is `[UNVERIFIED]` and names its B4 gate.
7. Checked the step-8/9/10 and B1/B2/B3 records against the working tree for contradictions that
   would change B4's wire plan; found one (contract revision collision, §6.0) and recorded it rather
   than silently picking a number.

**What this pass does not do.** It creates no crate, runs no adapter, changes no contract, does not
implement the contract revision it proposes, does not touch the uncommitted B3 work, and does not
review the working-tree B3 implementation beyond the `EventType`/revision question it forces.

---

## 2. Version table (registries fetched 2026-12-02)

### 2.1 Chosen

| item | version | licence | note |
| --- | --- | --- | --- |
| DAP spec reference | **1.71.x** (changelog); schema snapshot SHA-256 `ff8ae4c6cfd588a050e9346c35fd104748a27ef4518d1c3268529ca6f8ff5818`, 192 definitions | documentation CC-BY-3.0-US, code MIT (`License.txt`, `License-code.txt` in the spec repo) | pinned as a **reference + fixture**, not vendored (§4.1); the `meta` of the crate records the version and hash so a bump is a reviewed change |
| Rust crates added | **none** | — | B4 adds no third-party crate: framing/process/detection/wire are reused or first-party (§10) |
| `codedon-dap` | new workspace crate, first-party | MIT OR Apache-2.0 | session machine, DAP envelope/types, adapter registry, launch configs |
| adapter: `debugpy` | **1.8.22** (PyPI; `requires_python >=3.10`), MIT | MIT | Python; DAP over **stdio** (`python -m debugpy.adapter`) default; TCP-server mode (`--host/--port` + `DEBUGPY_ADAPTER_ENDPOINTS`) as an override |
| adapter: `lldb-dap` | **LLVM 23.1.7** (released 2026-12-02), ships with LLVM / Xcode CLT (`xcrun -f lldb-dap`) | Apache-2.0 WITH LLVM-exception | Rust/C/C++/Swift; DAP over **stdio**; launch config keys and `console: integratedTerminal` verified in the LLVM README |
| adapter: `codelldb` | **v1.12.3** (2026-08-23), MIT | MIT (adapter ships its own LLDB, so the adapter is the licence boundary) | Rust/C/C++; per-platform VSIX: `win32-x64` 50,943,475 B, `darwin-arm64` 45,390,048 B, `linux-x64` 55,571,094 B [VERIFIED release assets] — **never bundled**; `--stdio` per the old repo's implementation [PAIR], TCP/port override supported |
| adapter: `dlv` | **v1.27.2** (2026-09-08/09), MIT | MIT | Go; **TCP only** (`dlv dap --listen …`); logs `DAP server listening at: <host>:<port>`; DAP feature set includes threads, stack/scopes/vars, evaluate, setVariable, data breakpoints, hit conditions, restart, writeMemory, I/O redirection |
| adapter: `netcoredbg` | **3.2.0-1092** (2026-06-25), MIT | MIT (`LICENSE` in repo) | .NET/C#; DAP over **stdio** (`--interpreter=vscode`) or **TCP** (`--server[=port]`); win64 / osx-arm64 / linux release archives |
| UI | React **19.3.1**, `react-aria-components` **1.22.1**, `@tanstack/react-virtual` **3.14.31**, CodeMirror `@codemirror/view` **6.44.2** / `state` **6.7.6** | MIT / Apache-2.0 | all already pinned; **no new UI dependency** (the current RAC is 1.23.0 per the B3 record; B4 keeps the pin, as step-6/7/B3 do) |
| test tooling | Vitest **5.1.2**, Playwright **1.65.2**, `@axe-core/playwright` **4.14.1** | MIT / Apache-2.0 / MPL-2.0 dev-only | already pinned |

### 2.2 Evaluated and rejected, or explicitly deferred

| candidate | version / metadata | licence | verdict | reason |
| --- | --- | --- | --- | --- |
| **`dap`** (`sztomi/dap-rs`) | `0.4.1-alpha1`, 2023-09-19; repo last commit 2024-02; 128,540 recent downloads; has a `client` feature but max stable is **none** | MIT OR Apache-2.0 | **rejected** | alpha-labelled, unmaintained for ~3 years, and the one subsystem whose failure loses a live debug session; step-8 E84 already rejected it |
| **`dap-types`** (jDomantas) | `0.0.1`, 2024-05-22, 373 recent downloads, 2,353 code lines, types only, protocol **1.65** | MIT OR Apache-2.0 | **rejected** | types-only, a 0.0.x, 4 minor versions behind 1.71, no transport/client |
| **`emmy_dap_types`** | `0.2.0`, 2025-11-18, 53,955 recent downloads, 2,503 lines, types only, forked from dap-rs, protocol **1.62** | MIT | **rejected as a dependency; named type fallback** | it is the healthiest DAP types crate but types-only and ~1 year behind; take it only if the hand-rolled surface grows past ~60 messages (§9 falsifier) |
| **`dscode-dap`** | `0.1.0`, 2026-04-23, 136 downloads | MIT | **rejected** | one release, no evidence of use (step-8 E84) |
| **`@vscode/debugprotocol`** (generated TypeScript typings) | `1.68.0` (published 2024-10) | MIT | **not used, recorded** | the canonical *typings* package lags the spec; useful only to cross-check field names during review, never a build dependency |
| **vendoring `debugAdapterProtocol.json`** | 189,493 B, 192 definitions | docs CC-BY-3.0-US / code MIT | **rejected** | the licence split is ambiguous for a JSON schema, it is 190 KB of generated-ish JSON, and it would buy nothing the shape fixture does not: B4 commits a *first-party* `contract/dap/shapes.json` and records the schema SHA-256 as provenance; an opt-in test can validate against a developer-supplied schema file (§9.2) |
| **LLVM/codelldb/debugpy/dlv/netcoredbg bundled** | 45–55 MB per codelldb platform; LLDB is a signed platform artifact | mixed | **forbidden by §4.1 E6** | adapters are detected, never bundled; the UI shows installed/missing + the registry's install hint |
| **`process-wrap` / `command-group` for adapter supervision** | 11.0.0 / 5.0.1 | MIT / Apache-2.0 | **rejected** | the repo already measured `process-wrap` at +128 ms/spawn for the job wrapper (B3 §4.2) and already ships the `win32job` + `rustix` guard that kills a tree in 0 ms; reuse it |
| **a Rust JSON-Schema validator for the conformance test** | e.g. `jsonschema` crate | MIT | **deferred** | a first-party minimal required/type/enum validator over the ~40 used messages is ~200 lines, deterministic, and adds no crate; the external-schema check stays opt-in |
| **`substrate-framing`** | 0.1.0 (AGPL-3.0-only) | AGPL | **forbidden** | the licence gate refuses it; it is also ~40 lines (step-8) |
| **`async-lsp` as the DAP transport** | 0.2.4 | MIT | **rejected** (step-8 E81) | it cannot cancel an outbound request and pins `lsp-types 0.95`; DAP needs its own envelope anyway |

### 2.3 What is *not* a version question

- **Whether adapters are bundled.** No (§4.1 E6). B4 does not ship a debugger engine.
- **Whether debugging is sandboxed.** No (§8.5). The adapter and the debuggee run as the user; the
  product's boundary is consent + a typed honest denial, not a jail.
- **Whether the DAP client lives in the engine.** Yes. The webview may never hold the adapter process,
  the engine token or a raw socket (§3.1); the shell gets typed commands only.
- **Whether B4 implements `startDebugging` (child sessions).** No — typed refusal with a named trigger
  (§4.9). `runInTerminal` is implemented because step 9 exists.
- **Whether the Debug surface is a bottom-dock tab.** Yes, parity: the old `debug` capture is the
  Debug dock; the new shell already has the bottom panel (step 6/9).

---

## 3. What exists today, and what B4 has to change

### 3.1 Baseline (honest)

The new repo has: the engine with services/handlers for index and LSP
(`crates/engine/src/services.rs`, `http/{index,lsp}.rs`), the shared first-party JSON-RPC framing
(`crates/lsp/src/jsonrpc.rs`), the process guard (`crates/lsp/src/transport.rs`), the detection
helpers (`crates/lsp/src/detect.rs`), the durable terminal (`crates/terminal`,
`vendor/terminald`), the Tauri command/allowlist layer, the React shell with the bottom panel, and
the Playwright/Vitest harnesses. It has **no `codedon-dap` crate, no DAP routes, no DAP event types
and no Debug UI**; `contract/v1/VERSION` is schema revision 9 (B2). The working tree contains
uncommitted B3 work (`crates/jobs/`, `crates/model/src/{event,job}.rs`, UI edits) whose model comments
already label its additions "schema revision 10".

The old product's debugger is live-proven for **Python only**, on one Windows machine: a real
`python -m debugpy.adapter` process, one breakpoint, `stopped`, stack/scopes/locals, `evaluate`,
continue, exit 0, 4.7 s, 31-message transcript [PAIR `docs/debugger.md` §5]. Rust is *unverified*
(no codelldb/lldb-dap on that host; the adapter-missing state was captured). Attach, REPL, variable
paging, breakpoint-condition UI, `runInTerminal` and `startDebugging` do not exist there (§8 limits).
`:debug` is one of the 35 parity captures and is **not yet ported or asserted**.

### 3.2 The old product's contract (the spec source)

What parity requires, read from `docs/debugger.md` and the code — this is the behaviour B4 must keep
or knowingly improve:

| area | old behaviour |
| --- | --- |
| adapter discovery | debugpy built-in probe (`CODEDON_PYTHON` → `python` → `python3` → `py`, import check prints version); codelldb/lldb-dap discovered via `CODEDON_CODELLDB`, VS Code-family extension dirs (`~/.vscode*/extensions/vadimcn.vscode-lldb-*/adapter/*`) and `PATH`; missing adapter is a first-class state with the searched paths and an install hint |
| Python launch route | `python -m debugpy.adapter --host 127.0.0.1 --port 0` with `DEBUGPY_ADAPTER_ENDPOINTS=<temp file>`; poll the file for `{"client":{"host","port"}}`, connect by TCP, remove the file on shutdown [PAIR measured]; **the `debugpy --listen … --wait-for-client` route was measured not to print its port and is not used** |
| session model | one session at a time; `DebugSession` with status (`idle/connecting/initializing/running/paused/exited/terminated/failed`), verb gating per state, adapter exit classified as a crash with code |
| requests | `initialize`, `launch`, `setBreakpoints` (with `condition`/`hitCondition`/`logMessage`), `setExceptionBreakpoints`, `configurationDone`, `continue`, `next`, `stepIn`, `stepOut`, `pause`, `threads`, `stackTrace` (32 frames), `scopes`, `variables` (one page, recursive containers), `evaluate` (`context: "watch"`, at the selected frame), `terminate`, `disconnect` (`terminateDebuggee:true` fallback) |
| events | `initialized`, `stopped`, `continued`, `output`, `exited`, `terminated`, `breakpoint`, `thread`/`process`/`capabilities` (console note), unknown → `Other` (never silently dropped) |
| breakpoints | per-file store keyed by path+line, toggle/disable/re-enable, adapter verification + line relocation, `breakpoint` event apply/remove, persisted per project |
| stack/variables | frames `name · file:line`; clicking a frame opens the file at the line (only inside a Files root, otherwise reported); scopes expand lazily; values render `value : type`; a new stop clears stale state |
| watch | expression list evaluated at the selected frame, persisted per project, error surfaced from the adapter |
| output | adapter stdout/stderr/telemetry + a protocol trace, bounded 4,000 lines |
| dock | toolbar with adapter picker/Start/Continue/Over/In/Out/Pause/Stop/JSON/Re-scan, call stack, variables, watch, breakpoint list with verified/unverified/disabled dots, output, status/footer; gutter dots (filled/hollow/faint) with click-to-toggle; paused-line tint + scroll into view; status-bar `debugging · …` / `adapter missing · …` segments |
| keys | `F5`, `Shift+F5`, `F9`, `F10`, `F11`, `Shift+F11`, `Ctrl+Shift+D`, `Ctrl+F5`; palette commands; all rebindable |
| persistence | last config, breakpoints, watches per project |

### 3.3 Defects and gaps in the shipped path (each becomes a B4 gate)

| # | defect / gap | evidence | B4 gate |
| --- | --- | --- | --- |
| D1 | **Attach mode is absent.** The product launches only. | `docs/debugger.md` §8 | G-B4-12 (typed pid attach + platform denial mapping) |
| D2 | **No REPL console.** `evaluate` is only issued for a watch. | §8 | G-B4-7 |
| D3 | **No variable paging** (`supportsVariablePaging:false`): one response per container, tree caps render. | §8 | G-B4-6 |
| D4 | **Breakpoint options have no UI** — conditions/hit counts/log messages are only settable through JSON/persisted file. | §8 | G-B4-5 |
| D5 | **No `runInTerminal`**; `supportsRunInTerminalRequest:false`, so an adapter that needs an integrated terminal fails or falls back. codelldb's default `terminal: integrated` is exactly that case. | old `initialize_arguments`; CodeLLDB MANUAL | G-B4-9 |
| D6 | **No `startDebugging`**; a child session request is refused (old client answered nothing / error). | old `dap.rs` | G-B4-10 (typed refusal) |
| D7 | **Telemetry `output` events are painted into the user console** alongside stdout. | old `OutputBuffer` mapping | G-B4-8 |
| D8 | **No source references** (`source` request for `sourceReference`/disassembly); a frame in generated code has no viewer. | old request table | G-B4-14 (bounded `source` fetch, read-only) |
| D9 | **No thread switching UI** (threads request exists for the fake test). | old dock | G-B4-16 |
| D10 | **Adapter discovery is five hard-coded probes** with no shared registry, no cache and no version reuse; every new adapter is code. | old `dap_client.rs` | G-B4-15 |
| D11 | **The adapter runs with the full inherited environment, no trust gate, no redaction**, and the debug config file is trusted configuration that names executables. | §1 "security boundary"; §2.3 | G-B4-13 |
| D12 | **macOS is untested**; the old proof is Windows-only, and macOS debugging needs entitlements/root (§8.2). | §8 limits; Apple docs | G-B4-18 (macOS job) |
| D13 | **No wire contract at all** in the old product's new-repo equivalent: the old app spoke DAP in-process. B4 is the first time DAP crosses the engine boundary, so caps/redaction/events are new design. | — | G-B4-14 |

### 3.4 What B4 does **not** have to build

- **An adapter or a debugger engine.** Detected, never bundled.
- **A second process supervision / tree-kill path.** Reuse the step-8 guard.
- **A second terminal.** `runInTerminal` uses the step-9 daemon and its sessions.
- **A second LSP-style framing layer.** Reuse the frame half.
- **A reverse-debugging / memory / disassembly UI.** `readMemory`, `disassemble`, `stepBack`,
  `reverseContinue`, data breakpoints and function breakpoints are *reported as unsupported* when the
  adapter offers them (the UI does not fake them); named follow-ups live in §14.
- **A `.vscode/launch.json` importer** (B4b, §5.3).
- **A process browser for attach.** Typed pid only; no enumeration surface (§8.2).

---

## 4. The DAP client (`codedon-dap`)

### 4.1 Protocol snapshot, types, and the schema-conformance test

**Decision: hand-rolled first-party types for the used surface, pinned to the 1.71.x schema, with a
committed first-party shape contract and a conformance test.**

- The crate records in `meta` (a compile-time constant, also exposed on `GET /v1/dap/adapters`):
  `spec: "1.71"`, `schema_sha256: "ff8ae4c6…f5818"`, `definitions: 192`, fetched 2026-12-02 from
  `https://raw.githubusercontent.com/microsoft/debug-adapter-protocol/gh-pages/debugAdapterProtocol.json`
  [VERIFIED download; hash computed with `Get-FileHash`].
- `crates/dap/src/types.rs` declares the ~40 messages/objects B4 uses with `#[serde(default)]`,
  `Option`, and a `Value` passthrough for vendor extensions. **Every object keeps unknown fields when
  it is re-emitted and ignores them when it is consumed** — adapters extend DAP freely
  (debugpy's `debugpySockets`, lldb-dap's `outputPresentation`, dlv's `substitutePath`), and a
  fail-closed client would break on a vendor field.
- `contract/dap/shapes.json` is first-party data: for each message/object, the field names we read or
  write, their JSON types, and which are required **by us** vs by the spec. It is written from the
  specification with the snapshot hash as provenance, not copied from the schema file (the licence
  split makes a vendored schema a question with no upside; §2.2).
- The conformance test (`crates/dap/tests/conformance.rs`) does two things without a network:
  1. **Shape**: every `serde` serialization of a test fixture is validated against `shapes.json`
     (required present, type matches, no unexpected field we do not know), and every type declared in
     `types.rs` appears in `shapes.json` — so a hand-added field cannot drift.
  2. **Opt-in full schema**: when `CODEDON_DAP_SCHEMA=<path>` is set, the same fixtures are validated
     against the real schema with a first-party minimal validator (required/type/enum, `allOf` and
     `$ref` resolved one level — the schema is inheritance-heavy, 192 definitions, so the test
     resolves refs rather than hand-copying). The job is `#[ignore]`d and named in the opt-in job.
- Version coupling is deliberate: DAP has no `$id`/version field in the schema; the changelog is the
  version. The `meta` snapshot is how a bump becomes a recorded change, exactly as step-8 said.

**Why not generated types.** A generator from JSON Schema produces serde-awkward types for an
inheritance-heavy schema (192 definitions, `allOf` everywhere) and the result is wire code nobody
reads; the hand-rolled subset is ~600 lines, has a shape gate, and an unknown-field policy the
generator would not give. Falsifier: if the used surface exceeds ~60 messages or a schema bump breaks
more than two fixtures, take `emmy_dap_types 0.2.0` for types only and keep the envelope/transport
first-party.

### 4.2 Framing reuse and the envelope (DAP is not JSON-RPC 2.0) — decision

**Decision: reuse `codedon-lsp::jsonrpc`'s frame layer; implement a separate DAP envelope and
correlator in `codedon-dap`.**

What is reused (byte-identical behaviour, already golden-tested):

| reused | from | why it is enough |
| --- | --- | --- |
| `encode_frame`, `read_frame`, `write_frame`, `parse_headers`, `FramingError`, `MAX_FRAME_BYTES` (32 MiB), `MAX_HEADER_BYTES` (16 KiB) | `crates/lsp/src/jsonrpc.rs` | the DAP base protocol is `Content-Length: N\r\n\r\n` + UTF-8 JSON, case-insensitive header, extra headers ignored, exactly N body bytes — the same frame rules; the 32 MiB cap is the same DoS guard |

What is **not** reused (and why):

| not reused | DAP reality |
| --- | --- |
| `Message::{Request, Notification, Response, Error}` | DAP has no `method`/`params`/`jsonrpc`. A request is `{seq, type:"request", command, arguments?}`; a response is `{seq, type:"response", request_seq, success, message?, body?}`; an event is `{seq, type:"event", event, body?}`. There is no notification kind: every reverse message is a request the client must answer (with `success:false` when refusing). |
| `RequestId` allocator + pending map keyed by that id | DAP's id is our own **`seq`** (a monotonically increasing integer we allocate) and the correlation key is the **adapter's `request_seq`** = our `seq`. Adapter→client requests carry *their* `seq`; we must answer with a response whose `seq` is ours and `request_seq` is theirs. One integer namespace per direction is not enough — the client and the adapter each count their own `seq`. |
| `$/cancelRequest` | DAP cancellation is the `cancel` request (1.37, `supportsCancelRequest`). B4 sends `cancel` when a UI request is superseded (e.g. a new `stackTrace` while the old one is in flight) and drops the stale response. |

The DAP message type is `enum Message { Request{seq,command,arguments}, Response{seq,request_seq,success,message,body}, Event{seq,event,body} }`
with `#[serde(deny_unknown_fields)]` **off** (vendor fields), parse-level validation of `type`, and a
`seq` allocator per connection (our seq starts at 1; we do not trust or reuse adapter seq values).
Every request gets a deadline: **5 s interactive**, **30 s `launch`/`attach`/`disconnect`** (step-8
§5.4), surfaced as `dap_timeout` with the command name and elapsed.

The falsifier is the step-8 R8-5 one applied to DAP: if the fakes expose a framing/correlation bug
class the byte-at-a-time tests cannot cover (e.g. two responses to one request, an adapter that
reuses `seq`), the layer is wrong, not the adapters.

### 4.3 Transport matrix (verified) and connection ownership

| adapter | speaking DAP | evidence | B4 default |
| --- | --- | --- | --- |
| `debugpy` | **stdio** when the adapter is started with no `--port` (`python -m debugpy.adapter`); TCP-server mode with `--host H --port P` and an endpoint file | `src/debugpy/adapter/__main__.py`: `if args.port is None: … clients.Client("stdio")`, and `DEBUGPY_ADAPTER_ENDPOINTS` written when set [VERIFIED source]; old product measured the TCP endpoint-file route live [PAIR] | **stdio** (one path, no port file, no race); TCP override available |
| `lldb-dap` | **stdio** | LLVM README: "launched by the IDE" with stdin/stdout as the channel; `console`/`stdio` config keys documented [VERIFIED README] | **stdio** |
| `codelldb` | **stdio** (`--stdio`) per the old product's adapter command; TCP (`--port`) is supported as an override | old `codelldb_command`/`AdapterTransport` [PAIR]; the CodeLLDB MANUAL does not document the raw adapter CLI [UNVERIFIED flag] | **stdio**, gated by the opt-in real-adapter job |
| `dlv` | **TCP only** (`dlv dap --listen 127.0.0.1:PORT`); logs `DAP server listening at: <host>:<port>` on stdout; `--only-same-user` default true | delve `Documentation/api/dap` (debugger output section) + `service/dap/server.go` (`listener`, `sameuser.CanAccept`) [VERIFIED docs/source] | **TCP** with the listen-line handshake (§ below) |
| `netcoredbg` | **stdio** (`--interpreter=vscode`); **TCP** (`--server[=port]`) | netcoredbg README `--help` text [VERIFIED] | **stdio** (TCP override available) |

**Ownership rules** (each testable):

- stdio: one `ServerProcess::spawn` (argv-only), stdin/stdout as the DAP channel, stderr pumped into
  the bounded tail and the engine log (a debug adapter's stderr is the first diagnostic when it
  fails); `kill_on_drop(true)` plus the Job Object/process group.
- TCP: the engine **always** connects to a loopback address it controls; it never connects to a
  user-specified host. For `dlv` the engine spawns `dlv dap --listen 127.0.0.1:0` and reads stdout
  lines until `DAP server listening at: <host>:<port>` (bounded: 10 s, 64 KiB of stdout, then kill and
  `dap_adapter_failed` with the tail). Parsing a documented startup line is a smaller contract than
  picking a port and racing another process for it; the fallback is `--listen 127.0.0.1:<chosen>` with
  one retry. For the overrides (`debugpy`, `codelldb` TCP) the adapter is told a port the engine chose
  and the engine connects after the adapter's readiness signal; an adapter that does not become ready
  in 10 s is killed.
- **A TCP DAP listener must not be reachable off-host.** `dlv`'s `--only-same-user` is an extra
  safeguard, not the control; the engine passes `127.0.0.1` explicitly (never `:0` on `0.0.0.0`).
- The engine owns the reader task, the writer queue, the seq allocator and the transport handle; a
  dropped session disconnects, terminates (if advertised) and tree-kills (§4.10).

### 4.4 Session state machine, handshake order, deadlines

```
Created ──initialize──► Initializing ──initialized event──► Configuring
   │                          │                               │
   │                          └──failure/exit──► Failed        ├── launch/attach (sent by us)
   │                                                           ├── setBreakpoints* / setExceptionBreakpoints
   │                                                           └── configurationDone ──► Configured
   │                                                                                        │
   └──────────────────────────────────────────────────────────────────────────────► Stopped ⇄ Running
                                                                                            │
                                                       exited/terminated/disconnect ──► Terminated | Disconnected
```

Rules (each a test):

- `initialize` is the first request; the adapter's `initialize` response carries the capability block
  (stored; drives every optional request and the UI's "supported/unsupported" notes).
- The **`initialized` event**, not the `launch` response, opens configuration. debugpy sends its
  `launch` response only *after* `configurationDone` [PAIR recorded transcript message 12], so the
  client sends `setBreakpoints*` → `setExceptionBreakpoints` → `configurationDone` on `initialized`
  regardless of the launch response; codelldb's `launch` response arrives earlier and the same code
  path works.
- `configurationDone` is sent only when the adapter advertises `supportsConfigurationDoneRequest`
  (optional since 1.3; all five B4 adapters advertise it). `setExceptionBreakpoints` is sent with the
  adapter's advertised `exceptionBreakpointFilters` defaults only when it advertises filters,
  otherwise it is omitted (an empty filter set is legal but buys nothing).
- `stopped` carries `reason`/`threadId`/`allThreadsStopped`/`text`/`description`/`preserveFocusHint`;
  B4 records them all and the UI renders `reason` with a friendly word and the adapter's `description`
  (never the other way around).
- An adapter exit while a session was live is **a crash**, classified with the exit code and stderr
  tail; it is never rendered as a paused state (old product's rule, kept).
- Every state transition is an event (`dap.*`); the UI never merges state locally (step-10 rule).

### 4.5 Requests and events implemented (the used surface)

Requests: `initialize`, `launch`, `attach`, `setBreakpoints`, `setFunctionBreakpoints` (accepted only
to clear, if offered), `setExceptionBreakpoints`, `configurationDone`, `threads`, `stackTrace`,
`scopes`, `variables`, `evaluate`, `setVariable` (type modelled, **not sent**: the B4 variable UI is
read-only; the wire shape exists so the follow-up does not re-cut the contract), `continue`, `next`,
`stepIn`, `stepOut`, `pause`, `disconnect`, `terminate`, `restart`, `source`, `loadedSources`
(optional view), `cancel`; `completions` and `setExpression` are deferred.

Events: `initialized`, `stopped`, `continued`, `exited`, `terminated`, `output`, `breakpoint`,
`thread`, `process`, `capabilities`, `module`, `invalidated`, plus **unknown events stored as
`Other { event, body }`** in the session's trace ring so a vendor event is inspectable, never silently
dropped (old product's rule).

Caps that decide behaviour:
`supportsConfigurationDoneRequest`, `supportsTerminateRequest`, `supportsRestartRequest`,
`supportsVariablePaging`, `supportsVariableType`, `supportsSetVariable`, `supportsConditionalBreakpoints`,
`supportsHitConditionalBreakpoints`, `supportsLogPoints`, `supportsFunctionBreakpoints`,
`supportsExceptionFilterOptions`, `supportsEvaluateForHovers`, `supportsDelayedStackTraceLoading`,
`supportsSteppingGranularity`, `supportsANSIStyling`, `exceptionBreakpointFilters`.
Optional requests are **only** sent when advertised; an unadvertised request is a UI affordance the
panel disables with the reason, not a failed round-trip.

### 4.6 Breakpoints

- Model: `(workspace_relative_path, line, condition?, hit_condition?, log_message?, enabled)` →
  adapter result `{ verified, verified_line, id?, message? }`. The wire reports
  `requested_line`/`verified_line`/`verified`/`message` so a relocated breakpoint is visible (old
  model, kept).
- `setBreakpoints` is per source and always sends the **current breakpoint set for that file**
  (DAP replaces the file's set); `sourceModified: false` and the source's digest is recorded at set
  time, so the UI can mark a point stale when the file changes (parity+; the old product had no digest).
- `breakpoint` events apply by adapter `id` (verify/relocate/remove); a `changed` event with
  `reason` is handled (1.70 clarified representation of breakpoints after `changed`).
- Persistence: per workspace `debug.json`; restored before `configured`, sent during the configured
  phase for every file with points (the old product did this).
- UI: gutter dots (filled = verified, hollow = unverified, faint = disabled), `F9` toggle, click dot,
  and the breakpoint table with per-row condition/hit/log editors (§7). Function/data breakpoints are
  reported unsupported in B4.

### 4.7 Stack, scopes, variables

- Waterfall: `threads` → select `threadId` (default: the stopped thread; the panel shows the list when
  >1) → `stackTrace{threadId, startFrame, levels ≤ 20}` → `scopes{frameId}` →
  `variables{variablesReference, filter?, start, count}`.
- **Paging** (new vs old): `supportsVariablePaging` drives a "load more" affordance; `start` is the
  index into the container's children, `count` ≤ 100 per request, ≤ 200 per page in the model. DAP
  1.71 clarifies that `start` beyond the end returns an empty array and fewer than `count` means no
  more — the client relies on that, not on an adapter-specific total.
- Caps: string `value` truncated at **64 KiB** with `truncated: true`; per-response variable count
  capped; the SSE ring frame cap is 64 KiB (`crates/core/src/event.rs`), so a variables page is
  transported as a cascade: the engine returns a page (name/value/type/variablesReference/…), and a
  single variable's 64 KiB string is what the frame cap is sized for. A page that would exceed the
  frame cap is split by the engine with an explicit `truncated`/`more` marker.
- A `variablesReference` from a previous stop is invalid after `continued`/`stopped`: the session
  bumps a **stop generation**, and a `variables` request for a stale reference returns
  `dap_request_failed` (`stale reference`) which the UI turns into a refresh, not an error banner.

### 4.8 Evaluate, watch, REPL console, output

- `evaluate(expression, frameId?, context)` with contexts `watch`, `repl`, `hover`, `variables`,
  `clipboard`; frameId is the selected frame when paused, omitted when running.
- **REPL**: an input box with history (Up/Down, per session), `context: "repl"`, results as transcript
  rows `expression → value : type` or the adapter's error (`success:false`, `message`). lldb-dap's
  `repl-mode`/`commandEscapePrefix` means a console expression can be an LLDB command; B4 sends the
  input verbatim as `evaluate` and shows the adapter's string — it does not try to distinguish
  commands from expressions (the adapter owns that decision; §5.4).
- **Watch**: a list of expressions, evaluated at every stop for the selected frame; errors shown per
  row, not on the session.
- **Output**: `output` events carry `category` (`console|important|stdout|stderr|telemetry`), `output`,
  optional `source`/`line`/`column`, `group`, `variablesReference`. Mapping: `stdout`/`stderr`/
  `console` → the console tab; `telemetry` → the engine log only (never the user console — fixes old
  D7); `important` → an inline notice in the Debug panel plus the log. Lines are split, partial lines
  flushed on stop/terminate, buffer bounded (4,000 lines / 512 KiB per session, old numbers).
- **ANSI**: the client advertises `supportsANSIStyling:false` (the webview console is plain text) and
  **strips** ANSI SGR/OSC sequences defensively before rendering (adapters sometimes ignore the
  capability); the stripper is a first-party scanner with tests (no new dependency).
- Requests carry no timeout on the UI side beyond the engine's 5 s; the engine cancels a superseded
  request with DAP `cancel` when the adapter advertises `supportsCancelRequest` and otherwise drops
  the response by seq (stale responses counted, never mis-matched).

### 4.9 Reverse requests: `runInTerminal` (implemented), `startDebugging` (refused)

**`runInTerminal` — implemented through `terminald`.** Flow:

1. The adapter sends a reverse `request` with `arguments: {kind?, title?, cwd?, args: [argv],
   env?: {VAR: string|null}, argsCanBeInterpretedByShell?}`.
2. The engine validates: argv is non-empty, the executable is not resolved through the engine (the
   adapter chose it — it is the user's chosen adapter asking to run the user's debuggee); `cwd` must be
   inside the trusted workspace root or the workspace itself; `env` values are allowed but
   `null` means remove (the terminal daemon's `env_to_delete` already supports this); the session's
   terminal count is capped (2 per debug session) so an adapter cannot fork unbounded terminals.
3. The engine creates a terminal session through `codedon_terminal::TerminalClient::create_or_attach`
   with the **new argv form** (below), workspace-tagged like every terminal, and returns
   `{ processId: pid, shellProcessId: pid }` from `AttachResult.pid` (the terminal's child is the
   debuggee itself because we pass argv, not a shell command).
4. The UI shows the terminal tab (existing Terminal panel; a `dap.terminal` event carries
   `{session_id, title, workspace}`), and the status line names it.
5. On session end the terminal is **not** killed automatically unless the adapter terminates it; the
   user can keep the terminal (the old terminal UX owns its lifetime). A `disconnect` with
   `terminateDebuggee:true` kills the terminal session (typed action, visible in the log).

The terminald protocol addition (the reason this is a decision, not a detail):

- `CreateOrAttachPayload.command: Option<String>` is executed as `sh -c <command>` on Unix
  (`vendor/terminald/src/session.rs:1916-1924`) and as a shell command line on Windows. DAP requires
  argument strings to "arrive verbatim" and puts shell escaping on the client. Joining argv into a
  string is an injection path and mangles any argument containing a space or quote.
- Therefore: **protocol minor 3 → 4**, adding `argv: Option<Vec<String>>` to the create payload (and
  the same to `crates/terminal`'s `CreateRequest`), a `feature_minor("exec-argv-v1") = Some(4)` entry
  in the daemon's closed feature vocabulary, and the `exec-argv-v1` word in `daemon_features()`. The
  existing machinery is exactly right for this: the major stays frozen at 67, `negotiate_minor` takes
  the smaller of the two numbers, an old daemon simply lacks the feature, and the client's
  `DaemonCaps::require("exec-argv-v1")` fails with the typed `unsupported_in_protocol_minor` text that
  B4 surfaces as the `runInTerminal` hint ("the terminal daemon is older than this build; restart it").
  `argv` wins over `command` when present; both are rejected together. The daemon keeps the `command`
  behaviour for the terminal UI. The change must rerun the step-9 survive proof (G-B4-9 b).
- A minimum terminald version is therefore a **product prerequisite** for `runInTerminal`; a host with
  an older daemon still debugs, with the typed reverse-request failure instead of a hang.
- `argsCanBeInterpretedByShell: true` in the request is **refused** (`dap_reverse_request_failed` with
  a clear message) because B4 does not use a shell — that is the honest answer, and the client
  advertised `supportsArgsCanBeInterpretedByShell:false` anyway.
- If the terminal daemon is unavailable, `runInTerminal` fails with a typed error and a message
  telling the user to start/fix the terminal daemon; it **never** silently falls back to an engine
  child process (the step-8 rule: a documented limitation, not a silent hang).

**`startDebugging` — refused for B4.** The client advertises
`supportsStartDebuggingRequest:false` and answers a reverse `startDebugging` with a JSON DAP error
response (`success:false`, message "child debug sessions are not supported in this build") and a
`dap_reverse_request_unsupported` event; the parent session continues. Trigger to implement: a real
adapter that needs it for a parity target (lldb-dap's `start-debugging` custom command exists for
fork/exec; js-debug uses it, and js-debug is not a B4 adapter) — recorded as B4b/candidate.

### 4.10 Termination and tree-kill

`disconnect` (graceful, `terminateDebuggee` per capability) → `terminate` (only if
`supportsTerminateRequest`) → close the Job Object / `SIGKILL` the process group → reap. The adapter
tree **is** the debuggee tree for dlv/lldb-dap/debugpy (they spawn the debuggee themselves), and for
`runInTerminal` the debuggee is a terminald child, so the two kill paths are the two existing guards.
A `terminate` that times out is a tree-kill plus `dap.terminated { forced: true }`. The session's
`terminated` event fires once; a duplicate adapter `terminated` is ignored. Engine shutdown ends all
sessions the same way (no orphan adapters; G-B4-11).

---

## 5. Adapters and detection

### 5.1 Adapter matrix (the registry data)

| id | label | languages | detection | transport | launch/attach config (the keys B4 writes) | install hint |
| --- | --- | --- | --- | --- | --- | --- |
| `python` | Python (debugpy) 1.8.22 | Python | `CODEDON_DEBUGPY_PYTHON` → `<python> -c "import debugpy; print(debugpy.__version__)"` for `python`, `python3`, `py` (3 s probe), then `-m debugpy.adapter` argv | stdio (`python -m debugpy.adapter`); TCP override via `--host/--port` + endpoint file | `program`, `args`, `cwd`, `env`, `stopOnEntry`, `justMyCode`, `console: internalConsole` | `pip install debugpy` (or select an interpreter that has it) |
| `lldb-dap` | LLDB DAP (LLVM 23.1.7) | Rust/C/C++/Swift/ObjC | user setting → `PATH` → `llvm-*/bin` on `PATH` → Xcode CLT (`xcrun -f lldb-dap`, macOS) → VS Code LLVM extension dir | stdio | `program`, `args`, `cwd`, `env`, `stopOnEntry`, `console` (`internalConsole` default; `integratedTerminal` uses `runInTerminal`), `stdio` (LLVM 22+), `sourceMap`/`sourcePath`, `initCommands`… | `xcode-select --install` (macOS) or an LLVM install |
| `codelldb` | CodeLLDB 1.12.3 | Rust/C/C++ | user setting only (`CODEDON_CODELLDB` path, or a VSIX extension dir `~/.vscode/extensions/vadimcn.vscode-lldb-*/adapter/{codelldb,lldb-dap,lldb-vscode}[.exe]`) | stdio (`--stdio`); TCP override | `program`, `args`, `cwd`, `env`, `envFile`, `stdio`, `terminal` (`integrated` default → `runInTerminal`), `stopOnEntry`, `cargo`, `sourceMap`, `breakpointMode` | install the CodeLLDB extension (MIT) or set the path |
| `go` | Go (dlv 1.27.2) | Go | `PATH`, `~/go/bin`, `%USERPROFILE%\go\bin`, `GOPATH/bin` | **TCP** (`dlv dap --listen 127.0.0.1:<port>`) | `program` / `mode: debug\|test\|exec\|attach`, `args`, `cwd`, `env`, `buildFlags`, `substitutePath`, `stopOnEntry`, `showGlobalVariables`, `hideSystemGoroutines` | `go install github.com/go-delve/delve/cmd/dlv@latest` |
| `dotnet` | .NET (netcoredbg 3.2.0) | C#/F#/VB | `PATH`, `~/.dotnet/tools`, `%USERPROFILE%\.dotnet\tools`, `Scoop` shims; `--version` probe | stdio (`--interpreter=vscode`); TCP (`--server`) override | `program` (dll), `args`, `cwd`, `env`, `stopAtEntry` (adapter's own key; netcoredbg expects `processId` for attach) | download the netcoredbg release archive / package manager |

**Never bundled** (§4.1 E6). The registry records the licence label per adapter so the UI's
third-party view is honest (LLDB: Apache-2.0 WITH LLVM-exception; codelldb: MIT, and its bundled LLDB
means the *adapter* is the licence boundary; debugpy/dlv/netcoredbg: MIT). The detected artifact never
enters `Cargo.lock` or `deny.toml`'s graph.

### 5.2 Detection machinery (reuse, precedence, probes, cache)

One probe implementation, two registries. `codedon-dap` reuses from `codedon-lsp::detect`:
`find_in_directory` (PATH/PATHEXT), `default_pathext`, `known_directories`, `read_cmd_shim_script`
(npm `.cmd` shims matter for a `debugpy` installed via a Node-free path? no — but a user-provided
wrapper can be one), `now_millis`. It adds an adapter `Detector` with the same rules:

- precedence: explicit user setting (path or full argv) → environment override
  (`CODEDON_DAP_ADAPTER_<ID>`) → known directories → `PATH` (PATHEXT on Windows); a `.cmd` shim is
  resolved to its script, never spawned through `cmd.exe /C` (the step-8 rule).
- `--version` probe with a **3 s** timeout and kill, result cached for **60 s**; the second detection
  runs no probe (a counter test, the step-8 pattern).
- an adapter that exists but fails `--version` is reported `available: false` with the stderr tail, not
  hidden; the UI's install hint names the searched paths and the licence.
- no network call, ever.

The registry is data (TOML/JSON in the crate), overridable by user settings, and the same table drives
`GET /v1/dap/adapters`, the UI picker and the "adapter missing" state.

### 5.3 Launch configurations

- **Engine-owned, per workspace**: `<data-dir>/workspaces/<workspace-id>/debug.json` holds
  `{ last, launch_configs: [...], breakpoints: [...], watches: [...] }`; `<data-dir>/debug.json` holds
  user-level defaults/overrides (adapter paths, default config). The engine owns these files (they are
  in the data dir, written atomically with the same policy as other engine state) — not a workspace
  file the repo can carry, and not `~/.codedon/debug.json` (old path; the new data dir is the product's
  contract).
- **Auto-detection** (the old product's priority, kept): explicit/remembered config → Cargo
  (`[[bin]] name` else package name → `target/debug/<name>[.exe]`, refuse honestly when not built) →
  Python entry (`active .py` → `main.py`/`app.py`/`run.py`/`__main__.py`/`cli.py` → single top-level
  `.py`) → `.csproj`/`<AssemblyName>.dll` (netcoredbg) → Go (`main.go` / package main) for dlv.
- The config is a JSON object with the adapter id plus `request: "launch"|"attach"` and the adapter's
  arguments passed through; the engine validates the subset it maps (`program`, `args`, `cwd`, `env`,
  `stopOnEntry`) and passes unknown keys to the adapter (that is how adapter-specific options keep
  working without the engine knowing each adapter's schema).
- **`${…}` substitution** resolves only `${workspaceFolder}` and the active file's
  `${file}`/`${relativeFile}`/`${fileBasename}`. `${env:…}`, `${input:…}`, `${command:…}` are refused
  with a named error: the first would hand the user's environment to the adapter's launch arguments,
  the latter two need UI machinery B4 does not have.
- **VS Code `launch.json` import is B4b** (deferred, named): a read-only, explicit "Import
  launch.json" action that reads `<workspace>/.vscode/launch.json` through the fs boundary and offers
  the configurations as *suggestions* (never auto-runs), with the same substitution refusals and a
  banner naming the source file. Deferred because it is a trust/UX decision of its own and parity does
  not need it.

### 5.4 Adapter-specific quirks (each a test in the fake matrix or the opt-in job)

| adapter | quirk | handling |
| --- | --- | --- |
| debugpy | answers `launch` only after `configurationDone` | the `initialized` event opens configuration; `launch` may be in flight (§4.4) |
| debugpy | adapter stderr is redirected to `/dev/null` in stdio mode (`__main__.py` opens devnull for stderr when `--port` is absent) | do not depend on debugpy stderr in stdio mode; failure comes from the protocol or the exit code |
| debugpy | Python's `sys.settrace` and threads mean `threads` can be large | variables/stack caps and thread list truncation with `truncated` |
| lldb-dap | `console: integratedTerminal` → reverse `runInTerminal`; `console`/`stdio` keys are lldb-dap specific | honoured via `runInTerminal`; the UI defaults `internalConsole` (parity with the old product) |
| lldb-dap | `sourceMap`/`sourcePath` remapping changes frame paths | frames are mapped back to workspace paths; a frame outside the root is displayed with the adapter's absolute path and *not* opened (old rule) |
| lldb-dap | has a `start-debugging` custom command (reverse `startDebugging`) | refused (§4.9) |
| lldb-dap | server mode reuses a process across sessions (symbol cache) — the LLDB extension's setting, not a raw flag contract | B4 uses stdio one-process-per-session; server mode is a future perf option |
| codelldb | `terminal` defaults to `integrated` → `runInTerminal`; its `stdio`/`envFile`/`cargo` keys are its own | `runInTerminal` implemented; unknown keys pass through |
| codelldb | bundles its own LLDB and Python; macOS may need the debugging entitlement (its binaries' signing is not verifiable here) | if launch/attach is denied on macOS, the UI shows an actionable hint (codesign with `com.apple.security.cs.debugger`/`get-task-allow` or run as root) rather than a raw "attach failed" §8.2 |
| dlv | TCP only; `--only-same-user`; prints the listen line | listen-line handshake (§4.3); a different-user connection is impossible by design |
| dlv | `substitutePath`, `showGlobalVariables`/`showRegisters` are launch args that change scopes | passed through; the panel renders whatever scopes arrive |
| netcoredbg | `--interpreter=vscode`; attach uses `processId`; launch uses `program` (dll) + `args` | adapter-specific keys passed through; attach mapping by request type |

---

## 6. Contract and engine integration

### 6.0 The revision number is a finding, not a detail

`contract/v1/VERSION` says **9** (B2), and the B2 changelog is revision 9. The B3 research record
claims its additions are "revision 9" in three places — **that is stale**, and the uncommitted B3
model code labels its own additions "schema revision 10" (`crates/model/src/event.rs` comments for
`JobPhase`…`StageChanged`). So:

- B3 cannot land at 9; its landing must be **10** (its record needs a one-line correction).
- B4's wire additions take **the next free revision at the moment B4 lands: 11 if B3 lands first,
  else 10.** The record names it `N+1` and the contract test is the authority; the two phase records
  must not both claim the same number.

### 6.1 Routes (additive, typed)

```
GET  /v1/dap/adapters                     -> DapAdaptersResponse { adapters: [DapAdapterInfo], probed_at }
GET  /v1/dap/config                       -> DapConfigResponse { launch_configs, last, watches, adapter_overrides }
PUT  /v1/dap/config                       -> DapConfigResponse               # atomic write; validated; Tier-0
POST /v1/dap/sessions                     -> DapCreateRequest { workspace, adapter, request, config, breakpoints? }
                                            -> DapSessionView (201)
GET  /v1/dap/sessions                     -> DapSessionsResponse { sessions: [DapSessionView] }
GET  /v1/dap/sessions/{id}                -> DapSessionView
DELETE /v1/dap/sessions/{id}              -> 202 { state: "disconnecting" }
POST /v1/dap/sessions/{id}/breakpoints    -> DapBreakpointsRequest { path, breakpoints, source_sha256? }
                                            -> DapBreakpointsResponse { breakpoints }
GET  /v1/dap/sessions/{id}/threads        -> DapThreadsResponse
GET  /v1/dap/sessions/{id}/stack          ?thread=&start=&levels=   -> DapStackResponse
GET  /v1/dap/sessions/{id}/scopes         ?frame=                  -> DapScopesResponse
GET  /v1/dap/sessions/{id}/variables      ?reference=&filter=&start=&count= -> DapVariablesResponse
POST /v1/dap/sessions/{id}/evaluate       -> DapEvaluateRequest { expression, frame?, context }
                                            -> DapEvaluateResponse { value, type?, variables_reference }
POST /v1/dap/sessions/{id}/step           -> DapStepRequest { kind: continue|next|step_in|step_out|pause, thread? }
POST /v1/dap/sessions/{id}/restart        -> DapSessionView
POST /v1/dap/sessions/{id}/source         -> DapSourceRequest { source_reference } -> DapSourceResponse (bounded)
```

All under the existing guard stack (token/contract header/CSRF/body limits/deadline); only the engine
speaks to the adapter; the shell never sees an adapter pid or socket.

### 6.2 Events (closed `EventType` gains 8)

| event | payload | when |
| --- | --- | --- |
| `dap.stopped` | `{session, reason, description?, thread, all_threads_stopped, location?, generation}` | adapter `stopped` |
| `dap.continued` | `{session, thread, all_threads_continued, generation}` | `continued` or our continue |
| `dap.output` | `{session, category, text (clipped), line?, column?}` | `output` (telemetry excluded) |
| `dap.exited` | `{session, exit_code?}` | `exited` |
| `dap.terminated` | `{session, forced, reason?}` | `terminated`/crash/our kill |
| `dap.breakpoints_changed` | `{session, path, breakpoints}` | `breakpoint`/adapter relocation |
| `dap.threads_changed` | `{session, threads}` | `thread`/`process`/after stop |
| `dap.terminal` | `{session, terminal_session, title, workspace}` | `runInTerminal` created a terminal |

The session view also carries state (`created/initializing/configuring/running/stopped/terminated/…`)
so a panel reload never needs to replay events. `EventFamily` gains a `Dap` variant (the closed family
enum next to the type enum in `crates/model/src/event.rs`); the dotted names above are the wire form
(`dap.stopped`), the engine's `types=` filter and the SSE ring accept them like `index.*`/`lsp.*`.

### 6.3 Error codes (closed vocabulary gains)

`dap_adapter_not_found` (404), `dap_adapter_failed` (502), `dap_adapter_not_ready` (502),
`dap_session_not_found` (404), `dap_session_limit` (429), `dap_request_failed` (502),
`dap_timeout` (504), `dap_launch_refused` (403), `dap_attach_denied` (403),
`dap_reverse_request_unsupported` (501), `dap_reverse_request_failed` (502),
`dap_config_invalid` (422). Each is a distinct client decision (show install hint, ask for trust,
offer admin/elevation, refresh the tree, disable an affordance).

### 6.4 Engine service and limits

`DapService` (one per engine): `sessions: Mutex<HashMap<DapSessionId, Session>>`,
`adapters: Detector`, `configs`, the terminal client handle. Rules:

- **1 session per workspace, 2 engine-wide** (settings); a third is `429 dap_session_limit`. The old
  product was one-at-a-time; allowing two is a small, honest step (e.g. a test run alongside), and the
  cap keeps the tree-kill surface bounded.
- a session is created only for a **trusted** workspace (§8.1); the check is the step-5 trust record,
  the same one LSP uses.
- no route can create a session from an agent/MCP call in B4: sessions are a user action from the
  shell. (If an MCP debug tool is ever wanted, it is a separate consent decision — B4 does not add it.)
- the engine owns adapter stdout/stderr capture (bounded), the protocol trace ring (per session, 1,000
  messages with bodies clipped), and the redaction pass (§8.3).
- session ids are `dap_<uuidv7>`; the adapter path is recorded in the session view (`adapter`, `path`,
  `version`) so the UI's "what is debugging my code" is answerable.

### 6.5 Shell commands and bindings

New Tauri commands (typed proxies, allowlist + `bindings.json` regen): `dap_adapters`, `dap_config`,
`dap_config_set`, `dap_session_create`, `dap_sessions`, `dap_session`, `dap_session_close`,
`dap_breakpoints`, `dap_threads`, `dap_stack`, `dap_scopes`, `dap_variables`, `dap_evaluate`,
`dap_step`, `dap_restart`, `dap_source`. That is 16 commands; each one is "validate → call engine →
map", no domain rules (the step-6 command rule). No command accepts a token, an adapter pid or a raw
DAP message; `dap_evaluate` accepts an expression string only.

---

## 7. UI: the Debug panel

### 7.1 Surfaces and the parity target

The parity capture `debug` (old `docs/img/ide-debug.png`) is the Debug **dock**: adapter picker,
toolbar, call stack, variables, watch, breakpoint list, console/output, status. B4 ports that surface
into the existing bottom dock (the shell already has `Terminal`, and the `panel-*` targets from
PARITY), plus the editor gutter and the status-bar segment. The UI never fabricates a session: with
no adapter installed the panel shows the adapter-missing state with the searched paths and the
install hint (old behaviour, and the old capture `gpui-debug-adapter-missing.png`).

### 7.2 Editor integration (CM6)

- **Breakpoint gutter**: a `gutter({ class: "cm-dap-breakpoints", markers: view => view.state.field(breakpointMarkers), domEventHandlers: { mousedown } })`
  with a `StateField<RangeSet<GutterMarker>>` and a `GutterMarker` subclass whose `toDOM` paints the
  dot and whose `elementClass` carries the verified/unverified/disabled colour. The gutter container is
  `aria-hidden="true"` by design in `@codemirror/view` (verified in the source), so it is **not** the
  accessible control: `F9` is the keyboard path and the breakpoint table is the assistive-technology
  path; a toggle also dispatches `EditorView.announce` with "breakpoint set at line N" /
  "removed", which is the same pattern step 7 uses for the editor.
- **Stopped line**: a `Decoration.line({ class: "cm-dap-stopped" })` in a decoration field keyed to
  the stop generation, visually stronger than the active-line tint, removed on `continued`; the view
  scrolls the frame into view (`EditorView.scrollIntoView(pos, { y: "center" })`) only when the reveal
  is requested by a frame click or a stop with `preserveFocusHint !== true`.
- **Frame reveal**: a frame click opens the file at the line through the existing `document_open`
  path (parity: only inside a Files root; a source outside the root is shown read-only with the
  adapter's path and a note, never guessed).
- The editor's diagnostics/breakpoint state is engine-owned: the shell's view-model mirrors the
  breakpoint set from `dap.breakpoints_changed` and the per-file response, not a local mutation.

### 7.3 Panel structure

| region | content | widgets |
| --- | --- | --- |
| toolbar | state chip (`initializing/running/stopped/terminated/failed`), adapter select (+ ⚠ missing), launch-config select + JSON edit, Start/Continue/Pause/Step Over/In/Out/Restart/Stop, thread select | RAC `Toolbar`, `Select`, `Dialog` (JSON editor), `Button`, `Disclosure` |
| call stack | frames `name · file:line`, selected frame, keyboard navigation | RAC `Tree` or `ListBox` (single selection; the old list is not a tree) + `@tanstack/react-virtual` |
| variables | scopes as expandable sections (Locals/Watch/Registers/whatever the adapter names), nested variable rows with lazy expand + "load more" | RAC `Tree` (`expandedKeys`, `onExpandedChange`, `TreeItemContent` — the RAC 1.22 contract recorded in `components/__tests__/rac.tree.test.tsx`), virtualization |
| watch | editable expression list with per-row result/error | RAC `TextField`, `Button`, `ListBox` |
| breakpoints table | file, line, state, condition, hit condition, log message, remove, click-to-open | RAC `Table` with header rows and `rowAction` open |
| console | REPL input + transcript (`expression → value : type`, adapter errors, console output), history | `TextField`, `Button`, `role="log"`/`aria-live="polite"` region |
| output | stdout/stderr/telemetry view (bounded), clear/copy | `pre`/list with a live region |
| footer/status | inline error/hint (`adapter missing · …`, `adapter did not answer …`, `attach denied: run codedon as administrator`), paused hint | text + `Button` |

The old dock's `Debug` tab placement is kept; the panel is also openable from the palette.

### 7.4 Accessibility

- Tree/table roles come from RAC (the tree renders `treegrid` — recorded tripwire test), rows have
  `textValue`s, the adapters' own scope names are the labels, and empty states are text, not an
  unlabelled spinner.
- Gutters are `aria-hidden`: breakpoints are fully operable from the panel table and `F9`; the
  `announce` call covers screen-reader feedback for the keyboard toggle. A pixel capture cannot assert
  this, so the e2e asserts the breakpoint table row and the editor's aria snapshot, plus the model.
- Live output uses `role="log"` with `aria-live="polite"` and a bounded insertion rate (a debugger can
  produce thousands of lines); "important" output is also announced once.
- Focus: the REPL keeps focus after submit; a stop does **not** steal focus (`preserveFocusHint` is
  honoured; the status/first frame updates instead), which is the difference between "debugging" and
  "the editor keeps jumping".
- All actions have a command-palette command and a rebindable chord (`F5`, `Shift+F5`, `F9`, `F10`,
  `F11`, `Shift+F11`, `Ctrl+Shift+D`), as in the old product.

### 7.5 View models and state rules

Pure TS view-models (framework-free, in `src/lib/model/dap/`, following the step-6/7 layout):
`session.ts` (state machine + verb gating), `breakpoints.ts` (keying, verified/unverified labels,
stale-by-digest), `stack.ts` (thread/frame selection and reveal target), `variables.ts` (scope/variable
row flattening, expansion, paging merge with generation fence), `watch.ts`, `console.ts` (transcript
rows, history), `output.ts` (category filtering, ANSI stripping), `adapters.ts` (install-hint text).
Rules: no local state merging (events + GET are truth), a new stop bumps a generation and every stale
row is cleared/refetched, and an adapter error is an inline message attached to the request's origin
(frame/scopes/watch/console), never a global banner unless the session failed.

### 7.6 Tests

- **Vitest** (view models): state machine/verb gating, breakpoint state/digest staleness, variable
  tree flatten + generation invalidation + paging merge, watch errors, console history, ANSI stripper,
  adapter-missing text, thread selection. Component tests with `@testing-library/react` for the panel
  (keyboard toggles, table rows, tree expansion) and the RAC tree tripwire.
- **Playwright** (`apps/codedon/e2e/debug.spec.ts`): the real shell build, the **real engine**, and a
  **real `codedon-fake-dap` process** (engine test hook, like `CODEDON_TEST_LSP_SERVER`), a full
  session (start → breakpoint → stopped → stack/vars/watch → evaluate → step → continue → exit),
  the adapter-missing state, a crash-mid-launch state, `runInTerminal` creating a visible terminal
  tab, and the parity capture; aria snapshots + axe zero on the panel; Chromium + WebKit.
- **Rust**: session machine, transport (stdio/TCP), breakpoints, paging, evaluate, output mapping,
  reverse requests, tree-kill, redaction; `codedon-fake-dap` both transports and its mode matrix.

---

## 8. Security and platform permissions

### 8.1 Debugging is arbitrary code execution — the trust gate

Everything the old product did was "run a program as the user, unsandboxed, with the user's full
environment". B4 keeps the product honest and adds the boundaries the new architecture already has:

- **Trusted workspace only.** A session requires the step-5 trust record; an untrusted workspace gets
  `dap_launch_refused` (403) with the trust prompt path. (The old product had no trust concept.)
- **Explicit action per session.** No code path starts a session from a file open, a test discovery, an
  event or an agent. The first session in a workspace shows a one-time confirmation that names the
  adapter and the program ("this runs code from this workspace with your privileges").
- **Scrubbed environment** (the step-8 rule, reused): the adapter gets the `ENV_ALLOWLIST` plus the
  session's own `env`; never the engine token, never `CODEDON_*`. The debuggee inherits the adapter's
  environment (adapter behaviour) — the user's `env` in the launch config is the way to add variables.
- **cwd** is the workspace root (or a directory inside it); a config with a cwd outside the workspace
  is refused (`dap_config_invalid`) unless the user explicitly unlocks it in settings (B4: refused).
- **Bounded capture**: adapter stdout/stderr and the protocol trace are capped and redacted (§8.3).

### 8.2 Attach: the privilege matrix (Windows / macOS)

`attach` is a new capability (old D1) and the one place B4 widens the privilege boundary. Design:
**typed pid only** (the user types or pastes a pid; there is no process-browser surface), an explicit
confirmation naming the pid and executable path (read via the OS where possible), and the platform
denial mapped to an actionable error.

| platform | what the OS requires | what B4 does | honest error |
| --- | --- | --- | --- |
| Windows | `SeDebugPrivilege` to open a process the user does not own ("Debug programs" user right; Administrators hold it by default, and the token must **enable** it) [VERIFIED Microsoft Learn]; a non-elevated IDE cannot attach to an elevated target | attach as the user; map `OpenProcess`-class denial to `dap_attach_denied` with "run codedon as administrator (or debug a process you own)"; never auto-elevate | "attach denied — the target runs with higher privileges" |
| macOS | `task_for_pid` is gated by `taskgated`: a debugger needs the **`com.apple.security.cs.debugger`** entitlement (or root), and the target needs `get-task-allow`; SIP protects system binaries. Apple's debugging-tool entitlement docs say a debugger cannot get the task port of a process without get-task-allow and that SIP-protected processes are refused [VERIFIED Apple docs]; the Python docs state that attaching "typically requires elevated privileges … sudo or running as root" and that macOS may block debugging even for owned processes [VERIFIED Python 3.15 howto] | detect and report: if the adapter fails with a task-port denial, `dap_attach_denied` with the entitlement/root explanation + the ad-hoc codesign recipe (`codesign --sign - --entitlements get-task-allow.plist`) for the user's own target; never ask for the user's password | "macOS denied the debugger the task port — the target is not signed with get-task-allow and codedon is not running as root" |
| both | the adapter itself is the thing that attaches | no engine-side ptrace/`OpenProcess`; the engine only spawns the user's chosen adapter | — |

Note the consequence for launch mode on macOS: launching (not attaching) usually works because the
debugger starts the process (the lldb-server/debugserver path is signed with the entitlement when it
comes from Xcode CLT); codelldb's bundled LLDB may not be — that is a user-visible, actionable state
(§5.4), not a silent failure.

### 8.3 argv/env redaction

- The adapter's argv is recorded in the session view and the protocol trace **without values of
  environment-shaped arguments**: an argv element matching `^[A-Za-z_][A-Za-z0-9_]*=` is logged as
  `NAME=<redacted>`; a launch config's `env` is logged by key count, never by value (the old
  product leaked env values into the transcript and the console; the new rule is the step-10 log
  policy).
- The `evaluate` expression is user text and is echoed in the console transcript (that is the point);
  it is not written to the engine log.
- The protocol trace records commands, seqs, durations and result sizes; a response body is clipped to
  2 KiB and a variable **value** is not persisted in the trace (names and types are).
- The engine's existing secret classifier is applied on top: a launch config that lives in the data dir
  is engine state (not scanned), but a program path/env value that matches a secret shape is redacted
  in errors.

### 8.4 `runInTerminal` is adapter-initiated execution

The adapter asks the client to run a command. That is legitimate DAP, but it is the one channel where
the adapter (which the user chose) can make codedon spawn something:
- argv only (never a shell; the terminald argv form), no `argsCanBeInterpretedByShell`,
- `cwd` inside the trusted workspace, capped terminal count (2/session), every creation logged as
  `dap.terminal` with the argv (redacted keys only) and visible as a normal terminal tab,
- the terminal is a normal user PTY with the user's privileges — the same boundary as the Terminal
  panel, stated in the confirmation text.

### 8.5 The sandbox stance

B4 makes **no sandbox claim**. The adapter and the debuggee run as the user. What B4 does claim, and
tests: trust-gated creation, explicit launch, scrubbed adapter env, loopback-only TCP, bounded and
redacted captures, typed denials, tree-kill, and no process browser. A future `codedon-platform`
tier (AppContainer/`sandbox-exec`) is step-12 work, and a debug adapter is uniquely hostile to it
(it must ptrace/`task_for_pid` a process), so B4 should not pretend otherwise.

---

## 9. Testing strategy

### 9.1 `codedon-fake-dap` — the protocol double

A workspace member binary (`crates/dap/src/bin/codedon-fake-dap.rs`, like `codedon-fake-lsp`), first
party, speaking the real DAP wire over real pipes, with modes selected by argv/env:

| mode | behaviour | gates |
| --- | --- | --- |
| `--mode=stdio` / `--mode=tcp` | both transports; TCP listens on `127.0.0.1:0` and prints its port, or accepts a `--port` | G-B4-4 |
| `--mode=normal` | full session: initialize/capabilities, initialized, launch (answers after configurationDone, like debugpy), breakpoints verified/unverified, stopped with a thread/frame/scope/variable tree, evaluate, output, breakpoints relocation, continue, exited/terminated | G-B4-3/5/6/7/8/16 |
| `--mode=paging` | a container with 1,000 children and a 100 KiB string (paging + truncation) | G-B4-6 |
| `--mode=crash-after=initialize\|launch\|stopped` | adapter exits; the session must classify a crash, never a paused state | G-B4-3 |
| `--mode=slow=ms` | latency harness for the engine-side p95 budget | G-B4-20 |
| `--mode=run-in-terminal` | sends a reverse `runInTerminal` (argv with spaces/quotes/`$`) and asserts the argv arrives verbatim, then a second one `argsCanBeInterpretedByShell:true` which must be refused | G-B4-9 |
| `--mode=start-debugging` | sends a reverse `startDebugging` and expects the typed refusal | G-B4-10 |
| `--mode=vendor-fields` | adds unknown fields to every message (must be preserved/ignored, not fatal) | G-B4-2 |
| `--mode=big-frame` | sends a frame over 32 MiB and a bad `Content-Length` (must be killed + typed failure) | G-B4-1 |
| `--mode=seq-reuse` | reuses a `seq`/answers twice (stale-response handling) | G-B4-1 |

The fake is spawned by the engine in tests through `CODEDON_TEST_DAP_ADAPTER` / `CODEDON_TEST_DAP_ARGS`
(the same test-hook rule as `CODEDON_TEST_LSP_SERVER`: never used by the product, named in the
evidence record), so Playwright drives the **real** engine + real fake process, not a mocked channel.

### 9.2 Protocol goldens and schema conformance

- Framing goldens (reused from step 8, plus DAP specifics): two messages in one read, a message split
  at every byte, a header with extra fields, missing/invalid/oversized `Content-Length` (killed), and a
  JSON body with unknown fields.
- Envelope goldens: request/response/event byte-stable shapes, `request_seq` correlation, a response
  for an unknown request_seq is counted stale (never matched), an adapter request is answered with our
  seq + its request_seq.
- `shapes.json` conformance (§4.1): every fixture validates; `types.rs` and `shapes.json` cannot drift.
- The opt-in `CODEDON_DAP_SCHEMA` job validates the same fixtures against the official schema with the
  first-party validator; failure reports the definition path.

### 9.3 Real adapters (opt-in, report reasons)

One `#[ignore]`d job (the step-10 rule) that, per adapter present on the machine, runs:
debugpy (Python program: breakpoint → stopped → stack/scopes/locals → evaluate → continue → exit 0),
lldb-dap (a Rust binary), dlv (a Go program), netcoredbg (.NET program). Each records the adapter
version, the transport, the message count, the elapsed time and the outcome, and **fails for
"not installed" only as a reported skip, never as a silent pass**. The macOS job runs lldb-dap and
debugpy at minimum and records the attach-denial wording when it occurs.

### 9.4 CI matrix and determinism

- `windows-2025` **and** `macos-14`, no `continue-on-error` (architecture R1/V5): Rust unit/integration,
  fake-DAP suite, Vitest, Playwright (Chromium+WebKit), axe.
- The fake suite runs **20 consecutive times with zero flakes** (the step-8/10 determinism rule).
- `cargo deny` / DAG gate / THIRD_PARTY: no new crates; the DAP schema is not vendored so the licence
  graph is unchanged; the new crate's row is added to `crates/README.md` and the DAG table
  (`engine → dap`, `dap → {model, core, document, lsp}` — the lsp edge is for framing/detect/transport
  reuse and is a recorded deviation from step-8's edge list, §13).
- The real-adapter job is scheduled, not per-PR.

### 9.5 Performance budgets (stored baselines, step-8 V8 style)

- Engine-side DAP request p95 with a 0-delay fake: **≤ 1.5 ms** (the step-8 LSP number; DAP is the
  same async shape).
- Stop → variables painted, with the fake: **≤ 150 ms p95** in the Playwright harness; breakpoint
  toggle → `setBreakpoints` round-trip ≤ 50 ms.
- No session event frame exceeds the SSE 64 KiB cap; a 1,000-child container pages without a single
  frame over the cap (the engine splits with an explicit `more`).
- Output flood: 10,000 lines/s bounded at 4,000 retained lines, memory flat over 60 s.

---

## 10. The chosen stack, stated once

**`codedon-dap` is a first-party DAP client in the engine**: the `Content-Length` frame layer from
`codedon-lsp::jsonrpc` plus a DAP envelope/types written against a pinned 1.71.x snapshot and verified
by a first-party shape contract; `Transport::{Stdio, Tcp}` where TCP is loopback-only and the listen
line is the handshake for `dlv`; the step-8 process guard for spawn/tree-kill and the step-8 detection
helpers with a new five-adapter registry (debugpy, lldb-dap, codelldb, dlv, netcoredbg — detected,
never bundled); a session machine with enforced handshake order, per-request deadlines and a
stop-generation fence; per-file breakpoints with adapter verification and stale-by-digest marking;
paged threads/stack/scopes/variables with explicit truncation; evaluate/watch/REPL and category-mapped
output with ANSI stripped; `runInTerminal` implemented through the step-9 terminal daemon via a new
additive `argv` form on the terminald protocol, `startDebugging` refused with a typed error; a
`Debug` bottom-dock tab with a CM6 breakpoint gutter, an accessible RAC tree/table/console, and F5 /
Shift+F5 / F9 / F10 / F11 / Shift+F11 / Ctrl+Shift+D; all of it behind the trust gate, with a scrubbed
adapter environment, argv/env redaction and typed attach denials on Windows and macOS; on the wire, an
additive contract revision (the next free number: **11 if B3 lands first**) with 16 routes, 8 events
and 12 error codes; tested by a real fake DAP over both transports, schema-shape goldens, real-engine
Playwright parity captures and an opt-in real-adapter job. **No new Rust or npm dependency is added by
B4.** Falsifiers: if the used surface outgrows ~60 messages take `emmy_dap_types` for types only; if
the reused lsp guard/framing cannot carry DAP without changing lsp behaviour, extract a small shared
crate rather than fork.

---

## 11. Risks (each with a falsifier)

| # | risk | likelihood | impact | mitigation | falsifier |
| --- | --- | --- | --- | --- | --- |
| R-B4-1 | **Adapter variance defeats the fake** (debugpy's launch-after-configurationDone, codelldb's terminal default, dlv's TCP line, netcoredbg's keys) | high | high | per-adapter quirks table §5.4; the fake reproduces debugpy's ordering; opt-in real job per adapter | the fake passes and any real adapter fails its opt-in transcript |
| R-B4-2 | **Hand-rolled types miss a required field** and a strict adapter rejects the message | medium | high | `shapes.json` + fixtures + opt-in real-schema validation; unknown-field tolerance | a real adapter answers `success:false` for a message our conformance test accepted |
| R-B4-3 | **dlv listen-line parsing breaks** on a log-format change | medium | medium | bounded parse + explicit-port fallback + typed error with the captured stdout | dlv upgrade changes the line and B4 cannot connect |
| R-B4-4 | **The terminald protocol change breaks the step-9 gate** (survive proof, reattach, transcript) | medium | high | additive optional field + minor 3→4 with the `exec-argv-v1` feature word and negotiated gate; `argv` wins over `command`; rerun the 47-check survive proof in G-B4-9b | any step-9 survive/reattach check regresses, or an old-daemon client silently mis-spawns |
| R-B4-5 | **macOS attach is blocked** for derived/third-party targets | high | medium (half the market) | typed `dap_attach_denied` with the entitlement/root explanation; launch mode documented; macOS CI job | a user cannot attach to a target that VS Code can attach to |
| R-B4-6 | **Windows attach to elevated targets fails** with a cryptic error | high | medium | map the denial, name "run as administrator", never auto-elevate | a raw OS error string reaches the panel |
| R-B4-7 | **Variables/stack metadata explodes** past the SSE frame cap or the UI | medium | medium | paging, 64 KiB string cap, engine frame split with `more`, generation fence | a single response frame exceeds 64 KiB or the panel freezes on a 10k-element container |
| R-B4-8 | **The trust gate / workspace boundary is bypassed by a second spawn or a path escape** (an adapter asked to run a shell, a config with cwd outside the root) | low | critical | argv-only terminal form, cwd validation, typed refusals, audit events | any `runInTerminal` shell execution or outside-root cwd in the trace |
| R-B4-9 | **UI a11y regression in the trees/tables** (RAC treegrid, aria-hidden gutters) | medium | medium | the RAC tripwire test, aria snapshots + axe, breakpoint table as the AT path | axe failures or a missing accessible name in the snapshot |
| R-B4-10 | **Adapter/debuggee orphans** after an engine crash | low | high (process leak) | Job Object kill-on-close / process group; a test kills the engine mid-session and checks the tree | a live adapter or debuggee after engine exit |
| R-B4-11 | **Contract revision collision with B3** (two records claim the same number) | high | low (process) | §6.0: B3 = 10, B4 = next free at landing; the contract test is the authority | two changelog sections with the same number, or B4 re-blessing over B3 |
| R-B4-12 | **Attach widens the privilege boundary** into a process browser | low | high | typed pid only, confirmation naming the pid/path, no enumeration surface | a UI listing processes and attaching by click |
| R-B4-13 | **codelldb VSIX scraping is brittle** and the real binary's stdio flag is unverified | medium | medium | user-configured path first; the extension-dir probe is best-effort; opt-in job verifies `--stdio`; TCP override | a codelldb install that detection cannot start |

---

## 12. B4 gates (each testable, in the repository's gate style)

All on Windows 11 and macOS 15+, numbers recorded under `docs/evidence/b4/`.

| # | gate | threshold / evidence | new |
| --- | --- | --- | --- |
| G-B4-1 | **Framing + envelope** | DAP frames: two-in-one-read, byte-at-a-time, extra headers, missing/invalid/oversized `Content-Length` → typed failure + kill; request/response/event byte goldens; `request_seq` correlation; unknown request_seq counted stale; 32 MiB cap enforced before body read | new |
| G-B4-2 | **Schema shape conformance** | every fixture validates against `contract/dap/shapes.json`; `types.rs` ↔ shapes cannot drift; unknown vendor fields preserved/ignored (fake mode); `meta` carries spec 1.71 + schema SHA-256 + 192 definitions; opt-in full-schema job passes for all fixtures | new |
| G-B4-3 | **Session machine** | handshake order enforced (`initialize`→`initialized`→breakpoints→`configurationDone`); debugpy ordering (launch answered after configurationDone) works; crash after initialize/launch/stopped classified as a crash with code + stderr tail; 5 s/30 s deadlines surfaced as `dap_timeout`; duplicate `terminated` ignored | new |
| G-B4-4 | **stdio and TCP transports** | fake on both; TCP binds loopback only (a test asserts the address is loopback; no `0.0.0.0`); dlv listen-line handshake with a fake that prints the line; fallback explicit port; adapters past 10 s readiness killed | new |
| G-B4-5 | **Breakpoints** | set/verify/unverify/relocate/remove per file; digest recorded and staleness surfaced; conditions/hit/log sent and shown; events applied by adapter id; persistence across an engine restart; `F9`/gutter/model agree | new |
| G-B4-6 | **Stack/scopes/variables paging** | waterfall caps (20 frames, 100/page, 200 hard); 1,000-child container pages to the end; 100 KiB string truncated at 64 KiB with the flag; stale reference after continue → typed refresh; no frame over 64 KiB | new |
| G-B4-7 | **Evaluate/watch/REPL** | contexts watch/repl; frame selection honoured; adapter error shown per row; REPL history and transcript; nothing evaluated by the engine; `evaluate` during `running` typed refusal | new |
| G-B4-8 | **Output mapping** | telemetry never in the console; stdout/stderr/console mapped; `important` notice; ANSI stripped with a fake that sends SGR; bounded 4,000 lines remembered; partial final line flushed | new |
| G-B4-9 | **runInTerminal** | argv with spaces/quotes/`$` arrives **verbatim** (fake asserts); `argsCanBeInterpretedByShell:true` refused; env null → removed; cwd outside root refused; returns a real pid; a visible terminal tab; the step-9 survive proof re-run after the terminald minor bump | new |
| G-B4-10 | **startDebugging refusal** | reverse request answered `success:false` + `dap_reverse_request_unsupported` event; `supportsStartDebuggingRequest:false` in `initialize`; the session continues | new |
| G-B4-11 | **Termination** | disconnect→terminate→tree-kill; a grandchild marker file is never written (the step-8 kill test); forced flag on timeout; engine shutdown ends every session; no orphan after an engine kill | new |
| G-B4-12 | **Attach** | typed pid launch config works against a fake; missing/unknown pid → typed error; Windows/macOS denial wording tested from recorded OS errors; no process-browser surface (grep + route list) | new |
| G-B4-13 | **Security** | untrusted workspace refused (403); no session without an explicit user action (route is UI-only, no MCP tool); adapter environment contains no `CODEDON_*`/token (child assertion); argv env values redacted in the trace; first-session confirmation text asserted | new |
| G-B4-14 | **Contract** | next revision blessed: 16 routes, 8 event types, 12 error codes, goldens + bindings check + contract gate green; changelog section; no revision collision with B3 | new |
| G-B4-15 | **Adapter detection** | 5 registry rows probed on both OSes with fake installs under a temp PATH; 3 s timeout, 60 s cache (second probe = counter no-op); `.cmd` shim resolution; missing → install hint + searched paths; codelldb extension-dir probe; netcoredbg probe | new |
| G-B4-16 | **UI view models + panel** | state machine/verb gating, breakpoint labels/staleness, variable flatten/generation/paging, watch/console/adapters text; component tests for keyboard toggles, tree expansion, table rows, RAC tree tripwire | new |
| G-B4-17 | **Parity capture** | Playwright `debug` capture (Chromium+WebKit) through the real engine + real fake DAP; aria snapshot + axe zero; asserts: adapter row, breakpoints table, stack frames, locals, watch result, console output, status segment, stopped line class | new |
| G-B4-18 | **Opt-in real adapters** | one `#[ignore]`d job per adapter present (debugpy, lldb-dap, dlv, netcoredbg) records version/transport/transcript/outcome; "not installed" is a reported skip; macOS job records lldb-dap + debugpy; the old product's Python proof is reproduced on the new stack | new |
| G-B4-19 | **Determinism + hygiene** | fake suite 20 consecutive runs zero flakes; `windows-2025` + `macos-14` required, no `continue-on-error`; `cargo deny` + DAG + THIRD_PARTY green; no new crates; clippy `-D warnings`; no `unsafe` added | new |
| G-B4-20 | **Performance** | engine-side DAP request p95 ≤ 1.5 ms (0-delay fake); stop→variables painted p95 ≤ 150 ms (Playwright); breakpoint toggle round-trip ≤ 50 ms; 10k-line output flood bounded; numbers stored in the baseline JSON | new |

**What B4 deliberately does not prove:** that any particular adapter works on a machine where it is
not installed (the opt-in job reports); macOS codelldb attach (recorded as unverifiable here);
multi-session hierarchical debugging; memory ceilings of the webview; sandbox containment (not
claimed).

---

## 13. Proposed edits to the governing documents (proposed, **not applied**)

- `docs/PARITY.md`: replace the B4 row with the landed criteria — "DAP client + 5 detected adapters +
  Debug dock parity capture asserted; breakpoints/stack/scopes/variables/evaluate/console/output;
  `runInTerminal`; typed-pid attach with Windows/macOS denial mapping; no bundled adapter; gates
  G-B4-1…20".
  Note in "What is explicitly not being carried over": the old product's in-process DAP client is
  replaced by the engine-owned client (a capability move, not a cut).
- [`../rebuild-core-architecture.md`](../rebuild-core-architecture.md) §4.1 E6: add the verified
  transport matrix (stdio for debugpy/lldb-dap/codelldb/netcoredbg; TCP for dlv), the DAP envelope
  (not JSON-RPC), the pinned schema snapshot + hash, the `runInTerminal` terminald argv addition, and
  the `startDebugging` refusal with its trigger. §3.1/§3.2: add `codedon-dap →
  {model, core, document, lsp}` with the reuse reason (framing/detect/transport) — a recorded deviation
  from step-8's edge list; add `codedond → codedon-dap`. §8.1/§8.2: record the debug session's storage
  (`debug.json`) and its trust gate. §10 V8: add the four B4 budgets. §12.1: no new crates; record the
  schema asset policy (reference + hash, not vendored). §14: insert **Phase B4** with G-B4-1…20 and note
  B3/B4 revision ordering.
- [`../DECISIONS.md`](../DECISIONS.md): a component decision entry "Phase B4 (debugger)" with the four
  adoptions: framing-with-own-envelope, stdio-default/TCP-where-required, terminald argv `runInTerminal`
  + `startDebugging` refusal, schema-shape conformance without vendoring the schema.
- `contract/v1/CHANGELOG.md`: the next revision section (routes/events/codes above) once landed; not
  written now. **B3's record needs the revision-9→10 correction** (§6.0).
- `crates/README.md`: a `dap/` row (`codedon-dap` depends on model/core/document/lsp; responsibility:
  DAP session machine, adapter registry, launch configs, reverse requests).
- `docs/research/step-8-index-lsp-dap.md`: a historical record; its §5 transport line for `dlv`
  ("stdio default") is corrected by §4.3 here rather than edited into it (the record's own convention
  is that later records discharge its unknowns).

---

## 14. Unverified and open items (each names where it is discharged)

| # | item | why it is open | discharged by |
| --- | --- | --- | --- |
| 1 | **codelldb's raw adapter CLI transport** (`--stdio` vs `--port`) | the MANUAL documents launch configs, not the adapter process flags; the old product used `--stdio` [PAIR] but never live-verified it | G-B4-18 opt-in job with an installed codelldb (`--version`, then a session); the TCP override is the fallback |
| 2 | **macOS attach/launch reality for each adapter** (task ports, entitlements, debugserver) | no Mac in this pass; Apple/Python docs establish the rules but not the observed behaviour of these five adapters | G-B4-18 macOS job; the recorded denial wording is the input to §8.2's text |
| 3 | **debugpy full session over stdio** | the adapter source clearly supports stdio (`clients.Client("stdio")`), and the old product live-proved the TCP route; stdio was not run here | G-B4-18 debugpy job; if stdio has a defect, switch the default to TCP + endpoint file (the old measured route) and keep stdio as the override |
| 4 | **dlv's listen-line text across versions** | docs show the line for 1.27.x; a future change is possible | G-B4-4 fake + G-B4-18 dlv job; explicit-port fallback |
| 5 | **The DAP schema snapshot vs changelog drift** (the 1.71 `debugConsoleMode`/`outputPresentation` naming) | the gh-pages schema downloaded today does not contain `debugConsoleMode` although the changelog lists it for 1.71 | G-B4-2: we write no 1.71-only field unless it exists in the snapshot; unknown fields are tolerated; the opt-in schema test catches the next bump |
| 6 | **The terminald `argv` minor bump's exact wire shape** | step-9 froze the major at 67 and currently advertises minor 3 (five feature words); the additive shape (`argv`, `exec-argv-v1` → minor 4) is decided here, not implemented | G-B4-9 + the step-9 survive proof rerun |
| 7 | **Whether RAC `Tree` virtualization is needed for a 1,000-variable container** | unmeasured; the tree may be fine with a "load more" page | G-B4-6/G-B4-16; add `@tanstack/react-virtual` to the tree if a 1,000-row component test exceeds a frame budget (dependency already present) |
| 8 | **Engine-side DAP request p95 with a real adapter** | only the fake budget is specified; a real adapter's latency is the adapter's | G-B4-18 records real p50/p95 per adapter; the step-8 real-server precedent |
| 9 | **The first contract revision after B3** | depends on B3's landing order | G-B4-14; §6.0 names both cases |
| 10 | **`source` request rendering for `sourceReference` sources** | the fake can produce one; the read-only viewer is a small surface that may need its own a11y pass | G-B4-14 (bounded fetch) + G-B4-17 (viewer snapshot); B4b if it grows |
| 11 | **A `codeLLDB`/LLDB licence row for the UI's third-party view** | adapters are detected, not shipped; the row is informational | the registry metadata + the existing "third-party components" view text in B4's UI |

---

## 15. Sources

Primary (fetched/read 2026-12-02):

- Debug Adapter Protocol: <https://microsoft.github.io/debug-adapter-protocol/> —
  `changelog.md` on `gh-pages` (current **1.71.x**, including the variables `start`/`count`
  clarification, `cancelArguments`/`breakpointLocationsArguments` requirements, `supportsANSIStyling`
  from 1.69, `debugConsoleMode` listed for 1.71); `debugAdapterProtocol.json` (192 definitions,
  SHA-256 `ff8ae4c6cfd588a050e9346c35fd104748a27ef4518d1c3268529ca6f8ff5818`, downloaded with
  `Invoke-WebRequest`); `License.txt` (documentation CC-BY-3.0-US, code MIT) and `License-code.txt`
  (MIT, © Microsoft).
- `@vscode/debugprotocol` npm metadata `latest` = **1.68.0** (MIT).
- crates.io API: `dap` 0.4.1-alpha1 (2023-09-19, 128,540 recent downloads), `dap-types` 0.0.1
  (2024-05-22, 373 recent, 2,353 lines, DAP 1.65), `emmy_dap_types` 0.2.0 (2025-11-18, 53,955 recent,
  2,503 lines, DAP 1.62, MIT).
- LLVM: `llvmorg-23.1.7` release (published 2026-12-02, contains `lldb-dap`); LLVM `lldb-dap` README
  (launch/attach keys, `console` from 21.0, `stdio` from 22.0, server mode, `lldb-dap start-debugging`
  reverse request, Debug Console modes).
- CodeLLDB: v1.12.3 release (2026-08-23; asset sizes quoted), `MANUAL.md` (launch/attach keys, `envFile`,
  `stdio`, `terminal` default `integrated`, `breakpointMode`, `cargo`, console modes, OS attach
  restrictions, bundled LLDB).
- debugpy: PyPI `debugpy` 1.8.22 metadata (MIT, `requires_python >=3.10`); `src/debugpy/adapter/__main__.py`
  (stdio when `--port` is absent; `DEBUGPY_ADAPTER_ENDPOINTS` endpoint file; `--host/--port` server mode).
- Delve: v1.27.2 release + CHANGELOG; `Documentation/api/dap` ("DAP server listening at: …"); 
  `service/dap/server.go` (TCP listener, `RunWithClient`, `sameuser.CanAccept`, capability set).
- NetCoreDbg: `3.2.0-1092` release (2026-06-25); README `--help` (`--interpreter=vscode`,
  `--server[=port]`) and `LICENSE`.
- Microsoft Learn, "Debug programs" (SeDebugPrivilege; Administrators' default) —
  <https://learn.microsoft.com/en-us/previous-versions/windows/it-pro/windows-server-2012-r2-and-2012/dn221969(v=ws.11)>.
- Apple: "Debugging tool entitlement" (`com.apple.security.cs.debugger`, macOS 10.7+, SIP/get-task-allow
  interaction, taskgated) — <https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.cs.debugger>;
  Python 3.15 "Remote debugging attachment protocol" (macOS requires elevated privileges; ad-hoc
  `get-task-allow` codesign recipe) — <https://docs.python.org/3/howto/remote_debugging.html>.
- CodeMirror `@codemirror/view` source `src/gutter.ts` (`GutterMarker`, `gutter()`,
  `gutterLineClass`, the gutters container's `aria-hidden="true"`), and the reference manual
  (`gutter`, `Decoration.line`, `EditorView.announce`, `scrollIntoView`).

Repository (read-only for the old repo):

- Old: `docs/debugger.md`; `desktop/gpui/src/dap.rs` (framing, correlator, capabilities, events,
  breakpoint store, variable tree, watches, session machine, startup sequence, launch detection,
  adapter discovery/overrides, endpoint file, transcript); `dap_client.rs` (transport, probes,
  tree-kill, `--dap-check`); `desktop/gpui/fixtures/dap/{fake_adapter.py,transcript.json}`;
  `docs/img/ide-debug.png`, `docs/img/gpui-debug*.png`.
- New: `docs/PARITY.md`; `docs/rebuild-core-architecture.md` §4.1 E6/§2.4/§3/§4.3/§8.2/§10/§12/§14;
  `docs/research/{step-6-ui-stack,step-7-editor-stack,step-8-index-lsp-dap,step-9-terminal-stack,
  step-10-agent-stack,phase-b3-jobs-sandbox}.md`; `crates/lsp/src/{jsonrpc,transport,detect,client}.rs`;
  `crates/terminal/src/client.rs`; `vendor/terminald/src/{protocol,session}.rs`;
  `crates/engine/src/{services,http/*}.rs`; `crates/model/src/event.rs`; `crates/core/src/event.rs`
  (`MAX_FRAME_BYTES`); `contract/v1/{VERSION,CHANGELOG.md}`; `apps/codedon/package.json`,
  `apps/codedon/src/**`, `apps/codedon/src-tauri/src/commands/**`, `apps/codedon/e2e/**`;
  `docs/scaffold-step8-evidence.md` §9 (the 8b hand-off this record discharges);
  `docs/scaffold-step9-evidence.md` (terminald protocol and survive proof).
