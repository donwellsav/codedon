# Computer use — the app feature

*Schema revision 22. Status: implemented on Windows (UI Automation + GDI/SendInput) and macOS
(Accessibility + ScreenCaptureKit + CGEvent, behind TCC grants); other platforms return a typed
unsupported. Uncommitted app-feature work; no release/installer change. The macOS driver's operator
guide — permissions, signing, CI limits and the manual gate — is
[`computer-use-macos.md`](computer-use-macos.md).*

The product had no way for an agent (or the user) to observe and drive a real desktop application.
This phase adds the missing **driver** and the integration around it: a native Rust crate, ten
engine routes, ten MCP tools, and an **Inspect** activity in the UI. It deliberately does **not**
ship the rejected Orca PowerShell helper (AMSI/Defender false positive on the previous attempt) and
it links no AGPL-3.0-only or FSL component (the Cua perception extension / Spaces remain excluded:
`deny.toml` bans them and the licence audit is unaffected).

The computer-use research (`docs/computer-use-research.md`) separates three layers: driver, agent,
model. This phase is the **driver** and the verification loop; the agent remains codedon's existing
ACP/terminal agents, and no local VLM is added.

---

## 1. What was built, at a glance

| layer | artefact | evidence |
| --- | --- | --- |
| driver | new crate `crates/computer` (`codedon-computer`) | real-window smoke against a Rust Win32 helper |
| wire | `/v1/computer/*`, schema revision **22**, 249 route templates, 536 golden cases | `cargo test -p codedon-api --test contract` |
| engine | `crates/engine/src/computer.rs` + `http/computer.rs`: policy, consent, audit log | `cargo test -p codedond --test computer` (12) |
| MCP | ten `computer_*` tools, `codedon-mcp/6`, **62 tools / 7 resources / 7 templates** | `cargo test -p codedon-mcp --lib`, stdio round trip |
| UI | **Inspect** activity: windows, tree, screenshot overlay, actions, T2 consent, audit | `e2e/gaps.inspect.spec.ts` 6 × 2 browsers, capture `ide-inspect` |

---

## 2. The driver (`crates/computer`)

### Platform and licence

