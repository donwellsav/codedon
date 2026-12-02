# Rebuild UI foundation — codedon, Windows + macOS

*Decision record. Written 2026-12-02. Scope: the UI substrate for the codedon rebuild, both
platforms, greenfield. Supersedes the scraplibrary decision, which was made under migration-cost
pressure; that pressure is gone, so this re-scores on merit and adds the components the previous
review did not separate from the shell.*

**Status: decided — pending the prototype gates in §8.**
Primary: **Tauri 2 + web UI (CodeMirror 6 + xterm.js + Svelte/React), Rust core.**
Fallback: **Rune** (anomalyco, MIT), adopted as a native Rust shell only if a §8 falsifier fires.

---

## 0. TL;DR

| | |
| --- | --- |
| Chosen shell | Tauri 2.12.x (MIT/Apache-2.0), web UI in TypeScript |
| Editor | CodeMirror 6 (MIT) — bidi, multi-cursor, screen-reader support, virtualised |
| Terminal | xterm.js (MIT) + Rust PTY/ConPTY, `screenReaderMode` |
| Language split | Rust for engine, PTY, LSP/DAP transport, computer use; TS for views |
| Score | **9.06 / 10** (next eligible: Rune 7.06, Avalonia 7.06, Flutter 6.97) |
| Fallback | Rune — best native text/a11y/headless story, but pre-release with no tags or releases |
| Hard-gate casualties | Qt (LGPLv3) 8.24, Slint (GPL/Royalty-free-attribution) 5.80 — both would compete but the licence gate removes them; SwiftUI+WinUI 7.63 fails the one-codebase gate |
| Biggest risk | WebView2 ↔ WKWebView divergence, and the webview memory/startup floor |
| Biggest gain | The only candidate where the eight hardest requirements are *commodity components* rather than research |

**Three sentences of reasoning.** For a coding IDE the substrate that decides quality is text
(50k+ lines, multi-cursor, IME, bidi), accessibility, the terminal grid, and the editor component
ecosystem — and on Windows+macOS that stack is already built, vendored, screen-reader-tested and
shipping inside VS Code, Cursor and Windsurf. Tauri is the only candidate that gets all four from
components with provenance instead of promising them, and it is the only one whose own code
survives a change of shell (the UI is portable to Electron or a browser; Rune's UI is not portable
to anything). Rune is materially better as *native* engineering — Parley text, UAX-9 bidi, AccessKit
by default, a purpose-built headless harness — which is exactly why it is the fallback rather than
the primary: at v0.0.1, with **no git tags and no GitHub releases** (verified 2026-12-02), a
two-person ~92% contribution concentration, a no-pull-requests policy and no Windows CI, it is a
dependency a five-year product cannot yet stand on.

---

## 1. Method, constraints and gates

### 1.1 Constraints inherited from `README.md`

1. **Best for the product, not fastest to ship.** No schedule criterion anywhere in this document.
2. **Permissive licences only** — MIT, Apache-2.0, BSD, ISC. No AGPL, GPL, FSL (and by intent, no
   LGPL in the shipped tree). This is a **hard gate**, not a score.
3. **Windows and macOS first-class** — accessibility, IME, signing/notarization, platform
   permission models. Linux is explicitly out of scope for this rebuild; that single fact removes
   the worst risk the previous review attached to Tauri (WebKitGTK).
4. **Evidence over claims** — model-level tests, headless snapshots, contract tests, receipts.

### 1.2 Gates applied before scoring

| Gate | Effect |
| --- | --- |
| **G1 — permissive licence** | Removes **Qt** (LGPLv3-or-commercial) and **Slint** (GPLv3 / Royalty-free-with-attribution / commercial). Both are otherwise strong; see §6.4 for the honest cost of this gate. |
| **G2 — one codebase for Windows + macOS** | Removes **native SwiftUI + WinUI 3**. It scores 7.63 but that number is unreachable at this team size: it is two products, two component libraries, two accessibility implementations and two release pipelines. Treated as out of scope, not as a loser. |
| **G3 — must be able to host a 50k-line editor and a terminal grid** | No effect on the table; it is the weight on the text criterion. |

### 1.3 What "measured" means here

This document did **not** build anything. Numbers marked *measured* were produced on this repository's
machine (Windows 11 25H2, i9-12900KF, RTX 3090, 150% scaling) by the earlier research recorded in
`../scraplibrary` and are reproducible from the linked docs. Numbers marked *verified 2026-12-02* were
read today from the registry/repository APIs cited in §10. Everything else is *cited* to a primary
source or labelled *inferred*. The version line is part of the finding: this field moves weekly.

### 1.4 Provenance note — the four upstream documents

The brief names four documents in `scraplibrary/docs` (`ui-framework-landscape.md`,
`rune-framework-assessment.md`, `gpui-blocker-audit.md`, `ui-framework-decision.md`). **They are not
in the working tree**: they were created in commit `8b21ddc9`, amended in `b3a92643`, and removed by
the revert `6e54f520`. They were recovered from git for this review and are treated as the prior
evidence base. Three of their conclusions are *changed* here:

1. **GPUI's publication channel is no longer a single point of failure.** The old review's headline
   risk was "one individual republishes Zed commits". Today there are at least three independent,
   active Apache-2.0 republication channels — `gpui-unofficial` (1.30.2, 2026-11-25, 72 versions,
   semver-tracked to Zed), `gpui-pre` (0.3.x) and `gpui-fast`. Verified 2026-12-02.
2. **Linux is out of scope**, which removes Tauri's previously disqualifying risk (WebKitGTK GPU
   fragility) and removes Qt's and Avalonia's biggest differentiators.
3. **Migration cost is not a criterion**, so GPUI loses the 19-point weight that made it competitive
   (it scored 6.01 greenfield, 9th of 13) and the previous "stay on GPUI" conclusion does not carry.

---

## 2. Requirements

Every requirement below is stated so the prototype can *fail* it. IDs are referenced by the
scorecard weights in §5.

### 2.1 Text substrate (weight 18)

| ID | Requirement | Acceptance test |
| --- | --- | --- |
| **R1** | 50k+ line editing, no stall | Open a 50k-line and a 10 MB file; p95 keystroke→paint ≤ 16 ms; scroll ≥ 60 fps on a mid-tier Windows laptop |
| **R2** | Virtualised rendering | Per-keystroke cost independent of document length; only visible lines laid out |
| **R3** | Multi-cursor | ≥ 1,000 carets; single undo step; correct on shared lines; column/box selection |
| **R4** | IME composition | CJK marked-text, candidate window at the caret, commit/cancel, one undo step, on Windows **and** macOS |
| **R5** | Bidi / RTL | Mixed Arabic/Hebrew/English: logical→visual reordering, caret and selection mapping both directions |
| **R6** | Shaping/ligatures/fallback | Per-glyph fallback (emoji/CJK), coding ligatures optional and off by default |
| **R7** | Diff | Side-by-side + unified, word-level, large diffs virtualised |

