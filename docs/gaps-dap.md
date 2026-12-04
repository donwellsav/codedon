# gaps-dap — B4b, the debugger feature gaps closed (and what is left)

*2026-12-03. Phase B4b. Scope: the DAP gaps B4 recorded in
[`scaffold-phase-b4-evidence.md`](scaffold-phase-b4-evidence.md) §7 item 5 and the missing half of
`PARITY-GAPS.md` row 9 (`ide-debug`). Read that evidence first: B4 shipped the DAP crate, the
16 `/v1/dap/*` routes, the Debug dock and the fake/real adapter gates; this record covers the
*depth* on top of it.*

**The one-line result.** B4b adds the four wire routes and the UI that the old Debug dock had and
the rebuild did not: `setVariable`, exception filters, function breakpoints, and a real VS Code
`launch.json` import — plus conditional/hit-count breakpoint editing, a **typed refusal** for
`startDebugging` (it is not implemented, and the refusal names why), and the missing end-to-end
proof that `runInTerminal` really creates a terminal through the real `codedon-terminald` with the
argv intact. The contract revision (19, combined with the concurrent search/LSP halves) is
`228` route templates, digest `fnv1a128:cccc62f135c1f47a1009503d7d09f08e`, `496` golden cases.

---

## 1. What B4b implements

### 1.1 `setVariable` (POST `/v1/dap/sessions/{id}/variables`)

- **Wire**: `DapSetVariableRequest { reference, name, value, generation? }` →
  `DapSetVariableResponse { reference, name, value, type?, variables_reference, generation }`.
  The POST joins the existing GET page read on the same path; a command name, a seq or an adapter
  socket still never crosses this wire.
- **Semantics**: the value is an expression the **adapter** evaluates (DAP semantics); the engine
  relays it and never evals anything. The stop generation fences the write exactly like the page
  read (`dap_request_failed` for a stale generation, before the adapter). The engine validates a
  non-empty bounded name (no control characters), a non-empty bounded value expression, and a
  positive container reference; an adapter that did not advertise `supportsSetVariable` is a typed
  `dap_request_failed` ("the variable view is read-only").
- **UI**: the variable tree rows get an **Edit** affordance and an inline, labelled text field
  (`New value for <name>`, Enter = set, Escape = cancel). The tree keeps the engine's page and
  generation fence; after a successful write the container's first page is re-read.

### 1.2 Exception filters (POST `/v1/dap/sessions/{id}/exception_breakpoints`)

- **Wire**: `DapExceptionBreakpointsRequest { filters, filter_options }` → the applied set plus the
  stop generation. Filters are adapter-advertised ids (the session view carries them as
  `id:label` pairs); an id the adapter did not advertise is `dap_config_invalid`, never forwarded
  blindly. `filter_options` (DAP 1.60 `filtersOptions`) are accepted only when the adapter
  advertises `supportsExceptionFilterOptions`; the condition is bounded at 4 KiB.
- **Persistence**: the enabled filter ids are written to the per-workspace `debug.json` and re-sent
  at the next session's configuration phase. A remembered id the adapter no longer advertises is
  dropped at configure time with a `dap.exception_filters_not_advertised` log line — never silently
  substituted.
- **UI**: a labelled `<fieldset>` of checkboxes built from the session's advertised filters; with no
  session the persisted ids are shown as the next-session set (labels explicitly say they come from
  the adapter). Toggling with a live session applies immediately.

### 1.3 Function breakpoints (POST `/v1/dap/sessions/{id}/function_breakpoints`)

- **Wire**: the **whole set** (DAP replaces it) with names, optional conditions and hit counts; the
  response is one `DapFunctionBreakpointView` per request, carrying the adapter's verified flag,
  message, id and resolved line. Missing adapter rows are reported unverified with a reason, never
  invented as verified. The engine caps the list at 64, refuses empty/duplicate names and bounds the
  expressions. An adapter without `supportsFunctionBreakpoints` is a typed `dap_request_failed`.
- **Persistence**: the set is written to `debug.json` and re-sent at the next configuration phase
  when the adapter advertises the capability.
- **UI**: a function-breakpoint table (name / condition / hit count / state / remove) plus an add
  form; rows are editable field by field, verifying against the adapter when a session is live and
  queued for the next session otherwise.

### 1.4 `launch.json` import (POST `/v1/dap/config/import`)

- **Files**: `.vscode/launch.json` then `.codedon/launch.json`, both the same schema. Each file is
  capped at 512 KiB and must be UTF-8 JSON with a `configurations` array. Nothing is executed: the
  import reads files, maps `type` → registry adapter, runs every candidate through **the same
  validator a stored configuration passes**, merges by name (replace or append) and writes the
  per-workspace `debug.json`.
