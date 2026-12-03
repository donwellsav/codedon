# gaps-debug-attach — the attach browser, frame source rendering and filter conditions

*2026-12-03. Phase B4c. Scope: the three honest remainders [`gaps-dap.md`](gaps-dap.md) §4 named
after B4b (row 9 of [`PARITY-GAPS.md`](PARITY-GAPS.md)): the attach **process browser**, `dap.source`
rendering from a selected frame, and exception-filter **conditions** in the UI, remembered per
workspace. Read [`gaps-dap.md`](gaps-dap.md) first; this record covers only the delta on top of it.*

**The one-line result.** B4c adds one additive wire route (`GET /v1/dap/processes`, bounded and
unprivileged), exposes the adapter's `sourceReference` on stack frames, remembers DAP 1.60
exception-filter conditions in the per-workspace `debug.json`, and lands the matching Debug dock
surfaces: a real Launch/Attach tablist with a process picker (pid/name/architecture, read-only
listing through the engine), a read-only source pane with the stopped line highlighted and a
clickable in-workspace path, and per-filter condition fields. The attach configuration writes the
pid under the adapter's own spelling (`processId` for debugpy/dlv/netcoredbg, `pid` for
lldb-dap/codelldb) — never both. Contract revision **21**:
**239 route templates**, digest `fnv1a128:776e4fb7bd780104b806e44e5bfc3e18`, **505 golden cases**.

---

## 1. Attach process browser

### 1.1 The route

`GET /v1/dap/processes?workspace=<id>&filter=<name-or-pid>&limit=<n>` — a **read-only** inventory
of the processes the OS exposes to this unprivileged user.

- **Wire**: `DapProcessesQuery { workspace, filter?, limit? }` → `DapProcessesResponse {
  processes: [DapProcessView { pid, name, arch? }], total, truncated, note? }`.
- **Bounds**: `filter` is ≤128 bytes, case-insensitive against the name or the pid text; `limit`
  defaults to 100 and is clamped to 200 (`DAP_PROCESSES_MAX`); `total` counts the matches before the
  page. The probe itself has a 15 s deadline and returns `unavailable` (503) on a platform/tool
  failure — never an empty "there are no processes" success.
- **No privilege escalation**: the engine never opens a process handle, never requests elevation and
  never signals anything. It reads what the platform lists for the current user; a protected
  process whose executable image cannot be read has `arch: null` (omitted on the wire) and the
  response's `note` says how many rows are unknown, rather than guessing a bitness.
- **Platforms** (the engine's platform module, no new crate or third-party component):
  - Windows: `powershell.exe -NoProfile -NonInteractive` running `Get-Process` (scrubbed
    environment, `CREATE_NO_WINDOW`), falling back to `tasklist /FO CSV /NH` when PowerShell cannot
    start (architecture is then honestly unknown);
  - Linux: `/proc/<pid>/comm` + the `/proc/<pid>/exe` link;
  - macOS: `/bin/ps -axo pid=,comm=`.
- **Architecture**: the executable's ELF `e_machine`, PE `Machine` or Mach-O `cputype` is read from
  the file header (`x86`, `x86_64`, `arm`, `aarch64`, `riscv64`, `ia64` where recognised). The scan
  is bounded to a 64-byte header plus the PE header at `e_lfanew`.

### 1.2 Attach by pid, with the adapter's own args

- The engine's configuration validator now accepts **either** `processId` (debugpy/dlv/netcoredbg)
  **or** `pid` (lldb-dap/codelldb) as the typed attach target. A configuration that supplies both
  spellings must have them agree; a missing/zero/negative/non-integer value is still the typed
  `dap_attach_denied`, and the rest of the adapter's arguments pass through unchanged.
- `DapSessionView.request` stays `"attach"` for the session; the existing trust gate, session caps,
  handshake, breakpoints and reverse-request plumbing are unchanged.
- The UI writes the pid under `attachPidKey(adapter)` and deletes the other spelling, so a
  configuration can never carry a contradictory pair. Changing the adapter while a process is
  selected rewrites the key under the new adapter.

### 1.3 The picker

- The Debug dock's first pane is now a real **tablist** (`Launch` / `Attach`, roving tabindex,
  Arrow keys move + select, Home/End supported). The Attach panel keeps its own JSON editor.
- **Refresh processes** calls the route with the filter (Enter in the filter field also refreshes);
  results are a labelled table (`Attachable processes`) with Name / PID / Architecture / Select.
  Selection is a native radio group (Space/Arrow keys), so the picker is keyboard-complete; the
  selected row, total/truncation and the unknown-architecture note are stated in words.
- **Attach to selected process** is the explicit action; a missing selection or invalid JSON is an
  inline error, and the engine's error envelope is shown verbatim for a platform refusal.

## 2. Source rendering

- `DapFrameView` gains optional **`source_reference`**: the adapter's own reference for generated /
  native sources. The engine maps it from the DAP `Source.sourceReference`; a path outside the
  workspace still appears only as `absolute_path` and is never opened.