### 2.2 Accessibility (weight 14)

| ID | Requirement | Acceptance test |
| --- | --- | --- |
| **R8** | Screen-reader certification | NVDA + Narrator (Windows) and VoiceOver (macOS) complete 10 core journeys unaided |
| **R9** | Editor text exposed to AT | Screen-reader mode reads line/column, selection, errors, announcements |
| **R10** | Terminal grid exposed to AT | Terminal output readable; live-region announcements for new output |
| **R11** | Chrome semantics | Roles/labels/states for tree, tabs, palette, dialogs; focus order and focus trap correct |

### 2.3 Component ecosystem (weight 12)

| ID | Requirement |
| --- | --- |
| **R12** | Editor, terminal, diff, file tree, LSP panels, agent chat: buy, don't invent |
| **R13** | Syntax highlighting for 80+ languages, incremental |

### 2.4 Durability (weight 12)

| ID | Requirement |
| --- | --- |
| **R14** | Releases with semver, a contribution path, and a bus factor that survives one departure |
| **R15** | A 2-year upgrade path that does not require owning a fork of the UI framework |

### 2.5 Verification (weight 11)

| ID | Requirement |
| --- | --- |
| **R16** | Headless snapshot + a11y-tree + scripted-input testing, deterministic, CI-gated on both OSes |
| **R17** | Hot reload / sub-second iteration on the view layer |

### 2.6 Platform (weight 10) and the rest

| ID | Requirement |
| --- | --- |
| **R18** | Native menus (macOS app menu + context menus), clipboard (text/HTML/files), drag-drop in/out, multi-window, OS permission prompts |
| **R19** | Packaging: signed MSI/NSIS + notarized `.app`/`.dmg`; cold start ≤ 2 s; idle RSS ≤ 350 MB |
| **R20** | GPU-accelerated composition at IDE scale (weight 9) |
| **R21** | Licence clean in the shipped tree (weight 4) |
| **R22** | Low lock-in — our own UI code outlives the shell (weight 4) |

---

## 3. Evidence table

Versions verified **2026-12-02** unless marked *measured* (prior research, this machine) or *cited*.
Licence column is the shipped-tree licence under G1.

### 3.1 Capability matrix

