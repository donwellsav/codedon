# gaps-dap-source — editing the debugger from the source pane (and what is left)

*2026-12-03. Phase B4d. Scope: the source-pane editing gaps recorded in
[`gaps-debug-attach.md`](gaps-debug-attach.md) §6 item 4 ("no breakpoint editing is offered from the
source pane") and the four missing Debug surfaces from the old dock: breakpoint editing from the
source, run-to-cursor, log points and inline values. Read [`gaps-dap.md`](gaps-dap.md) and
[`gaps-debug-attach.md`](gaps-debug-attach.md) first; this record covers only the delta on top of
them.*

**The one-line result.** The Debug dock's read-only Source pane is now the debugger's editing surface:
a selected line toggles/sets a source breakpoint (F9 or the pane's marker button), the same line's
condition, hit count and **log message** are edited inline (labelled fields, Enter commits, the
engine's existing `POST /v1/dap/sessions/{id}/breakpoints` route re-sends the whole file set), and
the verified/unverified word is shown beside the line. **Run to cursor** (Ctrl+F10 / the pane
button) is an engine operation: a temporary source breakpoint is verified by the adapter, the thread
continues, and the temporary point is removed at the next real stop — an unverified point is a typed
refusal with the previous set restored, never a fake stop. **Log points** are ordinary breakpoints
with a `log_message`; a hit is an adapter `output` line rendered by the Debug console, and an adapter
without `supportsLogPoints` gets a typed refusal (the field is disabled with the reason). **Inline
values** are the adapter's DAP `inlineValues` at a stop, resolved through the adapter's own `evaluate`
for the lookup forms and rendered beside the stopped line; an adapter without `supportsInlineValues`
is documented in the pane, not silently empty. Contract revision **26**:
**261 route templates**, digest `fnv1a128:202c0b719dd917118d100a9998fcbe0b`, **583 golden cases**.

---

## 1. Breakpoint editing from the source pane

### 1.1 The selected line and its marker

- The pane follows the selected stack frame: a new stop (or a frame selection) selects the stopped
  line; clicking a line or **ArrowUp/ArrowDown** moves the selection (Shift = 10 lines, Home/End to the
  ends, PageUp/PageDown scroll). The head states `line N selected of M`, and a screen-reader live
  region repeats the line and the breakpoint state.
- Every line carries a marker button (`●` set, `○` unset) whose accessible name and pressed state
  name the line and, when set, the engine's **verified/unverified/disabled/stale** word:
  `Remove breakpoint at line 7 (Verified)`. The word is also rendered beside the line, so verification
  is never colour-only. The pane's `F9` path is the keyboard equivalent (the CodeMirror gutter is
  `aria-hidden` by design; the Debug table remains the other AT path).

### 1.2 Inline condition / hit count / log message

- Selecting a line that carries a breakpoint opens an inline form under it with **Condition**,
  **Hit count** and **Log message** labelled fields plus Apply/Remove. Enter commits a field, blur
  commits it, and the whole file's set is re-sent because DAP replaces a source's breakpoint set; an
  emptied field is removed from the wire shape, not sent as `""`.
- The Debug table's Options column gained the same **Log message** input (B4b edited condition and
  hit count only). A live session whose adapter does not advertise `supportsLogPoints` has the field
  disabled with the reason in its title; the engine refuses that input with a typed
  `dap_request_failed` rather than silently dropping the message.
- **No source file is written** by this feature: the only persistence is the engine's existing
  per-workspace `debug.json` breakpoint record (the route's existing behaviour). The pane never edits
  the editor's buffer; the path button still opens the file in the normal read-only editor at the
  selected line.

### 1.3 Engine validation (existing route, sharper rules)

`POST /v1/dap/sessions/{id}/breakpoints` now validates the whole set before the adapter: positive
lines/columns, the 4 KiB expression cap, no control characters, and — once the session's capabilities
are known — typed refusals for a condition/hit count/log message the adapter does not advertise. A
stored log point sent during the configuration phase to an adapter without `supportsLogPoints` is sent
as an ordinary breakpoint with a console line, never silently misrepresented.

## 2. Run to cursor

`POST /v1/dap/sessions/{id}/run_to_cursor` — the engine's **atomic** temporary-breakpoint operation:

- **Wire**: `DapRunToCursorRequest { path, line, thread?, generation?, source_sha256? }` →
  `DapRunToCursorResponse { session, state, path, line, verified_line?, generation }`.
- **Preconditions, all typed**: the session must be stopped (`dap_request_failed`), no other
  run-to-cursor may be pending, a supplied generation must match the current stop (stale →
  `dap_request_failed`), a supplied source digest must match the file on disk (changed source →
  `dap_config_invalid`), and the target line must be positive.
- **The point is verified before the continue.** If the target line already carries an enabled
  breakpoint, nothing is installed. Otherwise the temporary point is appended to the file's existing
  set and the adapter's response is checked: an unverified temporary point (with the adapter's
  message) is a typed `dap_request_failed` and the **previous set is restored before answering** — the
  engine never starts a run it cannot honour, and the dock keeps showing the user's real set.
- **The stop is real.** The engine continues the stopped thread, then at the next `dap.stopped` it
  reads the top frame, removes the temporary point (re-sending the previous set) and publishes the
  outcome as an `important` `dap.output` console line: the actual file/line when it is the target, or
  the stop that happened first when another breakpoint/step intervened. If the program ends before a
  stop, the line says so. There is no synthesised stop anywhere in this path.
- **UI**: Ctrl+F10 (or the pane's **Run to cursor** button) runs the selected line; the request's
  typed refusal is shown verbatim in the dock's alert, and the notice names the temporary point and
  its removal. The button is disabled with a reason when the session is not paused or the pane does
  not show an in-workspace file.

## 3. Log points

- A breakpoint with a `log_message` is a log point: the adapter emits an `output` event and continues,
  where it supports log points. The engine publishes that output as the ordinary `dap.output` event;
  the shell's Debug console now renders those engine frames (bounded to 2,000 lines) in addition to the
  dock's own start/evaluate entries, so a log-point hit appears without a stop.
- **Typed unsupported**: setting a log message on an adapter that did not advertise
  `supportsLogPoints` is a `dap_request_failed` refusal naming the capability; the UI disables the
  field with the same reason. A log point is labelled `Log point · Verified` (or the unverified
  message) in both the table and the source pane.

## 4. Inline values

- **Wire**: `POST /v1/dap/sessions/{id}/inline_values` with
  `DapInlineValuesRequest { frame, line, generation? }` →
  `DapInlineValuesResponse { frame, values: [DapInlineValueView], generation }`; each value carries its
  line/end-line, rendered text, optional name and whether the engine resolved an adapter expression.
- **Semantics**: the stop generation fences the read. An adapter without `supportsInlineValues` is a
  typed `dap_request_failed` naming the capability (and the pane states the same inline). The engine
  relays `InlineValueText` as rendered; for `variableLookup`/`evaluatableExpression` it calls the
  adapter's `evaluate` at the frame (the adapter evaluates; the engine never does), which is why the
  response says `evaluated`. Values are capped at 50 rows and 4 KiB each; a lookup without a range is
  anchored at the request's stopped line (`line`), an adapter range wins.
- **UI**: values render as chips beside their source line (`items = [1, 2, 3]`, `n = 3`), re-fetched per
  stop/generation. A failed lookup shows `name (unavailable: <adapter message>)` rather than a guessed
  value.

## 5. Wire contract (schema revision 26)

Additive only:

- two route templates: `POST /v1/dap/sessions/{id}/inline_values`,
  `POST /v1/dap/sessions/{id}/run_to_cursor` (259 → **261**);
- five new types: `DapInlineValuesRequest`, `DapInlineValueView`, `DapInlineValuesResponse`,
  `DapRunToCursorRequest`, `DapRunToCursorResponse`;
- `DapCapabilitiesView.inline_values` (the adapter's `supportsInlineValues`), which changes the nested
  capability block in `DapSessionView`/`DapSessionsResponse` goldens;
- no new error code (refusals use `dap_request_failed`/`dap_config_invalid`), no event-vocabulary
  change, and no DAP message crosses this wire.

## 6. Tests

| layer | command | result |
| --- | --- | --- |
| DAP crate | `cargo test -p codedon-dap` | **76 passed** (47 unit + 25 fake matrix + 4 conformance); 1 ignored real-schema test. The new fake-matrix cases: inline values flatten the three DAP forms, a log point emits output and never stops, run-to-cursor's temporary point stops then is removed, an unverified cursor line is visible before any continue, and the limited adapter advertises neither log points nor inline values |
| engine wire | `cargo test -p codedond --test dap` | **12 passed, 1 ignored**: the new run-to-cursor journey (temporary point verified at 12, real stop, removal, next continue stops at 7), the unverified-target typed refusal with the session still paused and the restored set usable, inline values for all three forms with the generation fence and malformed-request refusal, log points on the real fake adapter (console `dap.output`, exactly one `dap.stopped`), and the limited-adapter typed refusals |
| UI view model | `pnpm test` | **505 passed** (45 files); the DAP file is **34** (8 new cases: wire-input projection/field replacement, log-point labels, capability gating, run-to-cursor gating, inline-value lookup/labels, `dap.output` projection) |
| Debug dock e2e | `pnpm exec playwright test e2e/debug.spec.ts` | **12 tests × Chromium and WebKit**, including the four new journeys: F9 + arrow-key source editing with condition/hit/log fields and a log-point console line; Ctrl+F10 run-to-cursor request + engine outcome line; inline values at the stopped line; and the limited adapter (documented inline-values unsupported, disabled log field with reason, typed run-to-cursor refusal) — axe 0 (`wcag2a/aa`) in each |
| parity artefact | `pwsh tools/parity.ps1 -SkipRun` | **35/35**; refreshed `docs/evidence/parity/ide-debug.{png,aria.txt}` now show the Source pane's selected line, the breakpoint marker with **Verified**, the inline values and the run-to-cursor action |
| full gates | `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo test --workspace`, `cargo deny check`, `python tools/check_dag.py` (+ self-test), `python tools/gen_third_party.py --check`, `pwsh tools/check-licence-gate.ps1`, `pnpm typecheck/lint/fmt:check/test`, full Playwright | **green**: workspace tests all pass, clippy/deny/DAG/THIRD_PARTY/licence pass, Vitest 505, Playwright **390 passed / 72 skipped / 0 failed**, contract re-blessed as revision 26 |

The e2e keyboard paths are: **ArrowUp/ArrowDown** (Shift = 10) to move the source selection,
**F9** to toggle at the selection, **Ctrl+F10** to run to it, **F2** to focus the selected
breakpoint's condition field, and **Enter/blur** to commit each field. Every new control has an
accessible name and no surface is colour-only.

## 7. Honest limits and what remains

1. **Temporary points are source breakpoints.** Run-to-cursor needs an adapter that verifies a
   `setBreakpoints` row; an adapter whose temporary point is unverified is refused typed (there is no
   "continue and hope" fallback, and no adapter-specific runToCursor request exists in DAP 1.71). The
   temporary point is not shown in the breakpoint table (it is engine-internal and removed at the
   next stop); the pane's notice names it.
2. **Inline values are the adapter's choice.** The engine renders what `inlineValues` returns (up to
   50 rows); an adapter that returns nothing shows nothing, and lookup forms depend on its
   `evaluate`. There is no engine-side variable inference.
3. **The console transcript is the shell's bounded window** (2,000 lines, current session only); the
   engine keeps its own 4,000-line buffer but no route replays it after a webview reload, so a reload
   starts the dock's console empty (the session view is the reload truth for everything else).
4. **Log-point output ordering is the adapter's**; a log point hit after a stop is an ordinary output
   line with no special row type beyond its text.
5. **Real-adapter coverage stays opt-in/machine-dependent**: the new paths are proven against the
   fake adapter over real stdio (the same matrix as B4/B4b/B4c); real debugpy is still the ignored
   opt-in test. The debugpy/LLDB log-point and inline-values shapes are unit/contract-tested, not
   exercised on this host.
6. **Source-pane editing is line-granular**: DAP columns are carried on the wire but the pane edits
   whole-line points (as the gutter and the table always have).
