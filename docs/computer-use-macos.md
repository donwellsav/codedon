# Native macOS computer use (`codedon-computer`)

*App feature. Status: implemented (2026-12-03) behind the operating system's TCC grants; no release or
installer work. Windows is unchanged. The decision record — why a native module rather than embedding
Cua Driver — is [`research/remaining-alternatives.md`](research/remaining-alternatives.md) §1.*

This document is the operator/developer companion to the code: what the macOS driver does, which
permissions it needs, exactly what the CI gate can and cannot prove, how to run the ignored real-window
smoke by hand, and the honest limitations that remain.

---

## 1. What ships

`crates/computer/src/macos.rs` is a second implementation of the **same `Driver` trait** as
`src/windows.rs`. The engine (`codedond`), the ten `/v1/computer/*` routes, the ten `computer_*` MCP
tools, the Inspect UI and the receipt/audit shape are **unchanged**: the macOS driver returns the same
`Capabilities`, `WindowInfo`, `AppInfo`, `Node`, `Snapshot`, `Screenshot`, `Outcome`,
`WaitOutcome` and `Error` values, and the contract stays at schema revision 22.

| surface | macOS implementation | tier |
| --- | --- | --- |
| window inventory | `CGWindowListCopyWindowInfo` (on-screen, layer 0, non-zero bounds) joined with `NSRunningApplication` for the executable/bundle identity | T0 |
| app inventory | the window list grouped by pid | T0 |
| accessibility tree | `AXUIElementCreateApplication(pid)` → `AXWindows` → `AXChildren`, with bounded depth (48) and nodes (4000) and path ids (`0`, `0.2`, `0.2.1`) | T0 |
| window screenshot | `SCScreenshotManager` (macOS 14+, window filter) with a `CGWindowListCreateImage` fallback | T0 |
| semantic actions (invoke/toggle/set_value/select/expand/collapse/scroll) | `AXUIElementPerformAction` / `AXUIElementSetAttributeValue`, re-resolved by path | T1 |
| type text / press keys | `CGEvent`, only for an already-foreground target, behind per-call consent | T2 |
| waits | polled title / tree conditions | T0 |
| permission refusals | typed `Error::Refused` with `details.refusal = permission_accessibility` / `permission_screen_recording`, plus a status hint and a System Settings deep link | any |

Safety is the shared policy in `crates/computer/src/safety.rs`: the password-manager list is refused
for every tier, `check_target` refuses inaccessible/higher-privilege processes, T2 requires
`consent: true`, and the system-shortcut blocklist is enforced. macOS adds bundle-identifier matching
(`is_password_manager_bundle`: `com.1password.1password`, `com.bitwarden.desktop`, …) because macOS
identities are bundle ids, not `.exe` stems.

### Crates (all permissive; macOS-only target dependencies)

| crate | version | licence | use |
| --- | --- | --- | --- |
| `objc2` | 0.6.5 | MIT | Objective-C runtime, `available!` |
| `objc2-core-foundation` | 0.3.2 | `Zlib OR Apache-2.0 OR MIT` | `CFArray`/`CFDictionary`/`CFString`/`CFNumber`, `CGRect` |
| `objc2-foundation` | 0.3.2 | MIT | `NSRunningApplication` glue, `NSString`/`NSURL`/`NSArray` |
| `objc2-app-kit` | 0.3.2 | `Zlib OR Apache-2.0 OR MIT` | `NSWorkspace`, `NSRunningApplication`, the AppKit smoke window |
| `objc2-application-services` | 0.3.2 | `Zlib OR Apache-2.0 OR MIT` | the Accessibility API (`AXUIElement`, `AXValue`, `AXError`, trust checks) |
| `objc2-core-graphics` | 0.3.2 | `Zlib OR Apache-2.0 OR MIT` | `CGWindowList*`, `CGEvent`, `CGPreflightScreenCaptureAccess` |
| `objc2-screen-capture-kit` | 0.3.2 | `Zlib OR Apache-2.0 OR MIT` | `SCShareableContent`, `SCContentFilter`, `SCScreenshotManager` (macOS 14+) |
| `block2` | 0.6.2 | MIT | the ScreenCaptureKit completion handlers |