| Candidate | Lang | Licence | Win | macOS | Text / IME / bidi | Accessibility | Terminal + editor story | GPU | Packaging / notarization |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **Tauri 2 + web** | Rust + TS | MIT / Apache-2.0 | Yes (WebView2) | Yes (WKWebView) | **Best**: browser engine. CodeMirror 6 `bidiSpans`; Monaco screen-reader mode | **Best**: DOM + UIA/NSAccessibility; Monaco mode; xterm.js `screenReaderMode` "NVDA on Windows and VoiceOver on macOS" | **xterm.js + CodeMirror 6/Monaco**; LSP/diff/tree all commodity | Webview (Chromium/WebKit) | **First-class**: `tauri bundle` MSI/NSIS/.app/.dmg + notarization + signed updater |
| **Rune** | Rust | MIT | Yes (D3D12), **no Windows CI** | Yes (Metal, scheduled CI) | **Strong**: Parley + HarfRust, UAX-9 (patched L1), IME preedit/commit at custom caret, `Direction::Rtl` | **Strong**: AccessKit default, roles/labels/caret/selection, patched adapters, `--tree` | **None in-framework**: no VT/PTY, `rune-edit` is a `String` field (no rope); `rune-kit` has diff/markdown/mermaid; 80 lexers | Yes (wgpu) | DIY (no release/installer contract) |
| **GPUI** (`gpui-unofficial` 1.30.2) | Rust | Apache-2.0 | Yes (D3D11/DirectWrite/IMM32) | Yes (Metal/CoreText) | **Weak**: no bidi (`bidiLevel` hard-coded 0), no ligatures; IME real (IMM32, not TSF) | **Adequate**: AccessKit only since 2026-05; no adapter hook in `TestWindow` | No editor/terminal; `gpui-component` ~100k LoC of chrome | Yes | DIY (Zed's own pipeline; no third-party story) |
| **Avalonia 12.2.1** | C# / XAML | MIT | Yes | Yes | Good: Skia + HarfBuzz, bidi; AvaloniaEdit is not Monaco-class; multi-cursor app work | **Strong**: automation peers → UIA/NSAccessibility; v12 added native a11y backend | AvaloniaEdit; **no terminal, no diff** | Skia | DIY (.NET publish + manual sign) |
| **Flutter** | Dart | BSD-3 | Yes | Yes | Good: Impeller/Skia + HarfBuzz, bidi | **Mixed**: semantics tree; desktop bugs still landing (Windows enabled-state #190507; earlier macOS text-node crash) | No code editor, no terminal control (community packages) | Yes | Community tooling; signing DIY |
| **egui 0.38** | Rust | MIT / Apache-2.0 | Yes | Yes | **Weak**: harfrust shapes, **no bidi** (source TODO) | Adequate: AccessKit | `egui_dock`/tables; no editor/terminal | wgpu | DIY |
| **Compose MP 1.9.3** | Kotlin | Apache-2.0 | Yes | Yes | Good: Skiko/Skia, bidi | **Weak on desktop**: Windows via Java Access Bridge, **disabled by default**; HiDPI gaps in Access Bridge | Compose widgets; no editor/terminal | Skia | jpackage / DIY |
| **iced 0.14** | Rust | MIT | Yes | Yes | Basic: cosmic-text shaping, `text_input` | **None in 0.14** (two independent 2026 audits) | Modest; COSMIC apps exist | wgpu | DIY |
| **Makepad 1.x** | Rust + DSL | MIT | Yes | Yes | Own text stack; editor+terminal examples | **None** | Examples only | Yes | DIY |
| **Dioxus 0.7** | Rust | MIT / Apache-2.0 | webview | webview | Webview text; native Blitz **pre-alpha** | DOM-only | web ecosystem on web target | Webview | DIY |
| **Floem** | Rust | MIT | Yes | Yes | Limited | None | Lapce's own editor, app-side | wgpu | DIY |
| **Qt 6 (cxx-qt)** — *G1 excluded* | C++/Rust | **LGPLv3 / commercial** | Yes | Yes | **Best-in-class**: QTextLayout + HarfBuzz + ICU, `QPlainTextEdit` virtualised | **Best-in-class**: QAccessible → UIA/AT-SPI/NSAccessibility | Qt Creator, Kate, Konsole — proven IDE stack | RHI | First-class commercial |
| **Slint 1.19** — *G1 excluded* | Rust + DSL | GPLv3 / Royalty-free-2.0 (attribution) / commercial | Yes | Yes | Good: Parley/Fontique since 1.14 | AccessKit adapter, lags (#8148) | No editor | 4 renderers | DIY |
| **SwiftUI + WinUI 3** — *G2 excluded* | Swift / C# | Platform SDKs | WinUI only | AppKit only | **Best per platform** | **Best per platform** | Two of everything | Yes | Two pipelines |

### 3.2 Maturity, durability and verification

| Candidate | Version / date | Release discipline | Contrib. path | Bus factor | Headless snapshot testing | Hot reload | Notable apps | Principal risk |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **Tauri 2** | **2.12.5 (2026-10-21)**; 3.0.0-alpha.6 (2026-11-06) | Stable 2.x semver; 3.0 alphas weekly; MSRV 1.90 | **PRs accepted**, large community | Large org + ecosystem | **Best in class**: Playwright screenshots, `toMatchAriaSnapshot()`, `@axe-core/playwright` | **Best in class**: Vite HMR | Many; the VS Code/Cursor class of tools validates the shape | Webview divergence; memory/startup floor |
| **Rune** | 0.0.1, **no tags, no releases** (verified) | `dev` revs, `[patch.crates-io]` ×9; ~2,000 unreleased changelog fragments | **"We don't take pull requests"** | **2 humans ≈ 92%**; repo created 2026-10-22 | **Best native**: `--snap/--tree/--script/--trace`, scenes, `rune-ref` differential | `rune dev` patch — **Windows falls back to watch-and-restart** | opencode-rune (shipped-quality) | Unreleased, unversioned, unforkable at our size |
| **GPUI** | official crate **frozen at 0.2.2 / 2025-10-22**; `gpui-unofficial` 1.30.2 (2026-11-25, 72 versions) | Zed weekly; republication tracks Zed semver | Zed accepts PRs | Zed-funded; 3 independent channels | `TestAppContext`; no GPU-less snapshots; no a11y adapter | Feature-flagged, experimental | Zed | No bidi; no ligatures; text exposure immature |
| **Avalonia** | **12.2.1 (2026-12-01)** | Stable semver, daily point releases | PRs accepted | Company + community | `Avalonia.Headless` + xUnit | XAML hot reload (Rider) | Many .NET tools | C#; no editor/terminal ecosystem |
| **Flutter** | 3.x stable desktop since 3.0 | Stable channels | PRs accepted | Google | `flutter_test` + goldens | **Hot reload (best)** | Google Earth, Superlist | Desktop a11y still churning; no editor |
| **egui** | 0.38 | Semver-ish, frequent | PRs accepted | Community, large | `egui_kittest` (snapshot + a11y query) | None | Rerun, many tools | **No bidi**; text ceiling |
| **Compose MP** | 1.9.3 | Stable semver | PRs accepted | JetBrains | Compose UI test; desktop screenshots experimental | Compose Hot Reload (experimental) | JetBrains tooling | Desktop a11y via JAB, off by default |
| **iced** | 0.14 | Pre-1.0 | PRs accepted | Community + System76 | `iced_test` limited | None | COSMIC desktop, cosmic-term | **No accessibility** |
| **Makepad** | 1.x | API-stability claim | Community | Tiny | None | Shader/DSL live reload | Robrix (alpha) | No accessibility; no ecosystem |
| **Dioxus** | 0.7 | Semver-ish | PRs accepted | Small team | Limited | `dx serve` (strong) | Small apps | Native renderer pre-alpha |
| **Floem** | 0.x | Pre-1.0 | PRs accepted | Tiny | Limited | None | Lapce | No a11y; small |
| **Qt 6** *(G1)* | 6.10/6.11 | LTS + commercial support | Yes | Qt Group (public co.) | QTest / Squish / QAccessible tree | QML live reload | **Qt Creator, Kate, Konsole** | **Licence** |
| **Slint** *(G1)* | 1.19 (2026-11-16) | Stable semver, commercial | Yes | Commercial co. | Testing backend + screenshots | `.slint` live preview | Embedded/industrial | **Licence** |

### 3.3 The numbers that decide text

These are the ones that make R1–R7 real rather than aspirational; all *cited* from primary docs.

- **CodeMirror 6** — features page states *"Works well with screen readers and keyboard-only users"*
  and *"Bidirectional Text: Support mixing of right-to-left and left-to-right text"*
  ([`EditorView.bidiSpans`](https://codemirror.net)). Virtualised: only visible lines are laid out;
  an adopting project records a 10,000-line input-handler p95 falling from ~13–15 ms to ~2 ms.
- **Monaco** — dedicated [Accessibility Guide](https://github.com/microsoft/monaco-editor/wiki/Monaco-Editor-Accessibility-Guide):
  screen-reader mode "based on paging the text", F8/Shift+F8 error navigation, and the
  `editor.accessibilitySupport` setting exercised by real products.
- **xterm.js** — `ITerminalOptions.screenReaderMode`: *"When on this will expose supporting elements
  in the DOM to support NVDA on Windows and VoiceOver on macOS"* ([xtermjs.org](https://xtermjs.org/docs/api/terminal/interfaces/iterminaloptions/)).
  This is the exact sentence R10 asks for, from the component itself.
- **Rune** — `Direction::{Ltr,Rtl,Auto}` with UAX #9 P2/P3, vendored `parley_engine` fixing UAX #9 L1
  (BidiTest 770,241/770,241); IME `Preedit/Commit` with candidate placement and `.ime_cursor()` for an
  app-drawn caret; AccessKit on by default.
- **GPUI** — `bidiLevel` hard-coded 0, no ligature flag. Measured: mixed Arabic renders
  left-to-right. Not fixable in app code.
- **egui** — `epaint` shapes with harfrust but no bidi reordering (`TODO(emilk): heed bidi characters`).

---

## 4. Component decisions (the half of the choice the framework table hides)

The shell is ~30% of the product's UI risk. The rest is four components. These are decided here
because they are what the shell must host, and because choosing them first is what makes Tauri's
advantage real rather than rhetorical.

| Component | Choice | Alternatives rejected | Why |
| --- | --- | --- | --- |
| **Editor** | **CodeMirror 6** (MIT) | Monaco (MIT) | CM6 is smaller, has explicit `bidiSpans`, native multi-selection, a tree-sitter/Lezer story, and a11y that does not depend on a paging hack. Monaco wins on batteries (debug UX, diff editor, IntelliSense widgets) and is the fallback if CM6's LSP surfaces cost too much. Both are behind one internal `EditorAdapter` so this is reversible. |
| **Terminal** | **xterm.js** (MIT) + Rust PTY | Ghostty-VT embed, libvterm | xterm.js has the a11y mode, the scrollback/OSC/link story, and the VS Code provenance. Rust side owns ConPTY/`portable-pty` and the daemon, so the terminal survives any UI change. |
| **Diff** | CM6 `@codemirror/merge` first; Monaco diff editor if a full side-by-side UX is needed | Hand-rolled | Merge is virtualised and shares the editor's text machinery. |
| **File tree / panels / chat** | Svelte 5 (or React 19) + `@tanstack/virtual` | Framework-provided tree | Nothing here benefits from native; virtualisation + a11y semantics are already solved. |
| **UI language** | **TypeScript** | Rust frontend (Leptos/Dioxus) | The editor, terminal and LSP-client ecosystems are JS-native. Writing the shell in Rust to avoid TypeScript would force re-inventing exactly the components this decision is buying. Rust stays where it is strong: engine, PTY, LSP/DAP transport, computer use, sandbox. |

---

## 5. Weighted scorecard

Weights are justified for a **coding IDE rebuilt for Windows+macOS, product fit first, no migration
cost, no schedule**. Each weight is the share of "will this product still be good in five years" the
criterion carries. Scores 1–10, higher is better. Weighted total ÷ 10.

### 5.1 Why these weights

| Criterion | Weight | Justification |
| --- | --- | --- |
| Text substrate (R1–R7) | **18** | Highest single driver of IDE quality. It is also the only requirement the framework *cannot* delegate to app code without years of work: shaping, IME, bidi and virtualisation are the substrate. Does *not* include migration cost. |
| Accessibility (R8–R11) | **14** | A procurement gate, not a feature: NVDA/Narrator/VoiceOver are named in the requirements and an inaccessible IDE cannot be sold into education/health/government. Second-heaviest because retrofitting it is the most expensive thing in this table. |
| Editor/terminal/diff ecosystem (R12–R13) | **12** | Decides whether the product is assembled or invented. The IDE surface is 60% commodity (editor, terminal, tree, diff, palette); a framework that makes you rebuild those is a permanent tax on every feature. |
| Durability (R14–R15) | **12** | The brief says *long-term* and lists team/bus factor. A UI you must re-adopt every year is a product risk, not a schedule risk — so this is scored on release discipline and governance, **not** on how hard it would be to move today. |
| Headless verification (R16) | **11** | The repo's own non-negotiable is "evidence over claims", and the product is agentic — an agent that can *see* the UI tree and drive it is a product capability, not just a test harness. |
| Platform integration (R18–R19) | **10** | Menus, clipboard, drag-drop, multi-window, notarization are table stakes on Windows and macOS; failing any one of them is a visible defect. |
| Performance / memory (R20) | **9** | Real and differentiating, but a floor rather than a ceiling: 60 fps typing and ≤ 350 MB idle are enough for an IDE; being 2× faster than that is not a product. |
| Hot reload (R17) | **6** | Multiplies every future feature decision over a multi-year build. Weighted below correctness on purpose. |
| Licence (R21) | **4** | Applied as a gate (G1); scored only to break ties and to record how clean the tree is. |
| Lock-in (R22) | **4** | Small weight, large consequence: the cheapest insurance is the one that costs nothing today. |

### 5.2 The scorecard

| Candidate | Text (18) | A11y (14) | Eco (12) | Durability (12) | Headless (11) | Platform (10) | Perf (9) | Hot reload (6) | Licence (4) | Lock-in (4) | **Total /100** |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **Tauri 2 + web** | 9 | 9 | 10 | 9 | 10 | 9 | 6 | 10 | 9 | 10 | **90.6 → 9.06** |
| ~~SwiftUI + WinUI~~ *(G2)* | 10 | 10 | 2 | 7 | 6 | 10 | 9 | 8 | 8 | 2 | 76.3 → 7.63 |
| **Rune** | 8 | 9 | 7 | **2** | 9 | 6 | 9 | 6 | 10 | 3 | **70.6 → 7.06** |
| **Avalonia 12** | 7 | 8 | 5 | 8 | 7 | 7 | 7 | 7 | 9 | 6 | **70.6 → 7.06** |
| **Flutter** | 8 | 5 | 4 | 9 | 8 | 6 | 7 | 10 | 9 | 5 | 69.7 → 6.97 |
| **egui** | 4 | 6 | 6 | 8 | 9 | 6 | 5 | 2 | 10 | 7 | 60.8 → 6.08 |
| **Compose MP** | 7 | 3 | 6 | 8 | 6 | 6 | 5 | 6 | 9 | 5 | 59.9 → 5.99 |
| **GPUI** | 6 | 6 | 5 | 5 | 5 | 6 | 8 | 5 | 10 | 5 | 58.9 → 5.89 |
| **Dioxus** | 5 | 5 | 7 | 5 | 4 | 6 | 6 | 8 | 10 | 6 | 57.4 → 5.74 |
| **iced** | 5 | 1 | 4 | 6 | 4 | 6 | 7 | 2 | 10 | 7 | 47.1 → 4.71 |
| **Makepad** | 4 | 1 | 4 | 3 | 2 | 4 | 8 | 7 | 10 | 3 | 39.8 → 3.98 |
| **Floem** | 3 | 1 | 3 | 3 | 3 | 4 | 6 | 2 | 10 | 7 | 34.7 → 3.47 |
| *Qt 6 (G1-excluded)* | *10* | *10* | *9* | *9* | *6* | *9* | *8* | *6* | *2* | *4* | *82.4 → 8.24* |
| *Slint (G1-excluded)* | *5* | *5* | *6* | *7* | *5* | *7* | *7* | *8* | *2* | *5* | *58.0 → 5.80* |

### 5.3 Reading the table

- **The gap is 2.0 points**, and it is not one criterion. Tauri wins seven of the ten, ties on
  accessibility (9 vs 9), and cedes only raw performance and licence purity. Rune's 9s are real
  (accessibility, headless tooling, performance) — its **durability of 2** is what removes it from
  first place, and that is a product-lifetime argument, not a schedule argument.
- **GPUI lands 8th**, below Compose and egui. Removing the migration-cost criterion (the previous
  review gave it 19%) is fatal to it, exactly as predicted: its merit score was 6.01 before and 5.89
  now, with bidi and a11y promoted to explicit requirements it cannot meet.
- **Qt would be second at 8.24** and is the only exclusion that costs real product quality. That is
  recorded, not hidden (§6.4).
- **Avalonia ties Rune.** Both are "one fatal flaw away": Rune's is durability, Avalonia's is having
  no editor/terminal/diff ecosystem and a C# UI beside a Rust core.

### 5.4 Sensitivity

Each scenario re-weights the criteria and renormalises to 100, so the comparison stays fair.

| Scenario | Tauri | Rune | Avalonia | Effect |
| --- | --- | --- | --- | --- |
| Chosen weights (§5.1) | **9.06** | 7.06 | 7.06 | gap 2.00 |
| Accessibility-first: text 25, a11y 18 | **9.05** | 7.19 | 7.09 | unchanged |
| Risk-first: durability 20, text 14 | **9.06** | 6.63 | 7.13 | gap widens to 2.43 |
| Native-performance thesis: perf 18, text 14 | **8.80** | 7.19 | 7.06 | gap narrows to 1.61 |
| Buy-everything: ecosystem 20 | **9.13** | 7.06 | 6.91 | unchanged |
| No weighting at all (equal, 10 each) | **9.10** | 6.90 | 7.10 | unchanged |

The ordering is stable under every re-weighting tried. The only lever that meaningfully closes the
gap is declaring raw native performance the product's defining property — and even then Tauri leads.
That is the lever to watch: if the prototype's latency gates fail (§8.3 F1), this becomes a genuine
contest rather than a ranking.

---

## 6. Recommendation

### 6.1 Primary — Tauri 2 + web UI, Rust core

**Tauri 2.12.x (pin exact), Svelte 5 or React 19 + Vite + TypeScript, CodeMirror 6, xterm.js, Rust
for engine/PTY/LSP-DAP/computer-use/sandbox.**

The architecture:

```
crates/            Rust workspace (the product's actual logic)
  core/            domain models, receipts, workspace state        — no UI types
  engine/          engine client, contracts                       — HTTP/JSON
  pty/             ConPTY/portable-pty + daemon                   — reused design from scraplibrary
  lsp/             LSP/DAP transports                             — framework-free
  computer-use/    screen capture + input injection, permissions  — framework-free
ui/                Tauri app
  src/lib/         view-models + UiAction reducer                 — no framework imports, JSON-testable
  src/routes/      shell, palette, editor, terminal, diff, chat    — thin
  src-tauri/       window/menu/clipboard/DnD/commands             — the only OS-facing layer
```

Two rules keep the advantage: **no product logic in TypeScript beyond view models**, and **no UI
types in Rust**. The `UiAction` reducer is the seam that already proved valuable in the old repo
(114 palette actions) and it is what makes the fallback cheap.

### 6.2 Fallback — Rune

Adopt Rune if a §8 falsifier fires. The port order is fixed by dependency: `ui-contract` → shell +
palette → read-only code view → diff → terminal painter → editor + IME → LSP panels → a11y →
snapshots. The Rust crates above are unchanged; only `ui/` is replaced. This is why the seam in §6.1
is not optional bookkeeping.

**Cheap option-preserving hedge now:** codedon already vendors `rune-highlights`. Keep using
portable Rune crates where they win on merit (`rune-spell` for spellcheck, `procwatch` for
self-diagnostics) — near-zero cost, and it keeps a working relationship with the upstream.

### 6.3 The three strongest reasons

1. **The requirements read as a specification of the web stack, and the market has already
   settled it.** 50k-line multi-cursor editing, IME, bidi, NVDA/Narrator/VoiceOver, a terminal grid,
   a diff view, LSP panels and a file tree are commodity components in the browser ecosystem —
   CodeMirror 6 ships `bidiSpans` and screen-reader support, xterm.js's `screenReaderMode` exists
   explicitly "to support NVDA on Windows and VoiceOver on macOS", and Playwright gives
   `toMatchAriaSnapshot()` and axe scans for free. Meanwhile this exact product category is won by
   webview IDEs (VS Code, Cursor, Windsurf), and the one native holdout — Zed — spent years building
   its own text system and *still* has no bidi. The framework that must invent the least is the one
   that will be best in year five, not just in month one.
2. **It is the only candidate that passes the accessibility and text requirements without a
   research project.** Every other option fails at least one outright: GPUI (no bidi, no ligatures,
   AccessKit only since May 2026), egui (no bidi), iced and Makepad (no accessibility at all),
   Compose desktop (accessibility via Java Access Bridge, disabled by default), Flutter (desktop a11y
   bugs still landing). Rune passes them *architecturally* but is unreleased; Tauri passes them
   *shipped*. For a product whose brief says accessibility is first-class, "we would have to build
   it" is disqualifying.
3. **Durability and optionality — our own code outlives the shell.** Tauri is at 2.12.5 stable with
   a 3.0 line in alpha and a real contribution path; the UI is ordinary web code, so if Tauri
   disappoints the same Svelte/CodeMirror/xterm app runs in Electron or a browser with the shell
   swapped and no view rewritten. That is the only option in the table where both the framework *and*
   our work survive a change of mind — and it is precisely what the previous decision lacked when it
   discovered it could not leave GPUI without a rewrite.

*(A fourth, unweighted because it is a gate: the licence is clean MIT/Apache-2.0 end to end, and the
OS webviews are platform components, not distributed code.)*

### 6.4 Why not the others — including the ones that scored well

**Rune (7.06) — the fallback, and genuinely the best native option.** It wins on the things the old
review correctly admired: Parley + HarfRust text with UAX-9 bidi (BidiTest 770,241/770,241), AccessKit
by default, `--snap/--tree/--script` headless tooling that is *better than Playwright for a native
app*, `rune-kit` diff/markdown/mermaid, and measured build-and-run success on this Windows host
(169 s cold release, ~105 MB idle, D3D12). It is not primary for one reason only, and it is not
migration cost: **it has no releases, no tags, a two-person ~92% contribution concentration, "we
don't take pull requests", nine mirrored `[patch.crates-io]` entries and no Windows CI** — verified
2026-12-02. A five-year product cannot put its shell on a dependency it cannot version, cannot get a
fix into, and would have to fork ~840k lines to escape. Its editor is a `String` field (no rope) and
it has no terminal, so it also imports the two highest-risk build items back into our roadmap.

**GPUI (5.89) — do not carry it forward.** Its Apache-2.0 licence and the new `gpui-unofficial`
1.30.2 republication channel (72 versions, semver-tracked to Zed) materially reduce the channel risk
the old review feared, and that is worth recording. But on merit it is 8th of 11: no bidi (hard-coded
`bidiLevel: 0`), no ligatures, AccessKit only since May 2026 with no adapter hook in tests, and the
official crate frozen at 0.2.2 since 2025-10-22. The rebuild removes the only reason it was retained —
158k lines already written against it. Choosing it now would be choosing the weakest credible option
because of sunk work that no longer exists.

**Qt 6 (8.24, gate-excluded) — the honest cost of the licence gate.** QTextLayout with
HarfBuzz+ICU, virtualised `QPlainTextEdit`, QAccessible → UIA/AT-SPI/NSAccessibility, and an
existence proof in Qt Creator/Kate/Konsole. It is the strongest native answer in the field and the
permissive-only rule is the only thing excluding it. If the licence rule were ever relaxed for a
single dependency, this decision re-opens immediately; that is the one assumption worth telling the
user explicitly.

**Avalonia 12 (7.06) — the best non-web, non-Qt option, and the right answer if the team were .NET.**
12.2.1 shipped 2026-12-01 with a real accessibility push (v12 added a native Linux backend; recent
fixes report TreeView selection and macOS AX press). MIT, stable semver, headless testing. It loses
on the criteria that matter most here: no editor, terminal or diff component (AvaloniaEdit is not
Monaco/CM6 class), and it would put a C# UI beside a Rust core.

**Flutter (6.97) — no.** Hot reload and goldens are the best in the field, and Flutter's text stack
is decent, but there is no code-editor or terminal control worth adopting, desktop accessibility is
still being fixed (Windows enabled-state propagation #190507; an earlier macOS text-platform-node
crash), and it adds a Dart runtime without buying any of the components R12 asks for.

**egui (6.08) / Compose MP (5.99) / iced (4.71) / Makepad (3.98) / Floem (3.47) / Dioxus (5.74).**
egui: good tooling (`egui_kittest`), but no bidi and 205 MB measured working set. Compose: desktop
a11y via Java Access Bridge disabled by default. iced: no accessibility in 0.14. Makepad: no
accessibility, tiny ecosystem. Dioxus: its native renderer is pre-alpha by its own README. Floem:
Lapce's app-side UI library, no a11y.

**SwiftUI + WinUI 3 (7.63, gate-excluded)** — best per-platform quality in the table and the best
accessibility, but it is two products. Excluded by G2, not beaten on merit; revisitable only if the
team triples.

**Electron — the variant inside the chosen family.** Same UI, one Chromium on both platforms,
guaranteed-identical text/a11y behaviour, at ~+150 MB and a heavier security surface. Not chosen:
Tauri gives a Rust core, a smaller bundle and a tighter permission model, and the UI is portable to
Electron if WebView2↔WKWebView divergence ever becomes the dominant cost. Keep that as the first
escape hatch, before Rune.

---

## 7. What we are explicitly *not* doing

- **Not** writing a text engine. No rope, no shaper, no font stack — CodeMirror 6 owns text layout;
  the Rust side owns the document model and edits only as far as LSP/agents need.
- **Not** writing a terminal emulator. xterm.js renders; the Rust PTY daemon owns processes.
- **Not** writing native shells twice. No SwiftUI or WinUI code, no per-platform UI.
- **Not** betting on a pre-release framework for the shell. Rune crates: yes, where portable and
  proven. Rune as the shell: only via the fallback trigger.
- **Not** adopting Tauri 3.0 alpha. Start on 2.12.x and plan the 3.x migration as scheduled work.

---

## 8. Prototype plan and measured gates

Two weeks, one engineer, no product features — a vertical slice that can only answer "is this
substrate good enough". **Build order is chosen so that the harness exists before the UI it tests.**

### 8.1 What to build first (ordered)

1. **Skeleton + gates (day 1–2).** `crates/` workspace and `ui/` Tauri app; exact pins; `cargo-deny`
   licence allow-list (MIT/Apache-2.0/BSD/ISC) wired into CI from the first commit; a decision log
   with every version pinned and every plugin justified.
2. **Harness before UI (day 2–3).** Playwright project that (a) runs the Vite dev build in Chromium,
   (b) runs the same suite in WebKit as a WKWebView proxy, (c) runs the packaged Tauri app on Windows
   and macOS at least once per CI run. Per surface: screenshot, `toMatchAriaSnapshot()`, and an
   `@axe-core/playwright` scan. This harness is the product's evidence layer; it must not be
   retrofitted later.
3. **Shell + palette + file tree (day 3–6).** Native menu bar (macOS app menu, Windows menu),
   activity bar, tree, status bar, command palette, all driven by a pure `UiAction` enum with
   JSON-snapshot tests. No framework imports in the reducer.
4. **Editor slice (day 6–9).** CodeMirror 6 on 50k-line and 10 MB fixtures; multi-cursor; IME; bidi
   fixture; LSP completion/diagnostics against a real server; measured latency harness.
5. **Terminal + a11y + packaging (day 9–14).** xterm.js + Rust PTY over a Tauri channel with
   `screenReaderMode`; NVDA and VoiceOver passes on the 10 journeys; signed MSI/NSIS and a notarized
   `.dmg` from CI on both OSes.

### 8.2 Measured gates — all must pass on **Windows 11** and **macOS**, on the reference mid-tier
hardware (not the RTX 3090 dev box)

| # | Gate | Threshold | Method |
| --- | --- | --- | --- |
| G-1 | 50k-line document opens and edits | First paint ≤ 300 ms; p95 keystroke→paint ≤ 16 ms | CDP/Playwright trace on the packaged app |
| G-2 | 10 MB single-file document | Opens ≤ 1.5 s; scrolling stays ≥ 55 fps; no layout stall > 100 ms | trace |
| G-3 | Multi-cursor | 1,000 carets, one edit, one undo, no dropped frames | scripted input + assertions |
| G-4 | IME round-trip | Japanese + Chinese + Korean composition, marked text, candidate window at caret, one undo step, on both OSes | manual + recorded session |
| G-5 | Bidi | Mixed Arabic/Hebrew line: caret at column N in logical text lands at the right visual position; selection spans correctly both directions | fixture + assertions |
| G-6 | Screen reader | NVDA + Narrator (Win) and VoiceOver (macOS) complete the 10 journeys: open, edit, navigate tree, palette, read terminal, review diff, approve agent action | recorded, checked into repo |
| G-7 | axe | Zero violations on shell surfaces; documented exceptions only where a canvas-mode screen reader path exists | CI |
| G-8 | Terminal | 10k lines/s output without dropped frames; a11y mode reads output; copy/paste guards behave per OS | scripted |
| G-9 | Native integration | Menus, clipboard (text/HTML/files), drag in/out, multi-window, computer-use permission prompts on both OSes | manual checklist, receipted |
| G-10 | Packaging | Signed installer on Win; notarized + hardened-runtime `.dmg` on macOS; cold start ≤ 2 s, warm ≤ 1 s; idle RSS ≤ 350 MB; installer ≤ 40 MB + webview prerequisite | measured on clean VMs |
| G-11 | Hot reload | View edit → visible ≤ 1 s | stopwatch |
| G-12 | Determinism | Snapshot suite 20 consecutive runs, zero flakes | CI |

### 8.3 What would falsify the choice

Any one of these sends the decision to the fallback (Rune):

| # | Falsifier | Why it is decisive |
| --- | --- | --- |
| **F1** | G-1 or G-2 cannot be met after CM6 tuning (p95 > 16 ms at 50k lines, or > 60 fps scroll on a mid-tier laptop) | The web substrate is the wrong performance floor; this is the one gap a native GPU framework genuinely fixes |
| **F2** | G-4 fails — CJK or macOS marked-text IME cannot reach parity in the webview | IME is the heaviest requirement and Rune's strongest relative area |
| **F3** | G-6 fails — NVDA/VoiceOver cannot operate the editor and terminal even with screen-reader modes | Accessibility is a procurement gate; Rune's AccessKit-first design is the only credible native answer |
| **F4** | G-9/G-10 fails on a required native surface with no Tauri path (e.g. multi-window with per-window state, or a GPU-heavy panel that cannot hold 60 fps) | Then the shell is the constraint; try Electron (same UI, one Chromium) first, Rune second |
| **F5** | G-10 shows idle RSS > 500 MB or cold start > 3 s after pre-warming | The webview floor is too high for an IDE that also runs a terminal and an agent |
| **F6** | WebView2↔WKWebView divergence costs more than one engineer-day per week across three months | The two-engine tax has become structural; Electron, then Rune |

**What would make Rune primary rather than fallback** (re-score triggers, not now): a tagged release
line with semver, a Windows CI job, a contribution path, and a 1.0 with a deprecation policy — plus a
rope-backed editor. Any two of those would move it from 7.06 to competitive, because its text/a11y/
headless scores are the highest in the table.

---

## 9. Risks and mitigations

### 9.1 Webview divergence (highest)

WebView2 is Chromium; WKWebView is WebKit. Text metrics, IME placement, focus rings, `backdrop-filter`
and AX exposure differ. **Mitigations:** (1) the CI suite runs in Chromium *and* WebKit WebDriver as a
proxy, plus the packaged app at least once per run on real Windows and real macOS; (2) a small
`ui/src/platform/` module is the *only* place `navigator`/engine differences may be branched; (3)
prefer CSS/APIs both engines support; (4) Electron is the pre-agreed escape hatch (UI unchanged) if
divergence becomes weekly cost — that is falsifier F6.

### 9.2 WebView2 runtime dependence on Windows

Windows 11 ships it; Windows 10 needs the Evergreen bootstrapper or a fixed-version runtime.
**Mitigations:** detect at install, bundle the bootstrapper for offline installers, document the
minimum, and test on a clean Windows 11 VM and a Windows 10 VM with no runtime pre-installed.

### 9.3 Memory / startup floor

An IDE that also runs a terminal and an agent has a real budget. **Mitigations:** pre-warm the webview
behind a splash, virtualise every list, keep the agent chat streaming on a worker, run
highlighting/tree-sitter in workers, lazy-load Monaco only if it is adopted, and hold G-10 as a
release gate rather than an aspiration.

### 9.4 Security surface (new risk that native shells do not have)

A webview means XSS is a local-code-execution class bug once Tauri commands are reachable.
**Mitigations:** strict CSP, no remote content rendered in the shell, `withGlobalTauri` off, Tauri
capability allow-lists per window (not app-wide), no `shell`/`fs` permissions on the editor window,
typed IPC with runtime validation on the Rust side, and a fuzz pass on command inputs.

### 9.5 macOS signing, notarization and permissions

Hardened runtime + Developer ID + notarization via App Store Connect API key in CI on a macOS runner.
Computer use adds TCC surfaces: **Screen Recording** (ScreenCaptureKit) and **Accessibility**
(CGEvent input injection) must be requested in context with clear pre-permission UI and a
doctor/settings surface that explains and deep-links to System Settings. Windows adds UAC + Defender
SmartScreen reputation. **Mitigation:** build the signed/notarized pipeline in week two, not at
release — packaging surprises are the classic way to lose a quarter.

### 9.6 Component and supply-chain risk

The advantage of this choice is buying four components; the risk is inheriting four supply chains.
**Mitigations:** pin exact versions and commit `Cargo.lock` + `pnpm-lock.yaml`; `cargo-deny` and
`pnpm audit` in CI with a licence allow-list; vendor critical crates if a maintainer disappears
(Tauri's crates are Apache-2.0/MIT, so `cargo vendor` is a legal and practical freeze); keep
`EditorAdapter` and `TerminalAdapter` interfaces so CM6↔Monaco and xterm.js↔Ghostty-VT remain
swappable.

### 9.7 Upstream contribution and pinning policy

Unlike Rune, Tauri accepts PRs — use that. Policy: pin `tauri` exactly, upgrade on a **scheduled
quarterly** cadence with the snapshot suite as the gate, keep a `docs/upstream-log.md` of patches we
carry, and cap carried patches at three (beyond that, the fork has become the product). Tauri 3.0
alpha is **not** adopted until it has a stable release; plan the 3.x move as one budgeted migration.

### 9.8 Licence

Enforced as a CI gate, not a promise: allowed SPDX set `MIT, Apache-2.0, BSD-2-Clause,
BSD-3-Clause, ISC, 0BSD, Unlicense`; copyleft and source-available (`GPL-*`, `LGPL-*`, `AGPL-*`,
`SSPL*`, `BUSL*`, `FSL*`, `Elastic-2.0`) fail the build. Also check transitive webview/GTK paths —
irrelevant on Windows+macOS, but the allow-list must still be complete so a future Linux port cannot
silently import LGPL. Document the WebView2/WKWebView position: OS components, not redistributed.

### 9.9 Team and bus factor

The chosen stack is the one you can hire for: Rust for the core, TypeScript for the view layer. That
is also the mitigation for the framework risk — if Tauri stalls, the UI code is portable and the Rust
core was never framework-coupled.

---

## 10. Sources

**Verified through registry/repository APIs on 2026-12-02**

- [`crates.io/api/v1/crates/gpui`](https://crates.io/api/v1/crates/gpui) — max version **0.2.2**, published
  **2025-10-22**, Apache-2.0, publisher `mikayla-maki`.
- [`crates.io/api/v1/crates/gpui-unofficial`](https://crates.io/api/v1/crates/gpui-unofficial) — **1.30.2**,
  **2026-11-25**, 72 versions, Apache-2.0, repo `gpui-archipelago/gpui-unofficial`.
- [`api.github.com/repos/anomalyco/rune/releases`](https://api.github.com/repos/anomalyco/rune/releases) —
  `[]` (no releases); [`/tags`](https://api.github.com/repos/anomalyco/rune/tags) — `[]` (no tags).

**Primary per candidate**

- Tauri: [2.12 announcement](https://tauri.app/blog/tauri-2.12/) · [full changelog](https://tauri.app/release/tauri/all-versions/)
  · [3.0 alpha migration](https://v3.tauri.app/start/migrate/from-tauri-2/)
- CodeMirror 6: [features — accessibility and bidirectional text](https://codemirror.net)
- Monaco: [Accessibility Guide](https://github.com/microsoft/monaco-editor/wiki/Monaco-Editor-Accessibility-Guide)
- xterm.js: [`ITerminalOptions.screenReaderMode`](https://xtermjs.org/docs/api/terminal/interfaces/iterminaloptions/)
- Playwright a11y: [`toMatchAriaSnapshot`, `@axe-core/playwright`](https://playwright.dev/docs/accessibility-testing)
- Rune: [repository](https://github.com/anomalyco/rune) · [README](https://raw.githubusercontent.com/anomalyco/rune/dev/README.md)
  · [AGENTS.md](https://github.com/anomalyco/rune/blob/dev/AGENTS.md) · [opencode-rune](https://github.com/anomalyco/opencode-rune)
- GPUI: [crates.io](https://crates.io/crates/gpui) · [gpui-pre](https://crates.io/crates/gpui-pre) ·
  [gpui-component](https://crates.io/crates/gpui-component) · [Zed 1.0](https://zed.dev/blog/zed-1-0) ·
  [AccessKit PR #56065](https://github.com/zed-industries/zed/pull/56065)
- Avalonia: [Avalonia 12 announcement](https://avaloniaui.net/blog/avalonia-12/) ·
  [12.2.1 release](https://github.com/AvaloniaUI/Avalonia/discussions/23058) ·
  [accessibility guidance](https://docs.avaloniaui.net/docs/app-development/accessibility)
- Flutter: [#190507 Windows accessibility state](https://github.com/flutter/flutter/pull/190507) ·
  [desktop support](https://docs.flutter.dev/platform-integration/desktop)
- Compose Multiplatform: [desktop accessibility](https://github.com/jetbrains/kotlin-multiplatform-dev-docs/blob/master/topics/compose/compose-desktop-accessibility.md)
  · [1.9 release notes](https://kotlinlang.org/docs/multiplatform/whats-new-compose-190.html)
- iced: [repository](https://github.com/iced-rs/iced) · a11y absence confirmed by two 2026 audits
- egui: [releases](https://github.com/emilk/egui/releases) · [egui_kittest](https://github.com/emilk/egui/tree/master/crates/egui_kittest)
- Makepad: [repository](https://github.com/makepad/makepad) · Dioxus: [0.7](https://dioxuslabs.com/blog/release-070/) ·
  [Blitz](https://github.com/DioxusLabs/blitz)
- Qt: [QAccessible](https://doc.qt.io/qt-6/qaccessible.html) · [licensing](https://www.qt.io/licensing)
- Slint: [LICENSE](https://github.com/slint-ui/slint/blob/master/LICENSE.md) · [pricing](https://slint.dev/pricing) ·
  [#8148 a11y](https://github.com/slint-ui/slint/issues/8148)
- AccessKit: [accesskit.dev](https://accesskit.dev)

**Repository evidence recovered from `../scraplibrary` git (commit `8b21ddc9`, amended `b3a92643`,
reverted `6e54f520`)**

- `docs/ui-framework-landscape.md` — 13-framework scorecard, migration-cost sensitivity (Qt 8.04,
  Tauri 7.59, Rune 7.00, GPUI 6.01 greenfield).
- `docs/rune-framework-assessment.md` — Rune built and run on this Windows host: 169.1 s cold release
  build, 25.8/29.0 MiB binaries, D3D12, ~105 MiB idle, 1,996 unreleased changelog fragments, 9,298
  tests, bus factor 2.
- `docs/gpui-blocker-audit.md` — 158,360 Rust lines, 1,631 tests, ~20k lines directly GPUI-specific,
  1,628/1,631 tests framework-independent; the five real GPUI blockers.
- `docs/ui-framework-decision.md` — the superseded stay-on-GPUI decision and its 19%-weighted
  migration-cost argument.

**Still-live repository evidence used for baseline numbers:** `../scraplibrary/docs/ui-stack.md`
(measured builds: GPUI 100.4 s/10.5 MiB; egui 59.4 s/14.35 MiB; GPUI+components ~129 s/18.18 MiB),
`../scraplibrary/docs/gpui.md`, `../scraplibrary/docs/terminald.md`,
`../scraplibrary/docs/editor-surface-research.md`, `../scraplibrary/docs/platforms.md`,
`../scraplibrary/docs/rune-adoption.md` (the `rune-highlights` adoption).

---

## 11. Decision log

| Date | Decision | Basis |
| --- | --- | --- |
| 2026-12-02 | UI substrate = Tauri 2 + web UI; Rune = fallback | This document §5–§6 |
| 2026-12-02 | Editor = CodeMirror 6 behind `EditorAdapter`; Monaco is the pre-approved alternative | §4, gate G-1/G-9 |
| 2026-12-02 | Terminal = xterm.js + Rust PTY, `screenReaderMode` on | §4, gate G-8 |
| 2026-12-02 | UI in TypeScript; Rust owns engine/PTY/LSP/computer-use | §4, §6.1 |
| 2026-12-02 | Tauri pinned to 2.12.x; 3.0 alpha not adopted | §9.7 |
| — | Pending | §8 prototype gates on Windows 11 + macOS |