- The dock's **Source** pane follows the selected frame (default: the top/stopped frame):
  - a workspace `path` is read through the **existing** `files_read` route (read-only, bounded to
    256 KiB, outside-root refused by the route's `RootRelativePath` + core confinement), with the
    stopped line highlighted (`aria-current="true"`) and the path as a **clickable button** that
    opens the file in the editor at that line (`openFileAt`, read-only viewing only — no editing is
    introduced by the debugger);
  - a frame without a path but with a `sourceReference` falls back to the existing
    `POST /v1/dap/sessions/{id}/source` route and shows the adapter-provided text;
  - an outside-workspace absolute path is shown as an absolute path with a note that it is not
    opened.
- **Keyboard**: stack-frame buttons support ArrowUp/ArrowDown/Home/End (selection and focus move
  together); the source box is focusable and scrolls with ArrowUp/Down (Shift = 10 lines),
  PageUp/PageDown, Home/End, and Enter opens the in-workspace path. Axe's scrollable-region rule is
  satisfied in both the idle and ready states.

## 3. Exception-filter conditions

- Wire: `DapExceptionFilterOption` is now also carried as
  `exception_filter_options` on `DapConfigResponse`, `DapConfigSetRequest` and `DapCreateRequest`.
- Engine: conditions are validated (an enabled filter id, no duplicate condition per filter, ≤4 KiB,
  no control characters); a condition for a filter that is **not enabled** is
  `dap_config_invalid`. At configure time they are sent only when the adapter advertises
  `supportsExceptionFilterOptions` and the filter id is still advertised; otherwise they are dropped
  with `dap.exception_filter_options_not_advertised` / `dap.exception_filters_not_advertised`.
- Persistence: `debug.json` stores the enabled ids **and** their conditions per workspace. The live
  `setExceptionBreakpoints` route persists both; with no session the dock persists through
  `PUT /v1/dap/config` (this also fixes the old "filter toggles before a session were lost on
  reload" gap).
- UI: every enabled filter row has a labelled **Condition** field (placeholder `no condition`),
  committed with Enter or blur; the checkbox applies immediately when a session is live, and the
  next `dap_session_create` carries the remembered options. With no session the panel says the
  conditions are applied only when the adapter advertises filter options.

## 4. Wire contract (schema revision 21)

Additive only:

- one route template: `GET /v1/dap/processes` (238 → **239**);
- three types: `DapProcessesQuery`, `DapProcessView`, `DapProcessesResponse`;
- optional fields: `DapFrameView.source_reference`, `DapConfigResponse.exception_filter_options`,
  `DapConfigSetRequest.exception_filter_options`, `DapCreateRequest.exception_filter_options`;
- no new error code (the process probe's failure is the existing `unavailable`; attach refusals stay
  `dap_attach_denied` / `dap_config_invalid`), and no new DAP message crosses this wire.

## 5. Tests (measured on this host, 2026-12-03)

| layer | command | result |
| --- | --- | --- |
| DAP crate | `cargo test -p codedon-dap` | **63 passed** (38 unit + 21 fake matrix + 4 conformance; config alias/conflict tests included); 1 real-adapter test ignored (opt-in PASS separately on debugpy 1.8.22) |
| engine wire | `cargo test -p codedond --test dap` | **6 passed, 1 ignored**: the new test lists the test child through the real route (pid filter, case-insensitive name filter, empty filter, x86_64 arch on this host), refuses a pid-less attach with `dap_attach_denied`, then attaches with the `pid` spelling and reaches `stopped`; the ignored daemon e2e is unchanged |
| engine unit | `cargo test -p codedond --lib dap::` | frame `sourceReference`/outside-path projection + filter-option validation tests pass |
| UI view model | `pnpm test` | **446 passed** (40 files); the DAP file is **27**, including attach pid spelling/parsing, process/arch labels, frame-source precedence, line splitting/clamp and filter conditions |
| full workspace | `cargo test --workspace --locked` | **green** (single-job, `CARGO_INCREMENTAL=0`; the shared build directory produced transient rustc ICEs under parallel load) |
| Debug dock e2e | `pnpm exec playwright test e2e/debug.spec.ts` | **8 tests × 2 browsers** (Chromium + WebKit) including the three B4c tests: attach tablist + keyboard process selection + `attach` create with `processId`; source pane highlight/path/scroll/frame keyboard; condition persistence (`dap_config_set` then `dap_exception_breakpoints`); **axe 0** (`wcag2a/aa`) in each |
| parity artefact | `pwsh tools/parity.ps1 -SkipRun` | **35/35**; refreshed `docs/evidence/parity/ide-debug.{png,aria.txt}` now show the Source pane and the Attach process picker |

## 6. Honest limits

1. **Windows architecture can be unknown**: `Get-Process.Path` is not exposed for protected
   processes, and the `tasklist` fallback has no path at all. The response says so; the picker never
   fabricates a bitness. A per-process architecture probe (OpenProcess + IsWow64Process2) would need
   `unsafe`/FFI, which this workspace forbids outside `codedon-osverify`.
2. **No process filtering by user/exe path**: the route filters on name or pid only (the requested
   pid/name/arch shape). Protected kernel processes with no reader name are skipped, not invented.
3. **The attach list is a host list, not a debuggee-type list**: the engine scopes the route to a
   real workspace but does not guess which process belongs to the workspace; the user picks, and the
   adapter's own attach policy decides (an inaccessible pid is the adapter/platform refusal shown
   verbatim).
4. **Source viewing is bounded and read-only as a *file***: a file above 256 KiB is shown truncated
   (the pane says so), and the debugger never writes source text. Breakpoint editing **from the
   source pane** (toggle/condition/hit count/log message), run-to-cursor and inline values were
   closed by B4d — see [`gaps-dap-source.md`](gaps-dap-source.md); the editor tab opened by the path
   is still the ordinary editor.
5. **Conditions are per filter and per workspace**, not per launch configuration; an adapter that
   does not advertise `supportsExceptionFilterOptions` still gets the enabled ids but not conditions.
6. **Real-adapter opt-in**: the real-adapter test remains `#[ignore]`d and machine-dependent; on this
   host only debugpy is installed, so lldb-dap/codelldb attach-argument shapes are covered by the
   config unit tests, not by a real lldb-dap process.