No Swift shim is compiled (so the macOS CI build needs no Xcode step), and `deny.toml` needs no change:
every crate is in an allow-listed licence family. Versions are pinned in the root
`[workspace.dependencies]` and recorded in `THIRD_PARTY.md`.

**Unsafe code** is confined to `src/macos.rs` (and the AppKit test-window helper) with the same rule as
the Windows driver: the crate opts out of the workspace `unsafe_code = "forbid"` with `deny`, every
`unsafe` block carries a `SAFETY` comment, and all public functions are safe. No AX element or
CoreFoundation pointer is stored across calls: a snapshot stores the **tree path**, and an action
re-resolves the live element, so the driver is `Send + Sync` and a stale snapshot is a typed error.

---

## 2. Permission model (TCC)

macOS gates the two capabilities on the **TCC database**, keyed by the *responsible process* and its
designated requirement:

* **Accessibility** — required for the tree and every semantic action, and for synthesising `CGEvent`
  input. Preflight: `AXIsProcessTrusted()`. A refused AX call returns `kAXErrorAPIDisabled` (-25211)
  and the driver maps it to `permission_accessibility`.
* **Screen Recording** — required for screenshots (ScreenCaptureKit and `CGWindowListCreateImage`
  alike). Preflight: `CGPreflightScreenCaptureAccess()`. A refusal maps to
  `permission_screen_recording`.

The status route (`GET /v1/computer/status` → `ComputerCapabilitiesView`, contract unchanged) carries
the state through the existing fields:

| field | macOS meaning |
| --- | --- |
| `platform` | `"macos"` |
| `driver` | `"axscreencapture"` |
| `available` | Accessibility granted (actions are the feature) |
| `tree`, `semantic_actions`, `raw_input`, `waits` | Accessibility granted |
| `screenshot` | Screen Recording granted (independent of Accessibility) |
| `reason` | when a grant is missing: the actionable hint naming System Settings, the TCC function and the deep link |

Deep links returned in the reason/refusal text:

```
x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility
x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture
```

### Identity is the app, not the path

The grants belong to the app's **designated requirement (`csreq`)**. Consequences:

* `codedond` must be launched by `codedon.app` and be signed as part of the bundle, so it inherits the
  app's TCC attribution. A **directly spawned** `codedond` (a terminal, a test runner, a helper) gets
  its own identity and the app's grants will **not** follow.
* Re-signing or ad-hoc signing a dev build creates a new identity; the old grants silently stop
  applying. This is why the manual gate must re-grant after every re-sign.
* **Never edit `TCC.db`** (system or user). It is SIP-protected, and a modified database is an
  unsupported, non-reproducible state.
* Signing/notarization is procurement item **R13** in
  [`rebuild-core-architecture.md`](rebuild-core-architecture.md): Developer ID + notarization +
  stapling must exist before a candidate can hold grants. Grant to the installed, signed app — never
  to a raw binary path.

The driver never silently prompts. It checks preflight and returns the typed refusal; the user (or a
future first-run flow) opens the named pane. macOS 15 additionally re-prompts periodically for
persistent screen capture, which is recorded as a flakiness source for long unattended runs.

---

## 3. Window inventory

`list_windows` asks CoreGraphics for **on-screen, non-desktop** windows and keeps only:

* `kCGWindowLayer == 0` (the normal application window plane — menu bars, the Dock, Control Centre,
  tooltips and wallpaper live on other layers and are not app windows);
* a non-zero `CGWindowID` and a non-empty `CGWindowBounds`;
* a non-zero owner pid.

Identity per window:

* `window_id` = the `CGWindowID` (stable for the window's lifetime), cast to the wire `i64`;
* `pid` = `kCGWindowOwnerPID`;
* `process_name` = the running application's executable file name (via `NSRunningApplication`), else
  its localized name, else `kCGWindowOwnerName`;
* `class_name` = the bundle identifier (the macOS analogue of the Win32 window class; the field is
  reused because the contract is unchanged, and the docs/UI label it as such);
* `title` = `kCGWindowName` when present; otherwise the AX window title joined by the documented
  `AXWindowNumber` attribute (only when Accessibility is granted; see §5);
* `elevated` / `accessible` = a **signal-0 probe** (`kill(pid, 0)`): `EPERM` means another user's or a
  protected process, recorded as elevated + inaccessible; `ESRCH` means gone; success means reachable.
  macOS has no integrity level, so this is the bounded analogue of the Windows token check;
* `password_manager` = the shared executable-name list **or** bundle-identifier match.

The list is capped at 512 windows and is not sorted beyond CoreGraphics' front-to-back order.

---

## 4. Screenshots

Order of attempts for `screenshot(window)`:

1. **ScreenCaptureKit** (macOS 14+, `available!(macos = 14.0)`): `SCShareableContent` → the `SCWindow`
   with the matching `CGWindowID` → `SCContentFilter(initWithDesktopIndependentWindow:)` →
   `SCScreenshotConfiguration` (cursor off, shadows/clipping ignored) →
   `SCScreenshotManager.captureScreenshotWithFilter`. The two completion handlers are chained and ran on
   ScreenCaptureKit's own queue; the blocking `screenshot` call waits on a channel with a **5 s**
   timeout.
2. **`CGWindowListCreateImage`** (deprecated in 14 but still present; the required fallback for
   macOS 12/13): `CGRectNull`, `kCGWindowListOptionIncludingWindow`, the window id,
   `BoundsIgnoreFraming | BestResolution`.

Either image is converted to a top-down RGBA8 buffer by a bounded, unit-tested pixel-layout projector
(`Bgra`/`Argb`/`Abgr`/`Rgba`/`Bgrx`/`Rgbx`, selected from the image's alpha info and byte order),
encoded with the crate's existing `png` path, capped at 24 MiB and 4096 px per dimension, and hashed
with SHA-256 exactly like Windows. Unsupported pixel formats are a typed `computer_driver_error`, not
silently wrong colours.

Honest limits:

* **Points vs pixels.** Window/AX rectangles are in screen *points*; a Retina capture is in *pixels*.
  `Screenshot.bounds` stays the logical rectangle, image width/height are the capture's pixel size.
  The UI's overlay percentages use the same rectangle as Windows.
* **Minimized, off-Space or occluded** windows are a documented gap: SCK does not list them and
  `CGWindowListCreateImage` returns no image. The refusal names that possibility.
* **Background colour of transparent windows** is composited over black in the fallback path; SCK's
  output is the window content.
* Screen Recording must be granted for **both** paths; a revoked grant is a typed refusal, not a black
  image.
* The 5 s ScreenCaptureKit timeout means a hung SCK call costs that timeout before the fallback runs.

---

## 5. Accessibility tree and semantic actions

`AXUIElementCreateApplication(pid)` → `AXWindows` (array) → the window element is joined to the
`CGWindowID` by the documented `AXWindowNumber` attribute, else by the window rectangle (±2 points),
else the single-window app fallback. The tree walks `AXChildren` with the crate's limits (default 8
levels / 800 nodes, cap 48 / 4000) and produces the same node shape as Windows:

* `role` — the AX role mapped to the stable lower-case vocabulary (`AXTextField` → `text_field`,
  `AXMenuItem` → `menu_item`, `AXStaticText` → `static_text`, …); unknown roles become `unknown` so a
  UI can never choke on one;
* `name` — `AXTitle`, else `AXDescription`, else the value for static-text-ish roles;
* `value` — the `AXValue` attribute rendered as text (string, number or boolean); text fields expose
  their contents here;
* `enabled` — `AXEnabled` (absent = enabled), `offscreen` — **a geometric projection** against the
  window rectangle (AX has no offscreen flag), unit-tested;
* `patterns` — projected from the element's real `AX*` action names and settable attributes, and only
  what `apply_action` can actually perform:
  * `invoke` — the element advertises `AXPress`;
  * `toggle` — check box/switch with `AXPress` or a settable value;
  * `set_value` — an editable text-ish role whose `AXValue` is settable;
  * `select` — a settable `AXSelected`, or a radio/tab/menu/list item with `AXPress`;
  * `expand_collapse` — `AXExpand`/`AXCollapse` or an `AXExpanded` attribute;
  * `scroll` — an `AXScroll*ByPage` action, or increment/decrement on a scroll bar/slider/scroll area;
* `bounds` — `AXPosition` + `AXSize` (points), zero/absent rectangles dropped.

Ids are the same snapshot-scoped tree paths as Windows (`0`, `0.2`, `0.2.1`). The retained snapshot
registry (16 snapshots, `snap-mac-N`) makes a stale snapshot a typed `computer_snapshot_stale`, and
every action re-resolves the element from the window element, never from a held pointer.

Actions map to the AX API: `AXPress` (invoke, toggle fallback, select fallback), `AXUIElementSetAttributeValue`
on `AXValue` (set_value), `AXSelected` (select), `AXExpand`/`AXCollapse` or `AXExpanded` (expand/collapse),
and the page-scroll/increment actions (scroll). A read-only value is `computer_refused` (`read_only`); a
pattern that is not actually supported is `computer_action_unsupported`. `effect_verified` means a
readable element signature (role/name/value/enabled/selected/expanded) changed within 500 ms — "the call
returned" is never reported as verified.

### Title availability (the practical TCC interaction)

Without Screen Recording, macOS withholds `kCGWindowName` from the window list. The driver therefore
falls back to the AX window title, which needs Accessibility — so:

* Accessibility + Screen Recording → real window titles;
* Accessibility only → AX titles (slightly slower: one `AXWindows` read per pid, cached per list call);
* neither → windows are still listed with an **empty title** (the UI shows the process name) rather
  than hiding every window. This is a deliberate difference from the Windows driver, which filters
  untitled windows.

`WaitFor::WindowTitle` needs a non-empty title (either grant); `Text`/`Enabled` waits need Accessibility.

---

## 6. Testing, CI and the manual TCC gate

### What runs automatically

| test | what it proves | where |
| --- | --- | --- |
| unit tests in `src/macos.rs` | role mapping, pattern projection, off-screen projection, pixel-layout selection, the shared-vocabulary→`CGKeyCode` table, the AX attribute spellings | macOS CI |
| `tests/macos_platform.rs` | the driver reports `platform: "macos"`, `driver: "axscreencapture"`, its capability flags **agree with the actual TCC state**, a missing grant yields a typed actionable refusal (`computer_refused` + `Privacy_Accessibility` + `-25211`), `list_windows` works without a grant, consent is refused before permissions | macOS CI (`macos-14`) |
| `cargo clippy -p codedon-computer --all-targets --locked -- -D warnings` | the module is warning-clean on the target it ships on | macOS CI |
| `tests/unsupported_platform.rs` | Linux/other platforms still return the typed unsupported | non-Windows, non-macOS CI |
| `tests/windows_smoke.rs` | the Windows driver is unchanged | Windows CI |

The dedicated CI job is **`computer-macos`** in `.github/workflows/ci.yml` (runs-on `macos-14`). It
deliberately does **not** automate TCC.

### Why CI cannot run the real-window smoke

GitHub-hosted macOS runners cannot grant Accessibility or Screen Recording: SIP is on, `TCC.db` is
protected, and the runner never launches a signed, notarized candidate that could own a `csreq` grant.
The permission-requiring proof is therefore `crates/computer/tests/macos_smoke.rs`, marked
`#[ignore = "manual TCC gate: …"]`. It is still compiled and listed in CI (the job asserts it is
registered), so it cannot rot silently.

### The manual gate (run on a logged-in developer Mac)

Prerequisites: a logged-in GUI session; Accessibility **and** Screen Recording granted to the process
running the test binary — for product verification, launch through the signed `codedon.app` and use the
engine it spawns, not a terminal-invoked `codedond`.

1. Grant the permissions, then re-grant after any re-sign (a new `csreq` means new grants).
2. Run:

   ```sh
   cargo test -p codedon-computer --test macos_smoke -- --ignored --nocapture
   ```

3. Expected result: the test spawns the AppKit helper window (`cargo` builds
   `computer-test-window`), finds it through CoreGraphics, snapshots the AX tree (a text field and a
   button), captures two screenshots with identical SHA-256, sets the text field's value and reads it
   back, proves the `Alt+F4` system-shortcut and stale-snapshot refusals, optionally types text (a
   `computer_focus_required` refusal is an accepted honest outcome in a remote session), invokes the
   button, and the helper exits 0.
4. If either grant is missing the test prints the exact System Settings pane + deep link and returns
   without a red failure — the honest skip the CI runner would otherwise produce as a fake pass.
5. Record the evidence (capture digest, platform version, `csreq` used) with the gate notes; the
   `[NOT RUN]` marker in [`PARITY.md`](PARITY.md)/[`PARITY-GAPS.md`](PARITY-GAPS.md) must move only when
   a real signed candidate has run.

---

## 7. Known gaps and limits (honest list)

* **Runtime floor.** The app targets macOS 12+ (Tauri/WebView floor). The Accessibility,
  `CGWindowList*`, `CGEvent` and `CGPreflightScreenCaptureAccess` paths exist from 10.15; the
  ScreenCaptureKit screenshot path is gated on macOS 14+ at runtime and falls back to
  `CGWindowListCreateImage` on 12/13. 10.15–11 is not tested by this repository's CI matrix.
* **Automated macOS gate**: blocked on a signed/notarized candidate (R13) plus a self-hosted logged-in
  Mac or a Lume/VM seed with TCC pre-granted for the exact `csreq`. Hosted CI cannot do it.
* **Elevation is a probe, not a token**: macOS has no `TokenElevation`; the driver refuses processes
  `kill(pid, 0)` reports `EPERM` for (other users/protected), which covers root daemons but is a
  heuristic. Password managers are the shared bounded list plus bundle-id matching — an unknown
  manager is not detected.
* **Minimized/off-Space windows** are not listed as shareable and not capturable; the refusal says so.
  Restoring a window is not offered.
* **Non-zero window layers are skipped** (panels, HUDs, tooltips). Some apps put real controls in
  utility panels; that surface is out of scope for v1.
* **AX `AXWindowNumber` is not a generated constant** (nor are the other `AX*` attribute names): the
  `objc2-application-services` 0.3.2 binding has the functions but not the CFString constants, so the
  driver builds the documented spellings itself. A wrong name would show up as "attribute absent".
* **No offscreen flag, no hit-testing/vision**: offscreen is geometry; there is no screenshot
  grounding/vision model and no coordinate-click surface — only the same T0/T1/T2 vocabulary as Windows.
* **ScreenCaptureKit is asynchronous**; the driver blocks with a bounded timeout and then falls back.
  A screen-capture failure is reported, never a fabricated image.
* **No background delivery**: T2 input uses the global `CGEvent` HID path and refuses unless the target
  is already frontmost; the driver never steals focus. Same policy as Windows.
* **`Insert`** has no native macOS key; the shared vocabulary maps it to the Help key (114) rather than
  dropping it silently. The inverse mapping table is unit-tested.
* **No `Vision`/`Accessibility` observer stream**: waits are polls (60 ms), same as Windows.
* **Real signed-candidate run `[NOT RUN]`** on this host: no macOS hardware/credentials here. The code
  is cross-compiled and cross-linted for `aarch64-apple-darwin` and the pure/contract tests run in CI on
  `macos-14`; the manual gate above is the step that moves this marker.

---

## 8. Verification commands

```sh
# macOS (on a Mac):
cargo fmt -p codedon-computer --check
cargo clippy -p codedon-computer --all-targets --locked -- -D warnings
cargo test -p codedon-computer --locked
cargo test -p codedon-computer --test macos_smoke -- --ignored --nocapture   # manual TCC gate

# Any host (cross-target typecheck/lint of the macOS module, no linking):
cargo clippy -p codedon-computer --target aarch64-apple-darwin --all-targets -- -D warnings

# Windows (unchanged):
cargo test -p codedon-computer --locked
```

The `/v1/computer/status`, tree, screenshot, action, type, key, wait and audit contracts are covered by
the engine's existing tests with the fake driver; the macOS driver reuses the same `Driver` values, so
no contract golden changed.