- **Mapping**: `python|debugpy|python3|ms-python.debugpy` → `python`; `lldb|lldb-dap` → `lldb-dap`;
  `codelldb` → `codelldb`; `go|dlv` → `go`; `dotnet|coreclr|netcoredbg` → `dotnet`. Every other
  vendor (`cppdbg`, `node`, …) is a **reported skip** naming the type, because the registry has no
  such adapter — no fabricated mapping.
- **Report**: `DapConfigImportResponse` returns every source considered (`present`, declared
  `configs`, read error), the applied rows with their source file, the skipped reasons (unknown
  adapter, outside-workspace `cwd`, pid-less attach, unsupported `${…}` variable, `compounds`), and
  the merged `DapConfigResponse` (the picker's new truth).
- **UI**: a labelled **Import launch.json** button with a report group (a status line, the files
  read, the imported rows and a warning list) and the first imported configuration selected in the
  picker.

### 1.5 Conditional / hit-count breakpoint editing

B4 stored and displayed `condition`/`hit_condition`/`log_message`; B4b makes condition and hit count
**editable per row** (labelled inputs, Enter or blur commits, the whole file set is re-sent as DAP
requires), with an optimistic row so two quick field edits build on each other instead of on stale
state. The CM6 gutter and the F9 toggle are unchanged.

### 1.6 `startDebugging` — honest typed refusal

The engine still refuses `startDebugging`; B4b makes that a **recorded decision with a reason**, not
an accident:

- the adapter gets a DAP response `success:false` with `"child debug sessions are not supported in
  this build"`;
- the engine logs `dap.start_debugging_refused` (with the reason) and publishes an `important`
  console line (`startDebugging refused: …`) so the user sees it as a statement, not a hang;
- the parent session continues — proven end-to-end with the fake adapter's `--mode=start-debugging`
  through the real engine (`crates/engine/tests/dap.rs`).

Implementing it would mean a child-session tree, a second adapter process and a session ownership
model that the old product did not have either; the typed refusal is the honest scope line.

### 1.7 `runInTerminal` — end-to-end against the real terminal daemon

B4 unit-tested the argv form and the vendor tests proved the daemon's `exec-argv-v1`, but the wiring
was never run end-to-end. B4b adds the missing proof and fixes the ordering problem it exposed:

- **Engine fix**: the configuration phase is now spawned, not awaited inline in the event loop. A
  real adapter may send a reverse request (`runInTerminal`, `startDebugging`) **while configuration
  requests are in flight**; the old event loop deadlocked (the adapter waited for the reverse answer
  while the client waited for a configuration answer). The fake's `--mode=run-in-terminal-argv`
  reproduces the interleaving and keeps answering configuration requests while its reverse request
  is pending.
- **Test** (`#[ignore]`, needs `CODEDON_TERMINALD_BIN`): a real `codedon-terminald` on a private
  endpoint, the fake adapter sending `runInTerminal` with a **one-argument path containing a
  space**, the engine recording the `TermSessionId` in the session view and the daemon's session
  list, and the terminal's screen containing the file's marker — which only happens if the argv ran
  verbatim with the spaced path as one argument (a shell-string join would break it).

## 2. Wire contract (combined revision 19)

DAP additions (B4b half; the revision also carries the concurrent search and LSP halves):

- 4 new route templates: `POST /v1/dap/sessions/{id}/variables`,
  `POST …/exception_breakpoints`, `POST …/function_breakpoints`, `POST /v1/dap/config/import`;
- 13 new types (setVariable request/response, exception filter option, exception breakpoints
  request/response, function breakpoint input/view/request/response, import source/imported-config/
  import request/response);
- `DapCapabilitiesView` gained `set_variable` and `function_breakpoints`;
- `DapConfigResponse`/`DapConfigSetRequest` gained `exception_filters` and
  `function_breakpoints`; `DapCreateRequest` accepts both so a session starts with the remembered
  depth;
- the DAP **message** vocabulary is unchanged and still never crosses this wire.

## 3. Tests (measured on this host, 2026-12-03)

| layer | command | result |
| --- | --- | --- |
| DAP crate | `cargo test -p codedon-dap` | **63 passed** (38 unit + 21 fake matrix + 4 conformance); the 5 B4b fake-matrix cases are `setVariable`+stale fence, exception filters with options, function breakpoints with verification, the limited-adapter capability matrix, and the argv reverse request |
| DAP fake matrix | `cargo test -p codedon-dap --test fake_matrix` | 21/21 (real processes over real stdio) |
| real debugpy (opt-in) | `cargo test -p codedon-dap --test real_adapters -- --ignored --nocapture` | **PASS** on debugpy 1.8.22: stop at `add` `main.py:2`, locals `a=1 b=2`, **setVariable `a=40`**, **setExceptionBreakpoints `raised`**, evaluate `a + b -> 42`, continue/exit 0; other 4 adapters `SKIP not_installed` |
| engine wire | `cargo test -p codedond --test dap` | **5 passed, 1 ignored**: the main journey now also covers setVariable/stale/exception-filter validation/function breakpoints/config persistence; import merges 2 files and skips `cppdbg`/outside-cwd/pid-less attach/compounds; `startDebugging` is refused with its log line while the parent stops; the daemon test is the ignored one |
| `runInTerminal` daemon e2e | `CODEDON_TERMINALD_BIN=… cargo test -p codedond --test dap -- --ignored run_in_terminal` | **PASS** — real terminal session, workspace tag, marker printed from the spaced argv |
| UI view model | `pnpm test` | **410 passed** (38 files); the DAP file is **19**, including the B4b helpers (edit gating, filter parsing, function-breakpoint input/state, import report) |
| Debug dock e2e | `pnpm exec playwright test e2e/debug.spec.ts` | **10/10 in Chromium and WebKit**: the two B4b tests assert setVariable + exception filter + function breakpoint and the launch import + F2 editors + condition/hit fields, with **axe 0** (`wcag2a/aa`) in each |
| parity artefact | `pwsh tools/parity.ps1 -SkipRun` | **35/35**; refreshed `docs/evidence/parity/ide-debug.{png,aria.txt}` (the dock now shows the exception-filter controls and the function-breakpoint table) |

The e2e keyboard paths are: **Tab/Enter** on Import, **Space** on an exception-filter checkbox,
**Enter/Escape** in the inline variable editor, **F2** to open the editor of the focused variable row
or the condition field of the focused breakpoint row, and **Enter/blur** to commit a
condition/hit-count field. Every new control has an accessible name (`aria-label`/`<label>`,
`<fieldset>` + `<legend>`), and axe is asserted clean on the dock after the new surfaces are used.

## 4. Honest limits and what remains

1. **Attach process browser** — **closed by B4c**: `GET /v1/dap/processes` and the Launch/Attach
   tab picker; see [`gaps-debug-attach.md`](gaps-debug-attach.md). Attach still requires a typed pid,
   now accepted as either `processId` or the adapter's `pid` spelling.
2. **`dap.source` rendering** — **closed by B4c**: `DapFrameView.source_reference` plus the
   read-only Source pane (workspace file through `files_read`, adapter reference through
   `POST …/source`, outside paths shown but never opened).
3. **Exception filter conditions in the UI** — **closed by B4c**: per-filter condition fields,
   `filter_options` sent when advertised, and the conditions remembered with the ids per workspace
   in `debug.json`; see `gaps-debug-attach.md` §3.
4. **Launch import is deliberately conservative**: `compounds` are skipped (they start child
   sessions, which are refused), configurations that use `${file}`/`${env:…}`/`${input:…}` are
   skipped with the validator's reason (there is no active file/env UI at import time), and vendors
   with no registry adapter are named. The import writes only the per-workspace `debug.json`; it
   never touches the debuggee, a terminal, or an adapter.
5. **No adapter is bundled** — **but adapters are now installable in the shell, digest-pinned**
   (`docs/gaps-adapter-install.md`): the four adapters with standalone permissive artifacts
   (debugpy, codelldb, dlv, netcoredbg) can be fetched on request into
   `<data>/dap/adapters/<id>/<version>`, verified against a committed SHA-256 before extraction and
   then detected exactly like a user-configured adapter (`DapAdapterInfo.digest`, contract revision
   24); `lldb-dap` stays detect-only with its exact manual instruction. The installer still bundles
   nothing, never elevates, and the detection list is unchanged. The real-adapter job is still
   opt-in and still schedules only on a host with adapters installed (on this host only debugpy
   exists outside the installer; lldb-dap/codelldb/dlv/netcoredbg are reported skips unless installed
   through the new Settings → Adapters surface). **Update 2026-12-03:** that job was actually run
   with all four installed adapters — see [`gaps-real-dap.md`](gaps-real-dap.md) for the real
   sessions (CodeLLDB/debugpy/netcoredbg launch + CodeLLDB attach), the ten incompatibilities they
   exposed and the opt-in installer/protocol/engine gates.
6. **`startDebugging` is not implemented**, by decision. See §1.6: the refusal is typed, logged,
   shown in the console, and the parent session continues.
7. **The reverse-request ordering fix is engine-wide but regression-tested only through the fake
   modes** (`run-in-terminal`, `run-in-terminal-argv`, `start-debugging`). A real adapter that sends
   other reverse requests during configuration would get the same handling (the event loop stays
   free); no real adapter in the registry is known to do so.
8. **Persistence is per-workspace** (`debug.json`): exception filters and function breakpoints are
   remembered for the workspace, not per launch configuration, and a webview reload re-reads them
   through `dap_config`.