* **Windows** — implemented with the Microsoft [`windows`](https://crates.io/crates/windows)
  crate 0.62.2 (**MIT OR Apache-2.0**, maintained by Microsoft, already in the lockfile) and
  [`png`](https://crates.io/crates/png) 0.18.1 (MIT OR Apache-2.0) for screenshot encoding. The
  alternative `uiautomation` crate wraps an older `windows` version and is less maintained; direct
  bindings keep one version in the graph.
* **macOS** — implemented natively with the pure-Rust `objc2` 0.6.5 family (MIT /
  `Zlib OR Apache-2.0 OR MIT`; no Swift shim, so no Xcode step in CI): `CGWindowListCopyWindowInfo`
  + `NSRunningApplication` for the inventory, the Accessibility API (`AXUIElement`) for the tree and
  semantic actions, ScreenCaptureKit `SCScreenshotManager` (macOS 14+) with a
  `CGWindowListCreateImage` fallback, and `CGEvent` for T2. It is behind the operating system's
  **TCC** grants: Accessibility and Screen Recording are reported through the unchanged
  `Capabilities` fields, and a missing grant is a typed, actionable refusal with the System Settings
  deep link — never a fake desktop and never the old "unsupported platform" code. Operator guide:
  [`computer-use-macos.md`](computer-use-macos.md).
* The crate is the second place in the product with `unsafe` (the first is `codedon-osverify`). It
  opts out of the workspace `forbid` with `deny`, every raw call lives in a small wrapper with a
  `SAFETY` comment, and all public functions are safe. `undocumented_unsafe_blocks` is an error.

### Surface

```rust
pub trait Driver: Send + Sync {
    fn capabilities(&self) -> Capabilities;
    fn list_windows(&self) -> Result<Vec<WindowInfo>, Error>;
    fn list_apps(&self) -> Result<Vec<AppInfo>, Error>;
    fn snapshot(&self, window: i64, limits: SnapshotLimits) -> Result<Snapshot, Error>;
    fn screenshot(&self, window: i64) -> Result<Screenshot, Error>;
    fn action(&self, request: &ActionRequest) -> Result<Outcome, Error>;
    fn type_text(&self, request: &TextRequest) -> Result<Outcome, Error>;
    fn press_keys(&self, request: &KeyRequest) -> Result<Outcome, Error>;
    fn wait(&self, request: &WaitRequest) -> Result<WaitOutcome, Error>;
}
```

* **Windows implementation** (`src/windows.rs`): `EnumWindows` + `GetWindowTextW` /
  `GetClassNameW` / `GetWindowRect` / `GetWindowThreadProcessId` for the inventory; `OpenProcess` +
  `QueryFullProcessImageNameW` + `GetTokenInformation(TokenElevation)` for the process name and
  elevation; UI Automation (`IUIAutomation`) for the tree and the Invoke/Toggle/Value/
  SelectionItem/ExpandCollapse/Scroll patterns; GDI `PrintWindow(PW_RENDERFULLCONTENT)` (screen
  `BitBlt` fallback) for the screenshot; `SendInput` for T2 text/keys.
* **macOS implementation** (`src/macos.rs`): `CGWindowListCopyWindowInfo` + `NSRunningApplication`
  for the inventory (layer-0 on-screen windows, a signal-0 probe for elevated/inaccessible, bundle-id
  password-manager matching); `AXUIElementCreateApplication` → `AXWindows` → `AXChildren` for the
  tree, joined to the window by `AXWindowNumber` (else the rectangle); `AXUIElementPerformAction` /
  `AXUIElementSetAttributeValue` for T1; `SCScreenshotManager` (window filter, macOS 14+) with
  `CGWindowListCreateImage` fallback for screenshots; `CGEvent` for T2. TCC preflight gates the tree/
  actions/input (Accessibility) and screenshots (Screen Recording). Details and limits:
  [`computer-use-macos.md`](computer-use-macos.md).
* **Snapshot ids and element ids**: an accessibility snapshot assigns each element a tree path
  (`0`, `0.2`, `0.2.1`) as its id. No COM pointer is retained across calls; an action re-resolves
  the live element by path and verifies the element signature, so the driver is `Send + Sync` and a
  stale snapshot is a typed `computer_snapshot_stale` instead of a use-after-free. The driver
  retains at most 16 snapshot ids (a bounded registry).
* **Bounded observation**: default depth 8 / 800 nodes, hard caps 48 / 4000; one node name/value is
  truncated at 256 characters; screenshots are capped at 4096 px per dimension and 24 MiB PNG.
* **Effect evidence**: after a T1 action the driver polls the element signature (role/name/value/
  enabled/toggle) for up to 500 ms; after T2 SendInput it compares a bounded tree digest. The
  returned `effect_verified` is true only when something changed. "The call returned" is never
  reported as verified.
* **Fake driver** (`src/fake.rs`): deterministic windows (Fake App, KeePass, elevated Console,
  inaccessible Protected), a live tree, screenshot bytes with a digest, mutations and waits. Selected
  only with `CODEDON_COMPUTER_DRIVER=fake` (tests, UI fixtures) and reported as `driver:"fake"`;
  `CODEDON_COMPUTER_DRIVER=off` produces the typed disabled state.

### Safety model

| tier | operations | rule |
| --- | --- | --- |
| **T0** read-only | status, apps, windows, tree, screenshot, wait, audit | always allowed for an actionable target |
| **T1** semantic | Invoke / Toggle / SetValue / Select / Expand / Collapse / Scroll | allowed; no focus steal, no raw input |
| **T2** raw input | text, keys | requires `consent:true` per call; target must already be foreground; bounded key vocabulary |

Independently of the tier:

* **password managers** — a bounded name list (`safety::PASSWORD_MANAGER_NAMES`: 1password,
  bitwarden, dashlane, enpass, keepass/keepassxc, keeper, lastpass, nordpass, onepassword,
  passbolt, protonpass, roboform, safepincloud, stickypassword, truekey, zoho vault, …) is refused
  for **every** operation, including screenshots and trees; the window is still *listed* with
  `password_manager:true` so the UI can explain the refusal;
* **elevated / inaccessible processes** — a process whose token is elevated, or that cannot be
  opened for limited query, is refused with `elevated` / `inaccessible` (UIPI would fail later);
* **system shortcuts** — `Alt+F4`, `Alt+Tab`, `Alt+Shift+Tab`, `Alt+Esc`, `Alt+Space`,
  `Ctrl+Esc`, `Ctrl+Shift+Esc`, `Ctrl+Alt+Del`, and `Ctrl+Shift+F12` are refused; the key
  vocabulary is a closed list (letters, digits, Enter/Tab/Escape/Space/Backspace/Delete/Insert/
  Home/End/PageUp/PageDown/arrows/F1–F24) and there is no Win/Meta modifier;
* **no focus stealing** — T2 requires the target window (or another window of the same process) to
  be foreground; otherwise `computer_focus_required`.

The engine **re-checks** all of this before the driver (defence in depth); see §4.

---

## 3. The wire (`/v1/computer/*`, schema revision 22)

Ten additive routes (239 → **249**), 536 golden cases (was 505), 31 new golden-pinned wire types.
The authoritative description is `contract/v1/CHANGELOG.md` §`schema_revision 22`; the full type list
is `crates/api/src/computer.rs`.

| route | tier | notes |
| --- | --- | --- |
| `GET /v1/computer/status` | T0 | capabilities + safety policy + audit bound |
| `GET /v1/computer/apps` | T0 | grouped process inventory |
| `GET /v1/computer/windows` | T0 | window id/pid/process/title/class/bounds + safety flags |
| `POST /v1/computer/tree` | T0 | bounded snapshot; returns the snapshot id |
| `GET /v1/computer/screenshot` | T0 | PNG base64 + SHA-256 + width/height + bounds |
| `POST /v1/computer/action` | T1 | one UIA pattern on one element of a named snapshot |
| `POST /v1/computer/type` | T2 | `consent:true` required |
| `POST /v1/computer/key` | T2 | `consent:true` required; closed vocabulary |
| `POST /v1/computer/wait` | T0 | text / enabled / window-title; timeout is `matched:false`, not an error |
| `GET /v1/computer/audit` | T0 | append-only log, newest first, filtered by window |

Every mutation answers with a **receipt**: driver, tier, action, window, element, before/after
snapshot ids, optional screenshot digest, `sent`, `effect_verified`, `detail`, `at`, `audit_id`.

New error codes (11): `computer_unavailable` (501), `computer_window_not_found` /
`computer_element_not_found` (404), `computer_consent_required` / `computer_refused` (403),
`computer_snapshot_stale` / `computer_focus_required` (409), `computer_action_unsupported` /
`computer_invalid_action` (422), `computer_driver_error` (500), `computer_timeout` (504). A driver
refusal keeps its reason in `details.refusal` (`password_manager`, `elevated`, `inaccessible`,
`system_shortcut`, …) so a caller can branch without parsing prose. Refusals are never retried.

---

## 4. The engine (`crates/engine/src/computer.rs`, `src/http/computer.rs`)

* **Composition root**: one `ComputerService` per engine run owns the driver (`codedon_computer::driver()`)
  and the append-only action log. Blocking driver calls run on `spawn_blocking`.
* **Engine-side policy**: every route resolves the target window from the driver inventory and runs
  `safety::check_target` before the driver call; `type`/`key` reject a missing `consent`, validate
  the key vocabulary and system-shortcut list, and `action` validates the body shape (SetValue needs
  `value`, Scroll needs both amounts, other kinds accept neither; element ids are tree paths, which is
  also the injection boundary). The driver repeats the checks.
* **Action log**: `<data-dir>/computer-audit.jsonl`, one `ComputerAuditEntryView` per line, append-only
  and durable across restarts. The engine keeps a bounded in-memory mirror (newest 500) and loads it
  at startup; `GET /v1/computer/audit` is a bounded page and reports `retained`/`truncated`, so the
  read bound is explicit. A write failure is logged and does not fail the action (the action already
  happened; the mirror still holds the entry).
* Existing guards are untouched: bearer token, `Host`, contract header, CSRF/Origin, body limit and
  the 30 s request deadline apply exactly as for every other route.

---

## 5. MCP (`computer_*`, `codedon-mcp/6`)

Ten tools, each a thin `/v1/computer/*` call (the MCP crate still links no driver and no window
handle): `computer_status`, `computer_list_apps`, `computer_list_windows`, `computer_tree`,
`computer_screenshot`, `computer_action`, `computer_type`, `computer_key`, `computer_wait`,
`computer_audit`. The surface is **62 tools / 7 resources / 7 templates**, digest-pinned; the
instructions version is bumped to `codedon-mcp/6`. The MCP layer validates the closed vocabularies
before the network — action names, element paths, key names, the system-shortcut list — and refuses
a T2 call without `consent:true`, so a model gets a field error it can fix. There is no raw shell
and no arbitrary virtual key: the tools accept data, not commands.

---

## 6. The UI (Inspect activity)

`apps/codedon/src/components/inspect/InspectView.tsx` over `/v1/computer/*` via the shell's ten
typed Tauri proxies (allowlisted and binding-generated; no command accepts a token or a raw driver
request). The surface:

* a window/app rail with a filter and the refusal flags (a password-manager/elevated/inaccessible
  row is visible and disabled with the reason);
* the screenshot with element-bound overlays (bounds → percentages of the window rectangle);
* a **virtualized** accessibility tree (`@tanstack/react-virtual`) with roving focus, arrow-key
  expand/collapse and Enter-to-select;
* the selected element's semantic actions (only the patterns it advertises) with a SetValue input
  and a Scroll amount;
* the tier-T2 panel behind an explicit consent checkbox (both the checkbox *and* a non-empty payload
  are required; the engine still re-checks the body);
* a wait control and the action log table (newest first, with `sent`/`verified`);
* the last receipt (driver/tier/action/sent/verified/detail/audit id);
* the safety legend (tiers, password-manager list, blocked shortcuts) and the typed
  unavailable/disabled state (a missing macOS TCC grant, or `CODEDON_COMPUTER_DRIVER=off`).

React Aria components (`Button`, `SearchField`, `Input`, `Checkbox`) provide the semantics; the
Playwright suite asserts roles/labels, axe (`wcag2a`/`wcag2aa`) 0 violations, a keyboard-only tree
journey and the unavailable state. Capture: `docs/evidence/parity/ide-inspect.png` (+ aria snapshot).

---

## 7. Tests and evidence

| command | what it proves |
| --- | --- |
| `cargo test -p codedon-computer` (Windows) | 19 unit tests + the real-window smoke: spawn the Rust Win32 helper, list the window, real UIA tree, two screenshots with equal SHA-256, SetValue, Invoke, wait for `clicked 1`, T2 focus rule, `Alt+F4` refusal, stale-snapshot refusal, `WM_CLOSE` exit |
| `cargo test -p codedon-computer` (macOS, `macos-14` CI) | unit projections (role/pattern/offscreen/pixel-layout/keycode/AX names) + `macos_platform.rs`: `platform:"macos"`, TCC-agreeing capability flags, typed `computer_refused` + `Privacy_Accessibility` when ungranted, consent refused before permissions |
| `cargo test -p codedon-computer --test macos_smoke -- --ignored` (manual, on a TCC-granted Mac) | the real-window macOS smoke: AppKit helper, CoreGraphics inventory, AX tree, two equal screenshot digests, `SetValue` + read-back, `Alt+F4`/stale refusals, button invoke → `terminate:` exit 0 — **`[NOT RUN]` here**, see [`computer-use-macos.md`](computer-use-macos.md) §6 |
| `cargo test -p codedon-computer --test unsupported_platform` (Linux/other) | the native driver is still a typed `computer_unavailable` on platforms without a driver |
| `cargo test -p codedon-api --test contract` | schema revision 22, 536 goldens, digest/version/changelog gate |
| `cargo test -p codedond --test computer` | 12 real-binary tests: guards (401/426), inventory flags, tree, PNG digest, receipt+audit, consent/shortcut/key refusals, password-manager/elevated/inaccessible refusals, stale snapshot, wait timeout, durable JSONL log, `off` → 501, route table |
| `cargo test -p codedon-mcp --lib` | tool digest/count pinned at 62, the computer group, argument validation (closed vocabularies) |
| `cargo test -p codedond --test mcp_tools` (needs the MCP binary) | real stdio round trip sees the 62-tool surface |
| `pnpm test` (apps/codedon) | 455 Vitest tests, including 9 for the Inspect view-model (flatten/overlay/actions/chords/consent/audit) |
| `pnpm exec playwright test gaps.inspect.spec.ts` | 6 journeys × Chromium + WebKit: windows/tree/overlay, SetValue+audit, Invoke, T2 consent gate + chord refusals, keyboard tree, unavailable state; axe 0 |
| `pnpm exec playwright test gaps.inspect.captures.spec.ts` | writes `docs/evidence/parity/ide-inspect.{png,aria.txt}` |

### Full gate run on this host (2026-12-03)

| gate | result |
| --- | --- |
| `cargo fmt --all --check` (root and shell workspace) | pass |
| `cargo clippy --workspace --all-targets -- -D warnings` (root and shell) | pass |
| `cargo test --workspace` (`CARGO_INCREMENTAL=0 -j 8`) | **pass** (every crate + integration + doctest target; the two MCP-binary tests skip honestly when the sidecar binary is absent) |
| `cargo deny check` | advisories ok, bans ok, licenses ok, sources ok |
| `python tools/check_dag.py` | 19 workspace crates, every edge downward |
| `python tools/check_versions.py` | versions in sync |
| `tools/check-licence-gate.ps1` | PASS — the AGPL-3.0-only fixture is rejected (exit 4) |
| `python tools/gen_third_party.py --write` | regenerated; no diff (the new direct deps were already in the shipped graph) |
| `pnpm typecheck` / `pnpm lint` / `pnpm fmt:check` / `pnpm build` | pass |
| `pnpm test` | **455 passed** (41 files), including the 9 Inspect view-model tests |
| `playwright test gaps.inspect.spec.ts gaps.inspect.captures.spec.ts` | 13 passed, 1 skipped (the WebKit-only capture-skip), Chromium + WebKit |
| shell `cargo test --test bindings -- --test-threads=1` | 4/4 pass (the two tests are a write/read pair; parallel execution can observe the truncate window, a pre-existing test-design race, not a product failure) |

`pnpm bindings:export` regenerates `apps/codedon/src/lib/api/generated/` deterministically;
`pnpm bindings:check` is a **commit-drift** gate (`git status` on the generated directory), so it
reports the generated file as modified for this intentionally uncommitted change until it is
committed.

The real-window smoke is the feature's proof, not a mock: the helper is `src/bin/test_window.rs`, a
plain Rust Win32 window (STATIC label, EDIT, BUTTON) built by this crate, so the gate needs no
PowerShell, no external driver, no admin rights and no network. `WM_CLOSE` closes it through the
ordinary path and the process exits 0.

---

## 8. Honest limits

* **macOS ships natively, but its *automated* gate does not.** The accessibility/screen-capture
  driver, the shared `Driver` contract, the T2 focus rule and the typed permission refusals are
  implemented (`crates/computer/src/macos.rs`, [`computer-use-macos.md`](computer-use-macos.md)); the
  TCC grants under the app identity, code-signing/notarization (R13), off-Space/minimized windows,
  background delivery and the signed-candidate real-window run remain the platform work. Hosted
  `macos-14` CI compiles, lints and runs the permission-aware contract tests; the real-window smoke is
  `#[ignore]`d as a documented manual gate.
* **DPI**: the engine does not change the process DPI awareness; on Windows the screenshot dimensions
  come from the window rectangle and `PrintWindow`, so on a mixed-DPI desktop the physical pixel size
  can differ from the logical bounds. macOS reports the logical (point) rectangle as `bounds` and the
  Retina capture's pixel size as the image dimensions. Overlay percentages use the same rectangle, so
  they stay consistent with the captured image; a physical-pixel overlay is future work.
* **Password-manager detection is a bounded name list**, not a claim of completeness; an unknown
  manager is not detected. Windows elevated detection uses `TokenElevation`; macOS has no integrity
  level and uses a signal-0 probe (`EPERM` = other-user/protected). A protected process that cannot
  be opened is refused as `inaccessible`.
* **T2 focus rule**: raw input is refused unless the target (or its process) is foreground. The
  driver does not steal focus, so a headless/service session may see `computer_focus_required`.
  `SendInput` is a global desktop input path (not `PostMessage`); background delivery by message is
  deliberately not used for text because the target edit may not accept synthetic characters.
* **Effect verification is a bounded tree/value poll** (500 ms), not a transaction. A slow
  application can report `effect_verified:false` for an action that lands later; the receipt says so
  and the next observation shows the truth.
* **Screenshot previews are retained in the response only** (the engine writes the action log, not
  image files); a TTL/attachment store for screenshots is not built.
* **The capture is the Chromium proxy set** (as with the other committed captures); the real
  WebView2/WKWebView native run remains gate-4 `[NOT RUN]`.
