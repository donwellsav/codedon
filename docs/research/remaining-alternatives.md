# Remaining alternatives: macOS computer use, minimap, LSP depth, terminal fallback, toast proof, adapter install, classifier scan

*2026-12-03. Scope: the seven features still named as blocked/missing in `docs/PARITY-GAPS.md`,
`docs/gaps-*.md`, `docs/computer-use-app.md` §8 and `docs/research/step-*.md`. Every version, date
and licence below was read from crates.io / npm / PyPI / the GitHub API on **2026-12-03**; repo
facts cite the file and line. No product code was changed for this note — it is a decision input.

**Licence rule already enforced by the tree** (`deny.toml`): allow-list `MIT`, `Apache-2.0`,
`BSD-2/3-Clause`, `ISC`, `Zlib`, `Unlicense`, `0BSD`, `MIT-0`; everything else is denied by
absence, and `cua-perception` (AGPL-3.0-only), `cua-spaces` (FSL-1.1-MIT), `birdcage` (GPL) and
`nucleo*` (MPL) are additionally banned **by name**. Nothing recommended below needs a new licence
family, and the three Rust additions are already in `Cargo.lock` or in the shell's lock, so the
licence gate stays a no-op.

> **Worktree note (uncommitted changes were present while this was written).** `git status` at
> 2026-12-03 showed in-flight edits to `crates/core/src/secret.rs` (a one-pass Aho-Corasick
> classifier — §7's recommendation), `crates/api/src/lsp.rs`/`routes.rs`/`bindings.rs` and
> `crates/engine` (schema revision 23: `/v1/lsp/code_lenses`, `/execute_command`,
> `/diagnostics`, workspace-scoped config — §3's engine side). Those are *someone else's* work in
> progress, not part of this note. Treat §3/§7 as the rationale and the guardrail list to review that
> work against, not as instructions to start from scratch; the remaining UI and test work is what
> §3/§7 describe.

| need | live options (version · licence · maintenance) | recommendation |
| --- | --- | --- |
| **1. macOS computer use** | **native module in `codedon-computer`**: `objc2` 0.6.5 MIT; `objc2-app-kit` / `objc2-application-services` / `objc2-screen-capture-kit` / `objc2-core-graphics` 0.3.2, `Zlib OR Apache-2.0 OR MIT`; pure Rust, no Swift build. **Embed Cua Driver**: MIT, but `cua-driver-rs-v0.73.0` is **prerelease**, 45–72 MB, ships daily; embedding contract says the *app that owns TCC grants* must spawn it. **Orca helpers** MIT (reference only). | **Native macOS driver module** (`src/macos.rs`, same `Driver` trait). Cua Driver only as an **external MCP server the user installs** (detected, never bundled), same shape as the agent MCP wiring. |
| **2. Editor minimap** | `@replit/codemirror-minimap` 0.5.2 MIT, **last publish 2023-12-12**, repo 73★, 10 open issues, last commit 2024-01-16, canvas + `crelt` + second render loop. `codemirror-minimap` 1.0.6 MIT is **CM5-only** (peer `>=5.15`). `@oeyoews/…` 0.5.3 is the same lineage (2024-01). | **First-party canvas minimap, ~250 LOC, no dependency.** Monochrome density rows + viewport overlay + click/drag, `aria-hidden`, one rAF-throttled redraw. Keep the plugin only as a visual reference. |
| **3. LSP code lens / signature help / pull diagnostics** | `@codemirror/lsp-client` 6.3.1 MIT (2026-11-16) — active, but owns the transport, **has no code lens** and **removed pull diagnostics** from its capabilities; no CM6 codelens/signature package exists on npm. Engine already answers `codeLens` and signature help; `CodeLens` parsing already exists in `crates/lsp/src/features.rs`. | **First-party, no new dependency**: paint lenses with `Decoration.widget`, signature tooltip from the existing route, add `textDocument/diagnostic` capability + route for pull. `executeCommand` stays a **separate opt-in decision**. |
| **4. In-process terminal fallback** | `portable-pty` 0.9.0 MIT (2025-02-11, no release in 22 months) — the shell-side PTY; `alacritty_terminal` 0.26.0 Apache-2.0 is the *daemon's* headless grid and must not move into the webview. Patterns: Zync (Tauri + xterm.js 6 + portable-pty), runebook #69 (spawn/write/resize/kill commands), wezterm. | **Shell-side `portable-pty` fallback only** (xterm.js stays the only grid), explicitly labelled non-durable, shown only when the daemon is unavailable; no reattach/restore claims. Needs an explicit decision record because B8.2 §2 currently rules it out. |
| **5. Real Windows toast proof** | Playwright bridge proves only the IPC call. WDIO/tauri-driver drives the webview and still cannot see the OS surface. **UIA observer via `codedon-computer`** (`ShellExperienceHost.exe` / `Windows.UI.Core.CoreWindow` / "New notification") + `ToastNotificationManager.History` as a secondary check; documented `SHQueryUserNotificationState` as precondition (Orca's MIT `native/windows-notifications` shows why Focus Assist must be checked). | **No WDIO.** An ignored Windows test spawns the **installed** build with a hidden `--notify-smoke`, observes the toast through the product's own UIA driver, screenshots it, and skips with a typed reason when notifications are suppressed. |
| **6. LLDB/codelldb/DAP adapter install** | **codelldb** v1.12.3 MIT (2026-08-23; GitHub asset `sha256`, 45–56 MB VSIX, bundles LLVM = Apache-2.0 WITH LLVM-exception). **dlv** v1.27.2 MIT (2026-09-09; tarballs + `checksums.txt` + cosign sig/cert). **netcoredbg** 3.2.0-1092 MIT (2026-06-25; ~3.4 MB). **debugpy** 1.8.22 MIT (2026-09-15, PyPI, Python ≥3.10). **lldb-dap**: only inside LLVM 23.1.7 (2026-12-02; Linux X64 2.0 GB, Windows MSI 640 MB, **no macOS asset**). | **Yes, install per-user, opt-in, digest-pinned, never bundled** — in the **shell**, which already has `reqwest` 0.13.5, `tar` 0.4.46, `flate2` 1.1.11 and `zip` 9.9.0 (MIT) in its lock. **lldb-dap stays detect-only** with install hints. |
| **7. Apply-perf residual (classifier)** | **`aho-corasick` 1.1.5** `Unlicense OR MIT` (2026-08-03) — already in `Cargo.lock` via `regex 1.13.2`, so a direct dep adds **zero graph**. `regex::RegexSet` 1.13.2 MIT/Apache — one pass but one automaton and no lookaround. `memchr` 2.8.3 Unlicense/MIT for the two PEM needles. | **One `aho-corasick` pass** over the existing 256 KiB window, then the existing first-party boundary/precedence validation; entropy rule unchanged. Removes ~20 full scans per body. |

---

## 1. macOS computer use: native module vs Cua Driver

### What exists in the tree

`codedon-computer` is a real driver, not a stub: `crates/computer/src/lib.rs` defines a platform
`Driver` trait (`capabilities`, `list_windows`, `list_apps`, `snapshot`, `screenshot`, `action`,
`type_text`, `press_keys`, `wait`), a typed `Error → code()` vocabulary (`computer_unavailable`,
`computer_window_not_found`, `computer_snapshot_stale`, `computer_focus_required`,
`computer_consent_required`, …), and a `#[cfg(windows)]` implementation with a real Win32 test
window. A macOS driver reuses that vocabulary unchanged and adds a permission refusal where AX is
disabled (`kAXErrorAPIDisabled`). Non-Windows builds go through
`unsupported::UnsupportedDriver` (lib.rs:645-651). The driver runs **inside `codedond`**
(`crates/engine/Cargo.toml` depends on `codedon-computer`), and `codedond` is copied into
`$INSTDIR` and spawned by the shell (`apps/codedon/src-tauri/src/runtime.rs`,
`app.rs` `--engine-bin`). That process topology is the TCC design constraint (see below).

### Crates (2026-12-03)

| crate | version · date | licence | role |
| --- | --- | --- | --- |
| `objc2` | 0.6.5 · 2026-10-05 | MIT | runtime, `msg_send!` |
| `objc2-foundation` | 0.3.2 · 2025-10-04 | MIT | `CFArray`/`NSString`/`NSRunningApplication` glue |
| `objc2-app-kit` | 0.3.2 · 2025-10-04 | `Zlib OR Apache-2.0 OR MIT` | `NSWorkspace`, `NSRunningApplication`, `NSScreen`, `NSAccessibility*`, test window |
| `objc2-application-services` | 0.3.2 · 2025-10-04 | `Zlib OR Apache-2.0 OR MIT` | **AX**: `AXUIElementCreateApplication`, `AXUIElementCopyAttributeValue`, `AXUIElementPerformAction`, `AXIsProcessTrustedWithOptions`, `kAXTrustedCheckOptionPrompt` (all present in its docs build) |
| `objc2-core-foundation` | 0.3.2 | `Zlib OR Apache-2.0 OR MIT` | already in `Cargo.lock` and `THIRD_PARTY.md` |
| `objc2-core-graphics` | 0.3.2 · 2025-10-04 | `Zlib OR Apache-2.0 OR MIT` | `CGWindowListCopyWindowInfo`, `CGWindowListCreateImage`, `CGPreflight/RequestScreenCaptureAccess` |
| `objc2-screen-capture-kit` | 0.3.2 · 2025-10-04 | `Zlib OR Apache-2.0 OR MIT` | `SCShareableContent`, `SCScreenshotManager` (macOS 14+), `SCStream` (13+) — **pure Rust bindings, no Swift build** |
| `screencapturekit` | 12.0.1 · 2026-12-02 | MIT OR Apache-2.0 | safe wrapper (macOS 12.3+); compiles a Swift shim (13 `.swift` files), so the macOS CI build needs Xcode — only if streaming is needed |
| `dispatch2` / `block2` | 0.3.1 · 2026-02-26 / 0.6.2 · 2025-10-04 | `Zlib OR Apache-2.0 OR MIT` / MIT | SCK block callbacks |
| `accessibility` / `accessibility-sys` | 0.2.0 · 2025-03-22 | MIT / Apache-2.0 | thin, 14 months stale; **not needed** — `objc2-application-services` covers it |
| `core-graphics` | 0.25.0 · 2025-05-27 | MIT OR Apache-2.0 | older servo FFI; superseded by `objc2-core-graphics` |

All are in the existing allow-list families; the `objc2-*` family is already partly in the lock and
`THIRD_PARTY.md` (via `security-framework`), so this is an incremental, auditable addition.

### GitHub apps

| project | licence · activity | shape | verdict |
| --- | --- | --- | --- |
| [trycua/cua](https://github.com/trycua/cua) — Cua Driver | **MIT**; 33,952★; pushed 2026-12-03 | `libs/cua-driver`, Rust, MCP over stdio, macOS AX + ScreenCaptureKit; releases `cua-driver-rs-v0.73.0` (2026-12-03) are **`prerelease: true`**, several per day; darwin-arm64 71.9 MB, darwin-universal-binary 45.0 MB, npm `trycua-cua-driver-*`, Python wheels, `SHA256SUMS` + sigstore | **external MCP only.** Driver core is MIT, but `cua-perception` is AGPL-3.0-only (its README says so) and `cua-spaces` is FSL; both are already banned in `deny.toml`. The README's macOS identity section is the blocker for embedding: standalone `CuaDriver.app`, `--direct` uses the spawner's TCC, and the embedded host must be spawned by **the app that owns the grants** — "A gateway, terminal, or unrelated helper must not spawn the daemon on the app's behalf", and a raw `cua-driver serve` outside the app is unsupported. `codedond` is exactly that helper, so embedding it in the engine is the unsupported shape. |
| [tropeai/trope-cua](https://github.com/tropeai/trope-cua) | **MIT**; 31★; created 2026-04-25, pushed 2026-07-21 (stale) | Swift, Windows/macOS background driver, MCP | watch; v0.1-era, too small to depend on |
| [Hutusion/dsh-cua](https://github.com/Hutusion/dsh-cua) | **MIT**; 9★; pushed 2026-11-21 | Python, UIA-first, Windows-only | not a macOS path; useful design reference for receipts/arbitration |
| [stablyai/orca](https://github.com/stablyai/orca) | **MIT**; 153,631★; pushed 2026-12-03 | `native/computer-use-macos`, `native/computer-use-windows`, `native/computer-use-linux` | reference implementation for AX tree shape and TCC handling; not a shippable dependency |
| dsh-cua (Windows-only) | see above | — | explicit non-candidate for macOS |

### Recommendation: native module in `codedon-computer`

1. **It keeps the product-shaped parts** we already own: the `Driver` trait, safety tiers T0/T1/T2,
   snapshot re-resolution by path (never a held AX/COM pointer across calls), receipts, and the
   engine's typed errors. Embedding Cua means a second tool vocabulary and a second evidence model.
2. **No new runtime, installer or update channel.** A 45–72 MB prerelease binary with
   multiple releases a day is not a base to embed in a signed, notarized app.
3. **TCC attribution works only if the owning app is the responsible process.** `codedond` is
   bundled in `codedon.app` and launched by it, so the child inherits the app's TCC attribution —
   but only when it is launched by the app and signed as part of the bundle. That is the topology we
   already ship on Windows.
4. **Permissive, and mostly already compiled.** `objc2-*` is pure Rust (no Swift shim) and the
   family is already in the lock/third-party table; `deny.toml` stays green.

Cua Driver remains a legitimate **optional external backend**: user installs `CuaDriver.app`, grants
TCC to it, and wires `cua-driver mcp` into codedon's existing MCP server configuration
(`--mcp-config` injection in `crates/agents`). That path never ships, links or bundles Cua code, so
the AGPL/FSL boundary stays intact. Do that only if native macOS delivery slips.

### TCC, signing and CI constraints (the real cost)

- **Identity is the app, not the path.** macOS attributes Accessibility and Screen Recording to the
  *responsible process* and its designated requirement (`csreq`). Ad-hoc or re-signed dev builds get a
  new identity, so grants silently stop applying. Cua's own harness guide says it plainly: a private
  Lume seed is granted for the **exact candidate `csreq`**, only Accessibility and Screen Capture are
  seeded, and **TCC.db must never be hand-edited** (`libs/cua-driver/docs/test-harnesses-guide.md`).
- **Accessibility**: prompt once with `AXIsProcessTrustedWithOptions(kAXTrustedCheckOptionPrompt)`;
  when not granted, AX calls return `kAXErrorAPIDisabled` (-25211) → map to a typed
  `computer_permission_denied` with the `x-apple.systempreferences:…Privacy_Accessibility` deep link.
- **Screen Recording**: `CGPreflightScreenCaptureAccess` / `CGRequestScreenCaptureAccess` (10.15+);
  ScreenCaptureKit requires the same grant. macOS 15+ re-prompts periodically for persistent capture,
  which makes unattended long-run gates flaky.
- **Signing/notarization is a procurement blocker**, already recorded as R13 in
  `docs/rebuild-core-architecture.md`: Developer ID + notarization + stapling must exist before a
  candidate can hold TCC grants. Do not grant permissions to a raw binary path.
- **CI**: GitHub-hosted macOS runners cannot grant TCC (SIP on, protected TCC.db) and never launch a
  signed, notarized candidate. The automated gate needs either a **self-hosted Mac with a logged-in
  GUI session** or a **Lume/VM seed with pre-granted TCC**. Until then the macOS computer-use gate is
  a documented manual run on a developer Mac; only `cargo check --target aarch64-apple-darwin` and
  protocol/unit tests can run in ordinary CI.
- **Runtime version floor**: `SCScreenshotManager` is macOS 14+. Keep a `CGWindowListCreateImage`
  fallback (deprecated in 14, still present) for 12/13, and refuse with a typed reason where capture
  is unavailable. Minimized/off-Space windows are a documented gap, not a hidden one.
- **Never run the engine standalone for computer use.** Launch through `codedon.app`; a directly
  spawned `codedond` gets its own TCC identity and the grants will not follow.

### Smallest viable implementation

- `crates/computer/Cargo.toml`: `[target.'cfg(target_os = "macos")'.dependencies]` for `objc2`,
  `objc2-foundation`, `objc2-app-kit` (`NSAccessibility`, `NSWorkspace`, `NSRunningApplication`,
  `NSScreen`, `NSApplication`), `objc2-application-services` (`AXUIElement`, `AXValue`,
  `AX*Constants`, `HIServices`), `objc2-core-foundation`, `objc2-core-graphics`,
  `objc2-screen-capture-kit` (`SCShareableContent`, `SCScreenshotManager`, `SCStream`), `block2`,
  `dispatch2`.
- `crates/computer/src/macos.rs` (~1,200–1,800 LOC): `MacosDriver` implements `Driver`.
  `list_windows` from `CGWindowListCopyWindowInfo` (window number, pid, bounds, layer, alpha) joined
  with `NSRunningApplication` (name, bundle id) and AX title; `list_apps` group by pid;
  `snapshot` walks `kAXChildrenAttribute` with the same 48-depth/4,000-node caps and maps AX roles to
  the existing role strings; `screenshot` uses `SCScreenshotManager` (14+) or `CGWindowListCreateImage`
  (12–13), draws the `CGImage` into a `CGBitmapContext`, encodes with the existing `png` crate and
  computes the same SHA-256; `action` re-resolves the path and uses `AXUIElementPerformAction`
  (`invoke`) / `AXUIElementSetAttributeValue` (`set_value`) and re-reads for `effect_verified`;
  `type_text`/`press_keys` require the target pid to be `NSWorkspace.frontmostApplication` (else
  `FocusRequired`) and use `CGEvent` with `CGEventKeyboardSetUnicodeString`; `wait` polls the tree.
- `crates/computer/src/bin/test_window.rs`: `#[cfg(target_os = "macos")]` AppKit window with a label,
  an `NSTextField` and an `NSButton` — the direct analogue of the Win32 helper, so the same
  "real-window smoke, no PowerShell, no admin" test shape works.
- Tests: `cargo test -p codedon-computer` (macOS) runs the AppKit smoke; `unsupported_platform`
  keeps Linux typed; capability/refusal unit tests unchanged. `docs/computer-use-app.md` §7/§8 and
  the parity matrix gain a macOS row.

**Cost:** ~1–2 focused weeks plus the signing/notary and one seeded Mac runner. **Not blocked to
build; blocked to *gate* automatically** (§9).

---

## 2. Editor minimap

### Options

| option | version · date | licence | maintenance signal | verdict |
| --- | --- | --- | --- | --- |
| `@replit/codemirror-minimap` | 0.5.2 · **2023-12-12** | MIT | repo 73★, 10 open issues, **last commit 2024-01-16**; used by Replit; canvas; deps `crelt` + CM peers `^6.21.3`; inserts a `<canvas>` next to `contentDOM`, reads `scrollDOM`, rAF on updates | works, but 3 years without a release against CM `6.44.2`; a dependency + per-pane canvas loop for a decorative surface; no a11y story |
| `codemirror-minimap` | 1.0.6 · 2020-08-27 | MIT | dead; `peer codemirror >=5.15` | **CM5 only — reject** |
| `@oeyoews/codemirror-minimap` | 0.5.3 · 2024-01-16 | MIT | fork of the Replit one, one publish | no advantage |
| first-party canvas | — | our MIT/Apache | ours | **recommended** |

### Recommendation: a small first-party canvas minimap

B8.6's recorded reason for dropping it ("no CM core minimap; a canvas dependency + a second render
loop + a new a11y surface") is correct for a dependency, but the smallest first-party version removes
the two real objections: it adds **no dependency**, and the minimap is `aria-hidden` decoration with
**no keyboard/focus surface** (the editor's own line numbers, outline and Problems panel remain the
accessible overview).

Smallest viable (`apps/codedon/src/lib/editor/minimap.ts`, ~250 LOC; wired in
`src/lib/editor/extensions.ts` and `Editor.tsx`):

- A `ViewPlugin` creates one `<canvas class="cm-minimap">`, absolutely positioned on the pane's right
  edge (width from a CSS variable, 64–80 px), `role="presentation" aria-hidden="true"`.
- Redraw on `u.docChanged || u.viewportChanged`, coalesced into one `requestAnimationFrame`; a second
  update before the frame cancels the pending redraw. Cap work at one pass over the document's lines
  (current editor docs are small; skip > 2 MB and say so in the settings hint).
- Draw `height` buckets: for each bucket, `ceil(lineCount/height)` lines → a 1–2 px row whose x-extent
  is the non-whitespace width and whose colour is a fixed mono tone (v1: no token colours — no
  `highlightTree` per keystroke; token colour is a later, separately measured step).
- Viewport overlay rectangle from `view.scrollDOM.scrollTop/clientHeight/scrollHeight`; click/drag maps
  `y → line` by fraction and dispatches `EditorSelection.cursor` + `scrollIntoView`.
- A Settings toggle (`lib/model/settings.ts`) default **on** for T1 documents, persisted in the
  settings record; the parity capture `ide-highlights.png` then shows the restored minimap.
- Tests: unit tests for the bucket projection (line ranges, single-line docs, trailing empty line);
  Playwright asserts the canvas exists, the overlay moves after a scroll, a click moves the caret, axe
  stays 0, and the Settings toggle persists; refresh `docs/evidence/b8.3-b8.6/ide-highlights.png`.

---

## 3. LSP code lens, signature help and pull diagnostics

### What is already there

> Worktree note: the engine side — `/v1/lsp/code_lenses` (with command resolution),
> `/v1/lsp/execute_command` (one allowlisted command), `/v1/lsp/diagnostics` and the workspace-scope
> config layer — is in flight in the uncommitted tree (schema revision 23). The editor surfaces below
> are the remaining work.

- `codeLens` is answered by the engine's generic request table, and lenses are already parsed:
  `crates/lsp/src/features.rs` unit-tests code lenses; the client advertises `codeLens`
  (`crates/lsp/src/client.rs:649`). **Only the UI is missing** (`docs/gaps-lsp.md` §3/§6 item 1).
- Signature help: the engine verb exists (`client.rs:625` advertises `signatureHelp`); **only the
  editor surface is missing** (§6 item 5).
- Pull diagnostics: absent. The client advertises push diagnostics only; `textDocument/diagnostic`
  is not negotiated (`docs/gaps-lsp.md` §6 item 6).

### Options

| option | licence · date | fit |
| --- | --- | --- |
| first-party overlays (recommended) | our code, no dep | Fits the engine-mediated LSP contract (server processes are pooled by `codedon-lsp`, routes are contract-tested, T1-only rule, preview/apply boundary for edits) |
| `@codemirror/lsp-client` 6.3.1 | MIT · 2026-11-16 | Active, but it **owns the transport** (WebSocket/direct to a server), so it would bypass the engine's LSP route/contract/receipts and duplicate `codedon-lsp`'s pool. It also has **no code lens**, and its CHANGELOG says diagnostics were *removed* from declared capabilities "since that relates to *pull* diagnostics"; it does implement signature help and `serverDiagnostics` (push). Use as a **UI reference only**. |
| community packages | — | no maintained CM6 codelens/signature-help package exists on npm (search 2026-12-03) |

### Recommendation and smallest viable implementation

No new dependency. Three small, independent surfaces:

1. **Code lens paint (read-only).** Extend `apps/codedon/src/components/editor/lspExtensions.ts`
   with a `StateField<CodeLens[]>` + `ViewPlugin` that fetches `textDocument/codeLens` through the
   existing shell command on document open/save (`on save` refresh is enough; no polling), and paints
   each lens as `Decoration.widget` at the range start, as plain text with a tooltip. **Do not make it
   clickable while `workspace/executeCommand` is undecided** — a dead control is what B8.6 refused.
   When the decision lands, execute only through a per-server opt-in with a confirmation, never from a
   T2 document (the existing overlay rule).
2. **Signature help.** Trigger on `(`/`,` typed and `Mod+Shift-Space`; call the existing route; render
   through `showTooltip`/`StateField<Tooltip|null>` from `@codemirror/view` (no new dep), with the
   active parameter highlighted and the raw `Documentation` shown as plain text (markdown rendering is
   a separate, sanitised step). Dismiss on cursor move/Escape. Mirror the signature text into the
   existing `aria-live` status segment so it is not a mouse-only surface.
3. **Pull diagnostics.** Advertise `textDocument.diagnostic` in `client.rs`'s `initialize`
   (`diagnosticProvider { interFileDependencies: true, workspaceDiagnostics: false }` — or read the
   server's `diagnosticProvider`), add the route (the generic LSP request table can carry
   `textDocument/diagnostic` if `LspRequest` is method-generic; otherwise one typed route), call it on
   open/save and on `workspace/diagnostic/refresh`; merge results into the existing Problems model
   with a `source: push|pull` field. Contract revision bump + goldens + a fake-server case for a
   pull-only server.

Tests: extend `crates/lsp/tests/fake_matrix.rs` (lens/signature/pull result shapes, UTF-16 + UTF-8),
`crates/dap`-style route tests in `codedond --test index_lsp`, Vitest projections, Playwright
keyboard path + axe 0, and the existing real-server matrix unchanged. Cost: days, not weeks.

---

## 4. In-process terminal fallback

### Context

`docs/gaps-terminal.md` §6 deliberately chose "actionable failure + one-click daemon start" over an
in-process PTY, because a second PTY would carry different durability/snapshot/reattach semantics
(B8.2 §2). The step-9 research already names `portable-pty` 0.9.0 (MIT) as the PTY primitive and
`alacritty_terminal` 0.26.0 (Apache-2.0) as the **daemon's** headless grid, and explicitly rejects
putting the native grid in the webview (second windowing path, loses webview IME/a11y).

### Options

| option | version · licence | verdict |
| --- | --- | --- |
| shell-side `portable-pty` fallback, xterm.js 6.0.0 as sole grid | 0.9.0 · MIT · 2025-02-11 (no release in 22 months) | **recommended**, with an explicit "not durable" contract |
| `alacritty_terminal` in the shell/webview | 0.26.0 · Apache-2.0 · 2026-04-06 | reject (second VT model, IME/a11y loss) |
| Ghostty `libghostty-vt` | MIT · Zig build | reject (step-9 already rejected; build/toolchain, third model) |
| keep failure-only | — | remains the fallback if the architecture decision says no second path |

Patterns to copy: Zync's `docs/TERMINAL.md` (Tauri + xterm.js 6.x + `portable-pty` for ConPTY/Unix
PTYs), runebook PR #69 (`portable-pty 0.8` + four commands: `spawn_terminal`, `write_terminal`,
`resize_terminal`, `kill_terminal`), and wezterm's `portable-pty` itself.

### Smallest viable implementation

- Shell workspace (`apps/codedon/src-tauri/Cargo.toml`): `portable-pty = "=0.9.0"` (MIT) — a shell-only
  direct dep; the PTY stays out of the engine, and the shell already owns process/OS surfaces.
- `src-tauri/src/pty.rs`: one `PtyHub { Mutex<HashMap<PaneId, PtySession>> }` (master, writer, reader
  thread, child). Reader thread copies 8 KiB chunks and emits `pty:data { id, bytes }` on the app's
  channel; commands `pty_spawn { id, shell, cwd, cols, rows }`, `pty_write { id, data }`,
  `pty_resize { id, cols, rows }`, `pty_kill { id }`, `pty_list` — the same `write/resize/kill`
  shape as the daemon contract, so the dock is unchanged. `TERM=xterm-256color`, `COLORTERM=truecolor`,
  the same env injection as the daemon (minus `CODEDON_TERMINAL_URL/TOKEN/ID`).
- UI: a `TerminalBackend` switch in the terminal component — daemon (existing) vs in-process. In-process
  binds `xterm.onData → pty_write`, `pty:data → term.write`, `FitAddon` resize → `pty_resize`, unmount →
  `pty_kill`. A persistent `role="alert"` banner says **"in-process: this session ends when the window
  closes"** and disables reattach/restore/inbox reattach for those panes. The existing one-click
  "Start terminal daemon" stays as the preferred fix; the fallback is chosen only after the daemon
  probe fails or by `CODEDON_TERMINAL_DAEMON=0`.
- Tests: an ignored Windows ConPTY smoke (spawn `cmd /c "echo hello"`, read "hello", resize, kill); a
  Playwright terminal spec with the daemon-unavailable fixture asserting the banner, typing echo and
  the absence of a reattach claim; Unix CI runs the same with `sh`.
- Risk: this is a second path (a decision, not a hidden feature); `portable-pty` is 22 months old and
  pinned; ConPTY repaints are viewport deltas (the daemon already models `conpty-viewport-v1`, the
  fallback can accept the simpler "bytes to xterm" behaviour and say so). Write a short decision record
  in `docs/DECISIONS.md` before shipping, because B8.2 §2 currently forbids it.

---

## 5. Real Windows toast verification without WDIO

### Why not WDIO

`tauri-driver`/WebdriverIO drives the **webview** over WebDriver; a toast is rendered by
`ShellExperienceHost.exe` outside the webview, so WDIO cannot see it (and Windows WebDriver adds
Signedbox/msedgedriver setup for no gain). The current Playwright bridge is correct for what it
checks — the deduped `notification_show` call — and must stay.

### Feasible verification paths

| path | what it proves | status |
| --- | --- | --- |
| UIA observer via `codedon-computer` (recommended) | a real toast window exists, its title/body match, and it can be screenshotted | Feasible today: toasts are hosted by `ShellExperienceHost.exe` in a `Windows.UI.Core.CoreWindow` titled "New notification"; the community UIA tooling reaches the text through that window's AX tree ([AutoHotkey AccViewer thread](https://www.autohotkey.com/boards/viewtopic.php?p=303526)). Our driver already has the window inventory + UIA tree + screenshot path. |
| `ToastNotificationManager.History.GetHistory(aumid)` | the toast was accepted into Action Center for that AUMID | Secondary check; requires the **installed** app's AUMID and its Start-menu shortcut; a small WinRT helper or a PowerShell `[Windows.UI.Notifications.ToastNotificationManager]` call. |
| `SHQueryUserNotificationState` precondition | whether the OS is currently suppressing notifications (Focus Assist / full-screen) | Use a **documented** `SHQueryUserNotificationState` (`QUNS_ACCEPTS_NOTIFICATIONS`), not Orca's undocumented `NtQueryWnfStateData` Quiet-Hours probe (`native/windows-notifications/src/addon.cc`, MIT), though that file is a useful reference for why the check is required. |

### The constraints that make this a gate, not a unit test

- **A dev build has no product AUMID.** `tauri-plugin-notification`'s desktop backend only calls
  `notification.app_id(identifier)` when the current directory does **not** end in `target/debug` or
  `target/release`
  ([desktop.rs](https://github.com/tauri-apps/plugins-workspace/blob/v2/plugins/notification/src/desktop.rs)
  ~L500-520), so `cargo tauri dev`/debug runs use a different (or no) identity. The real toast test must
  run the **installed NSIS build**, whose Start-menu shortcut carries the AUMID; an unregistered AUMID
  silently fails or produces `ERROR_NOT_FOUND` (the per-app notification profile may not exist yet —
  a known first-toast failure mode reported in the wild).
- **A toast lives ~5 s** and can be suppressed by Focus Assist, per-app notification settings, or a
  non-interactive session. The gate must poll fast, record `SHQueryUserNotificationState`, and
  **skip with the typed reason** rather than fail-red when suppressed.
- **Only a real desktop session renders it.** GitHub-hosted Windows runners are not a reliable toast
  surface; today this is a local/self-hosted gate, exactly like the existing gate-4 `[NOT RUN]` items.

### Smallest viable implementation

1. A hidden argument in the shell's argument parser (`apps/codedon/src-tauri/src/app.rs`, next to
   `--engine-bin`): `--notify-smoke "<title>|<body>"` — after setup, call the **same** notification
   path as the `notification_show` command, print the result, exit 0/2. No new command, no new
   capability.
2. An ignored root-workspace test `crates/computer/tests/windows_toast.rs`, gated on
   `CODEDON_TOAST_GATE=1`: locate the installed `codedon.exe` (env or standard install dir), spawn it
   with `--notify-smoke`, then poll `codedon_computer::driver()` for a `ShellExperienceHost.exe`
   window titled "New notification" within ~5 s, assert the expected title/body appear in the UIA
   text, write `docs/evidence/<gate>/ide-toast.png` + `.aria.txt`, then assert exactly one toast for
   one raise (the dedupe IPC test remains in Playwright). Before spawning, call
   `SHQueryUserNotificationState` and `ttl`-skip with `notifications_suppressed` when it does not
   accept.
3. Keep the Playwright dedupe test and the in-panel live-region assertion unchanged; update
   `docs/parity/WEBVIEW-A11Y.md` gate 4 from `[NOT RUN]` to "runs on an installed build with a real
   desktop; skipped with reason elsewhere".

---

## 6. LLDB / codelldb / DAP adapter install

The tree's rule is **"detected, never bundled"** (`docs/research/step-8-index-lsp-dap.md` §3, E6;
`crates/dap` registry with install hints). That stays. The question is only whether codedon may
**fetch** an adapter into the user's data directory on request.

### Adapter facts (2026-12-03)

| adapter | release | licence | artifact | installable? |
| --- | --- | --- | --- | --- |
| **codelldb** | v1.12.3 · 2026-08-23 | MIT (bundled LLDB: Apache-2.0 WITH LLVM-exception) | per-platform `.vsix` (zip): win32-x64 50,943,475 B; darwin-arm64 45,390,048 B; darwin-x64 47,735,596 B; linux-x64 55,571,094 B; each with GitHub asset `sha256` digest | **yes** — download zip, verify digest, extract `extension/adapter/*` |
| **dlv** | v1.27.2 · 2026-09-09 | MIT | per-platform `.tar.gz` + `checksums.txt` + cosign `.sig`/`.cert` (Windows amd64 12,410,128 B) | **yes** — tarball, checksum, `chmod +x` |
| **netcoredbg** | 3.2.0-1092 · 2026-06-25 | MIT | `netcoredbg-win64.zip` 3,524,161 B, `netcoredbg-osx-arm64.zip` 3,389,504 B, linux tar.gz | **yes** — zip/tar, digest |
| **debugpy** | 1.8.22 · 2026-09-15 | MIT | PyPI wheels (Python ≥3.10) | **yes** — `python -m pip install --target <data>/adapters/debugpy` (pinned version; no admin) |
| **lldb-dap** | LLVM 23.1.7 · 2026-12-02 | Apache-2.0 WITH LLVM-exception | only inside LLVM: Linux X64 2,014,889,512 B xz (1,201,033,408 zst), win64 MSI 639,592,177 B, **no macOS asset** | **no** — detection only (PATH, `llvm-*/bin`, `xcrun -f lldb-dap`, VS Code LLVM extension dir); hints: `xcode-select --install`, `brew install llvm`, `winget install LLVM.LLVM`, distro package |

**Distribution limits** are not licence limits (all five are permissive; the LLVM exception permits
redistribution with notices) but product/practical ones: 45–56 MB per platform, macOS Gatekeeper
quarantine and the debugging entitlement (`com.apple.security.cs.debugger` / `get-task-allow` or
DevToolsSecurity — install does not grant it, so codelldb *attach* can still fail and must stay a typed,
actionable state), Windows AV/SmartScreen noise, GitHub rate limits (download via pinned
`browser_download_url` + digest, **not** by querying the API at runtime), and the E6 rule that the
installer never carries an adapter.

### Recommendation: yes, self-install — in the shell, opt-in, digest-pinned

The shell already has everything needed in its lock, so this adds **no new HTTP/archive stack**:
`reqwest 0.13.5` (pinned, rustls), `tar 0.4.46`, `flate2 1.1.11`, `zip 9.9.0` (MIT) — all present via
the updater/bundler path (`apps/codedon/src-tauri/Cargo.lock`). Doing it in the shell also keeps the
engine free of an HTTP client (it only has loopback `hyper`) and matches how the updater already
downloads and installs verified artifacts.

Smallest viable implementation:

- `crates/dap`: add `InstallSpec { url, sha256, archive: Zip | TarGz, members: &[&str], chmod: bool,
  notices: &[&str] }` to the registry rows (codelldb/dlv/netcoredbg; debugpy uses a pip spec). Keep
  the probe chain and add `<data>/adapters/<id>/<version>/` to it so a fetched adapter is detected
  exactly like a user-configured one.
- Shell: `adapter_install { id }` / `adapter_remove { id }` + `adapter_manifest` commands in
  `src-tauri/src/commands/`; download to a temp file, verify SHA-256 **before** extracting (stream to
  the hash, then extract), extract with restrictions (reject `..`/absolute members), write
  `manifest.json` (id, version, URL, digest, licence text, install time), `chmod` on Unix, then
  probe and report the exact adapter path. Progress through the existing job-style events; a second
  install returns `adapter_ready` like the agents adapter job does.
- UI: the existing DAP "adapter missing" state gains an **Install…** button (disabled with the reason
  when the network/host cannot), a consent line naming the URL, size, digest and licence, and a
  Remove action; `debugpy` additionally requires a detected Python and shows its version.
- Tests: a hermetic fake HTTP server serving a tiny zip/tar with a stub adapter (spawn/write/verify/
  extract/probe, digest mismatch refused, traversal member refused, reinstall idempotent); an ignored
  opt-in real-network test per adapter; the existing `not_installed` states keep their searched paths.
- codelldb's macOS attach limitation stays documented (`docs/gaps-dap.md` §5.4 and R-B4-5/R-B4-13):
  installing the adapter is not the same as being allowed to attach.

---

## 7. Apply-perf residual: one-pass classifier scan

`docs/gaps-perf.md` §1.4: the apply still classifies every staged body with ~20 `str::find` prefix
scans (≈9 s CPU for 2,000 × 64 KiB on the measured host), after the double read/hash was removed.
The fix direction named there is "a single byte pass that collects which rule groups matched, then
evaluate them in the existing precedence".

> Worktree note: the uncommitted tree already contains this shape in `crates/core/src/secret.rs`
> (`AhoCorasickBuilder … MatchKind::Standard`, `find_overlapping_iter`, per-prefix occurrence checks,
> precedence applied once, entropy rule last) plus the `aho-corasick = "=1.1.5"` workspace pin. The
> bullets below are the review/guardrail list for that work, not a request to start over.

### Options

| option | version · licence | notes |
| --- | --- | --- |
| **`aho-corasick`** | 1.1.5 · 2026-08-03 · **Unlicense OR MIT** | Already in `Cargo.lock` **via `regex 1.13.2`**, so a direct `=1.1.5` dep adds no crate; `ascii_case_insensitive(true)` matches the existing ASCII rules exactly; SIMD (Teddy) literal matching; one pass over the 256 KiB window; pattern IDs map to rule groups |
| `regex::RegexSet` | 1.13.2 · MIT/Apache | Already a direct dep; docs confirm it answers "which patterns matched" in a **single pass**. But 20 regexes in one automaton are heavier than literal AC, and the boundary/"not followed by token char" rules need consuming alternations (no lookaround), which changes semantics |
| `memchr` `memmem::Finder` | 2.8.3 · Unlicense OR MIT | already direct; right for the two PEM needles, not multi-pattern |
| `regex-automata` multi-pattern | 0.4.19 · MIT/Apache | transitive; low-level, unnecessary here |

`Unlicense` is already in `deny.toml`'s allow list, and `aho-corasick` is already a compiled,
audited transitive crate — the licence and graph questions are already answered.

### Smallest viable implementation

- Root `Cargo.toml` `[workspace.dependencies]`: `aho-corasick = "=1.1.5"` (pin matches the lock);
  `crates/core/Cargo.toml`: `aho-corasick.workspace = true`.
- `crates/core/src/secret.rs`:
  - `static PREFIX_SCAN: OnceLock<AhoCorasick>` built with all token prefixes (`ghp_`, `gho_`, `ghu_`,
    `ghs_`, `ghr_`, `github_pat_`, `glpat-`, `xox{b,a,p,r,s}-`, `sk_live_`, `rk_live_`, `sk-ant-`,
    `sk-`, `AIza`, `ya29.`, `npm_`, `AKIA`/`ASIA` for the AWS rule, `eyJ` for JWT, and the two PEM
    needles `-----begin `, `private key-----`, `encrypted private key-----`), with
    `AhoCorasick::builder().ascii_case_insensitive(true)` and standard match semantics.
  - `rule_for_content`: one `find_overlapping_iter` pass over the bounded window; for each match,
    run the **existing** validation (`token_body_len`, before/after token boundaries) and set a
    `matched: [bool; RULES]`; then return the first rule in the existing precedence order (this is
    what keeps `sk-ant-` winning over `sk-`). Only if no rule matched, run the entropy line scan as
    today.
  - Remove `contains_ascii_ci` only where the AC pass replaces it; keep `CONTENT_SCAN_BYTES` and the
    binary/NUL guard.
- Tests: the existing false-positive corpus is the contract; add a differential test (old algorithm
  vs new over the corpus + generated text), keep the fuzz target, and add a perf smoke that asserts
  the classifier's CPU share in the `perf` profile. Expectation is a drop from ~20 passes to one
  (projected <0.5 s for the 2,000-body case; measure, do not claim).
- Risk: semantics at overlapping prefixes and case folding — the precedence table plus the
  differential test are the guard. This is a security classifier; the rewrite must not change any
  rule id, refusal, or false-positive promise.

---

## 8. Licence and dependency-graph impact (all recommended work)

| addition | licence | graph impact |
| --- | --- | --- |
| `objc2`, `objc2-app-kit`, `objc2-application-services`, `objc2-core-graphics`, `objc2-screen-capture-kit`, `block2`, `dispatch2` | MIT / `Zlib OR Apache-2.0 OR MIT` | macOS-only target deps; the `objc2-*` family is already partly in `Cargo.lock`/`THIRD_PARTY.md` |
| `portable-pty 0.9.0` | MIT | shell only (`apps/codedon/src-tauri`), not the engine |
| adapter download/extract | `reqwest`/`tar`/`flate2`/`zip` already in the shell lock (zip 9.9.0 MIT) | **none** |
| `aho-corasick 1.1.5` | Unlicense OR MIT | **none** — already in `Cargo.lock` via `regex` |
| CM6 minimap, code lens, signature, pull diagnostics | our code | **none** |
| Cua Driver (if used) | MIT driver; AGPL perception / FSL Spaces banned by name | external MCP process, **never** linked/bundled; no lockfile change |

`cargo deny check` remains the gate; no `deny.toml` allow-list change is needed.

---

## 9. What remains genuinely blocked

1. **macOS computer-use *automated gate*** — buildable, not gateable: needs a signed+notarized
   candidate (R13 procurement) **and** a self-hosted logged-in Mac or a Lume seed with TCC pre-granted
   for the exact `csreq`. GitHub-hosted macOS runners cannot grant TCC, and macOS 15's periodic
   re-consent adds flakiness even on a seeded runner. Until then: manual gate on a developer Mac; CI
   covers `cargo check --target aarch64-apple-darwin` + protocol/unit tests only.
2. **Real Windows toast proof on CI** — needs an interactive desktop with notifications enabled and
   the installed NSIS build's AUMID shortcut. Feasible locally/self-hosted (the design above needs no
   WDIO); genuinely blocked on hosted CI.
3. **Code-lens execution (`workspace/executeCommand`)** — a product/security decision (arbitrary
   server commands bypass the preview/apply boundary), not a technical gap. Paint-only is unblocked
   now; execution waits for the decision.
4. **`lldb-dap` auto-install** — blocked upstream: no standalone artifact, no macOS binary asset from
   LLVM, and Windows/Linux need a 640 MB MSI / 2 GB toolchain or admin/CLT. Detect and hint only.
5. **macOS codelldb *attach*** — blocked by Apple's debugging entitlement/DevToolsSecurity; an
   installer cannot grant it. Install + launch can work; attach must stay a typed, actionable refusal.
6. **In-process terminal fallback** — technically unblocked, *decision*-blocked by B8.2 §2's
   "no second PTY" rule. If adopted, it must be recorded in `docs/DECISIONS.md` and labelled
   non-durable in the UI.
7. **Cua Driver as an embedded base** — blocked by its own contract (the app that owns TCC grants must
   spawn it; a gateway/helper must not), by its prerelease-only 0.73 with daily releases, and by its
   45–72 MB per-platform footprint. Usable only as an external, user-installed MCP server.

---

## 10. Sources

**Repo facts:** `crates/computer/src/lib.rs` (trait + platform dispatch), `crates/computer/Cargo.toml`,
`crates/core/src/secret.rs`, `crates/lsp/src/{client.rs,features.rs}`, `apps/codedon/src-tauri/src/{app.rs,runtime.rs}`,
`apps/codedon/src-tauri/Cargo.toml` (+ its `Cargo.lock`), `apps/codedon/package.json`, `Cargo.toml`,
`Cargo.lock`, `deny.toml`, `THIRD_PARTY.md`, `docs/gaps-{lsp,dap,terminal,perf}.md`,
`docs/research/step-8-index-lsp-dap.md`, `docs/research/step-9-terminal-stack.md`,
`docs/computer-use-app.md` §8, `docs/rebuild-core-architecture.md` R13.

**Web (fetched 2026-12-03):** crates.io API (`objc2` 0.6.5; `objc2-app-kit`/`objc2-application-services`/
`objc2-core-graphics`/`objc2-core-foundation`/`objc2-screen-capture-kit` 0.3.2; `accessibility`/`accessibility-sys`
0.2.0; `core-graphics` 0.25.0; `screencapturekit` 12.0.1; `aho-corasick` 1.1.5; `memchr` 2.8.3;
`regex` 1.13.2; `regex-automata` 0.4.19; `portable-pty` 0.9.0; `alacritty_terminal` 0.26.0;
`tauri-plugin-notification` 2.8.1; `notify-rust` 4.19.0; `zip` 9.9.0; `tar` 0.4.46; `flate2` 1.1.11);
npm registry (`@replit/codemirror-minimap` 0.5.2; `codemirror-minimap` 1.0.6; `@oeyoews/codemirror-minimap`
0.5.3; `@codemirror/lsp-client` 6.3.1; `@codemirror/{view,lint,state}` current; npm search for codelens/
signature); PyPI (`debugpy` 1.8.22); GitHub API (repos/releases/assets for trycua/cua, tropeai/trope-cua,
Hutusion/dsh-cua, stablyai/orca, replit/codemirror-minimap, vadimcn/codelldb, go-delve/delve,
Samsung/netcoredbg, llvm/llvm-project); docs.rs (`objc2-application-services` AX symbols, `regex::RegexSet`
single-pass); CodeMirror LSP client CHANGELOG; Tauri notification plugin `desktop.rs`.
Links inline above: [trycua/cua](https://github.com/trycua/cua) ·
[Cua Driver README](https://github.com/trycua/cua/blob/main/libs/cua-driver/README.md) ·
[Cua harness guide](https://github.com/trycua/cua/blob/main/libs/cua-driver/docs/test-harnesses-guide.md) ·
[trope-cua](https://github.com/tropeai/trope-cua) · [dsh-cua](https://github.com/Hutusion/dsh-cua) ·
[orca](https://github.com/stablyai/orca) · [replit/codemirror-minimap](https://github.com/replit/codemirror-minimap) ·
[CodeMirror LSP client](https://github.com/codemirror/lsp-client) · [tauri notification backend](https://github.com/tauri-apps/plugins-workspace/blob/v2/plugins/notification/src/desktop.rs) ·
[TAURI toast/AUMID note](https://pub.dev/documentation/flutter_desktop_notifications/latest/flutter_desktop_notifications/WindowsNotification/applicationId.html) ·
[AHK toast UIA thread](https://www.autohotkey.com/boards/viewtopic.php?p=303526) ·
[SHQueryUserNotificationState](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shqueryusernotificationstate) ·
[codelldb v1.12.3](https://github.com/vadimcn/codelldb/releases/tag/v1.12.3) ·
[delve v1.27.2](https://github.com/go-delve/delve/releases/tag/v1.27.2) ·
[netcoredbg](https://github.com/Samsung/netcoredbg/releases) ·
[LLVM 23.1.7](https://github.com/llvm/llvm-project/releases/tag/llvmorg-23.1.7) ·
[aho-corasick](https://docs.rs/aho-corasick) · [regex::RegexSet](https://docs.rs/regex/latest/regex/struct.RegexSet.html).
