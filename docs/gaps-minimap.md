# Gap record — the editor minimap (first-party CM6 canvas)

*2026-12-03. Closes matrix row 25's documented minimap drop and the "minimap" half of the editor row
in [`PARITY-GAPS.md`](PARITY-GAPS.md) §3/§4. Governing decision input:
[`research/remaining-alternatives.md`](research/remaining-alternatives.md) §2 — a **first-party canvas
minimap, ~250 LOC, no dependency**, instead of `@replit/codemirror-minimap` 0.5.2 (last release
2023-12-12, a canvas + `crelt` dependency and a second render loop for a decorative surface).

**No release work, no contract revision, no new dependency.** One settings leaf
(`editor.minimap`), one command (`editor.minimap.toggle`), one native View-menu item, one new editor
extension and one new evidence capture.

---

## 1. What was missing (verbatim from the audit)

> **25 | `ide-highlights`** … **minimap dropped with a reason** (no CM6 core minimap; a canvas
> dependency + a second render loop; recorded in evidence §7)
>
> `PARITY-GAPS.md` §3 row 25

The old product never had a minimap (`gpui.md:1984-2358`'s editor surface has no overview column), so
this is **not a parity regression being reclaimed** — it is a gap the rebuild had recorded as an
intentional drop, and the research note showed the drop's two real objections disappear when the
implementation is ours: no dependency, and an `aria-hidden` decoration with no keyboard/focus
surface.

## 2. What landed

### 2.1 The extension (`apps/codedon/src/lib/editor/minimap.ts`, new)

A `ViewPlugin` owns one `<canvas class="cm-minimap" role="presentation" aria-hidden="true">` appended
to the editor root (`title="Document minimap"`; no `tabindex`, no ARIA control, not in the tab order
— the line-number gutter, outline and Problems panel remain the accessible overview).

- **Device-pixel-ratio aware**: the backing store is `clientWidth/clientHeight × devicePixelRatio`,
  the context is scaled once and the base cache uses the same transform; a DPR change recreates both
  stores.
- **One coalesced rAF per visible redraw**: every dirty signal schedules at most one
  `requestAnimationFrame`; a second signal before the frame is a no-op. Document changes mark the
  overview cache dirty and **defer both the rebuild and the redraw to a 120 ms burst debounce** (the
  only work on the keystroke path is two flags and one timer reset — a visible draw in the
  keystroke frame was measured at +5–8 ms on the 50k editor perf gate). Scrolling is the exception:
  a passive `scroll` listener schedules the overlay draw, so the viewport rectangle tracks the
  scroller at frame rate using only cached sizes and `scrollTop`/`EditorView.contentHeight` — no
  layout-flushing read in a keystroke frame.
- **One pass over the document's lines**, cached in an offscreen canvas: `doc.iterLines()` is
  projected into `LineShape { indent, end, runs }` (columns, not character offsets — tabs expand to
  the next tab stop, trailing whitespace is trimmed, blank lines paint nothing). A
  viewport-height-bound document paints the non-whitespace **runs** at their own columns
  ("token-ish blocks", runs capped at 32/line so a minified line is still one block) and never lets
  a line grow past 4 px, so a short file is a strip at the top rather than a few giant bars; above
  that, each pixel row aggregates its share of lines into one **indent→extent density block** — the
  50k-line case is `O(lines)` work, `O(rows)` drawing.
- **Viewport overlay**: `scrollTop / scrollHeight × height` with `clientHeight / scrollHeight ×
  height`, clamped to the canvas; painted in `--accent` (16% fill + 55% top/bottom edge) over the
  cached base.
- **Click/drag selects and scrolls**: pointer y maps to a line by document fraction. Pointer-down
  dispatches a cursor at that line and centers it (`EditorView.scrollIntoView(y:"center")`),
  pointer-drag extends the selection from the press anchor to the current line and keeps scrolling;
  the editor takes focus (`view.focus()`) so the next keystroke edits, the canvas never does.
  Pointer capture is used when available and the canvas has `touch-action: none`.
- **Theme updates**: the shell's documented `codedon:theme` event (`AppShell.tsx`) and a
  `prefers-color-scheme` listener clear the palette cache and repaint; every colour is a design token
  (`--text-muted` ink, `--accent` viewport, `--surface-1` background, `--border-subtle` divider —
  added to `lib/editor/theme.ts`), so forced-colours/high-contrast stay token-driven.
- **Bounded, with a typed reason**: above **2 MiB of UTF-16 text** (`document_too_large`) or
  **150,000 lines** (`too_many_lines`) the canvas is hidden, the reserved column is released and the
  reason is published on the editor root (`data-minimap-disabled`) and the canvas
  (`data-disabled-reason`). 50,000 lines is enabled and measured below.
- **Layout**: the canvas is 72 px on the pane's right edge (CSS width); the scroller reserves the
  same column with an **inline** `margin-inline-end` (`canvas.offsetWidth`), not an editor-root class
  — CodeMirror owns the root `class` attribute through its `editorAttributes` facet, while the
  scroller's margin is untouched by it. A canvas is a replaced element, so the theme also sets
  `height: 100%`; without it, `top: 0; bottom: 0` resolve to the intrinsic backing-store height.
- **No external dependency**: canvas 2D, `ViewPlugin`, `requestAnimationFrame` only.

### 2.2 Live wiring (`extensions.ts`, `Editor.tsx`)

`minimapCompartment` is reconfigurable: `createEditorState` installs the plugin only when
`editor.minimap` is on **and** the document tier is `t1` (the T2 degradation and the T3 streamed
viewer never paint it). `Editor.tsx` reads the setting from the resolved snapshot, mounts with it,
and reconfigures the **live** view when the setting changes (`setMinimap`) — only the minimap plugin
is destroyed/created, so selection, undo history and every other extension survive. The setting
applies while the editor is open and when the tab panel is re-attached (Settings → Explorer).

## 3. Settings, command and menu

### 3.1 Why the default is **on**

`editor.minimap` defaults to **on**, as research §2 recommends for T1 documents. The old product had
no minimap, so there is no parity claim and no captured-surface regression: it is a new, small
overview column, it is `aria-hidden`, and the Settings switch is the one-click opt-out. (The
alternative — default off — would have made a shipped feature invisible by default; the parity
capture is regenerated to show it, per the same research bullet.) Documents over 2 MiB and T2/T3
documents are off regardless, with the reason named in the row description and the data attribute.

- **Catalog row**: `editor.minimap`, section Editor, label "Minimap", scope `userandworkspace`,
  switch, shipped; description names the 2 MB limit. Rendered by the existing Settings → Editor
  section; persisted through the existing `settings_set` write path (schema-validated, digest-guarded)
  and surfaced in the resolved snapshot. Rust unit test:
  `the_minimap_setting_defaults_on_and_round_trips_through_a_partial_file`.
- **Command**: `editor.minimap.toggle` (category View, `when: always`, palette spec
  "Toggle Minimap"). Runtime flips the persisted setting and announces `Minimap: off.`/`on.`.
- **Default chord**: `Mod+Alt+N` (preferences band; not reserved and unique in the compiled table).
- **Native menu**: View → "Toggle Minimap" (one command per item, so the menu accelerator is resolved
  from the same keymap snapshot).
- Generated artifacts re-blessed with
  `cargo test -p codedon-config --test artifacts -- --ignored export_artifacts` and
  `node tools/gen_b6_fakes.mjs`: `contract/commands.json`, `contract/default-keymap.json`,
  `contract/settings.schema.json` (keymap vectors unchanged — no chord conflict).

## 4. Tests and evidence

### 4.1 Unit (node/jsdom) — `lib/editor/__tests__/minimap.test.ts` (14 tests)

- `lineShape`: space columns, tab stops at 2/4, tabs measured as columns inside the line (not
  character offsets), blank lines (`end === indent`), token-ish runs, the 32-run cap keeps the tail;
  `projectLineBuckets`: per-line rows, bucket aggregation of a line share,
  single-line document, trailing empty line (a newline-terminated document's last line never widens
  the overview), empty projection, no NaN/negative extents; `minimapDisabledReason` boundaries
  inclusive at 2 MiB / 150k lines and typed above them.

### 4.2 Browser mode — `lib/editor/__tests__/minimap.browser.test.ts` (13 tests × Chromium + WebKit)

Canvas mounted with `aria-hidden`/`role=presentation`, no focusable node, scroller column reserved,
DPR-sized backing store, **base ink actually present** (a pixel sample away from the overlay);
one-frame coalescing of ten transactions; viewport overlay moves on scroll and stays inside the
canvas; theme event repaints; click moves the caret to the clicked fraction and scrolls; drag selects
the anchor→head line range; setting-off and T2 states remove it; reconfiguration keeps selection;
150k-line document disables with `too_many_lines`; canvas removed on destroy; **50k-line smoke**:
`data-lines` 50 000, one bounded first paint and one bounded incremental rebuild, no per-frame
full-document work. Measured on the gate host (2026-12-03): first draw **5–11 ms**, debounced
rebuild draw **≤ 0.2 ms**, ~3 base paints at mount (layout settle), rows = canvas height.

### 4.3 Playwright (Chromium + WebKit) — `e2e/gaps.minimap.spec.ts` (5 tests; capture is Chromium)

- on by default (`aria-hidden`, `role=presentation`, `data-lines`), Settings → Editor switch is
  checked, toggling it records `settings_set {id:"editor.minimap", value:false}`, returning to the
  document shows the minimap gone, and the palette's "Toggle Minimap" command persists `true` and
  brings it back **live**;
- clicking the minimap moves the caret to a line > 350 of 601 and scrolls the editor;
- dragging selects a line range (`selectionBackground` painted) and scrolls;
- **axe stays at 0** wcag2a/wcag2aa violations with the minimap mounted;
- Chromium capture `docs/evidence/gaps-minimap/ide-minimap.png` + `.aria.txt`.
- the existing 50k-line editor performance journey (`e2e/editor.spec.ts`) now runs with the minimap
  default-on and keeps its recorded budgets: Chromium `step7-perf` **p50 5.9–6.1 ms, p95 9.7–10.2 ms**
  against the 16 ms gate, mount→paint **257–284 ms** against 300 ms, scroll **~150 fps** against 55
  (measured under the shared host's concurrent agent load; the same run with the minimap forced off
  in the fixture was p95 12.6 ms, so the landed cost is inside run-to-run noise).

### 4.4 Rust gates

`cargo test -p codedon-config` (catalog/settings/keymap/menu units + the artifact drift gate) and
`cargo fmt`/`clippy` for the touched crate. The catalog, command, keymap and menu drift tests are the
gates that keep the webview registry, the generated artifacts and the native menu one table.

## 5. Verification runs (2026-12-03, this host)

| gate | command | result |
| --- | --- | --- |
| Rust fmt | `rustup run 1.99.0 cargo fmt -p codedon-config -- --check` | PASS |
| Rust clippy | `rustup run 1.99.0 cargo clippy -p codedon-config --all-targets --locked -- -D warnings` | PASS |
| Rust tests | `rustup run 1.99.0 cargo test -p codedon-config --locked` | **70 lib + 7 artifact tests PASS** (including the settings/catalog/keymap/menu units and the four artifact drift gates) |
| Web format | `pnpm fmt:check` | PASS |
| Web lint | `pnpm lint` | PASS (the `src/lib/**` DOM-free boundary rule holds for `minimap.ts`: it uses the editor's owner window/document, never the globals) |
| Typecheck | `pnpm typecheck` | PASS |
| Unit + component | `pnpm test` | **485 passed** (43 files; includes the 14 minimap projection cases) |
| Browser-mode CM6 | `pnpm test:browser` | **56 passed** (4 files × Chromium + WebKit; includes 13 minimap cases per engine) |
| Production build | `pnpm build` | PASS |
| Playwright (all specs, Chromium + WebKit) | `npx playwright test --workers=2` | **361 passed, 69 skipped, 0 failed** (exit 0); an earlier run had 4 WebKit retries (trace-artifact `ENOENT` on `gaps.inspect`/`gaps.library`), all green on retry — test-infrastructure flakes, not the minimap |

The 50k editor gateway is the number that matters for this feature, because the minimap is on by
default there: the same `e2e/editor.spec.ts` journey passes with **p50 5.9–6.1 ms / p95 9.7–10.2 ms**
against the 16 ms keystroke→paint gate, **~150 fps** scroll against 55, and mount→paint 257–284 ms
against 300 — the keystroke path itself does no minimap work (a per-keystroke draw was measured and
moved behind the debounce, see §2.1).

## 6. Honest remainder (not hidden)

- **Monochrome by design in v1**: the overview is one ink tone from `--text-muted`; per-token colours
  would mean `highlightTree` work per rebuild and a second measured step. The rows/lines/indent
  structure is what a glance needs.
- **T2/T3 documents have no minimap** (the research decision: T1 only). A T2 document keeps the
  regular editor chrome; the Settings row is the same setting, so this is a documented tier rule, not
  a per-document toggle.
- **No keyboard/AT surface** by design: it is decoration (`aria-hidden`), exactly like a scrollbar's
  map; keyboard navigation and the accessible overview remain the editor, outline and Problems.
- **2 MiB / 150k-line cap** with a typed reason; a squashed 50 MB overview would not be a glance.
- **Not part of the 35 committed old-capture set** (the old product had none): the new capture is
  `docs/evidence/gaps-minimap/ide-minimap.png`; the parity harness still owns `ide-highlights`, whose
  capture now includes the minimap (research §2's stated expectation).
- **Real-webview pixel/DOM parity is gate-4 territory**: Playwright's Chromium/WebKit are proxies, not
  WebView2/WKWebView (`docs/parity/WEBVIEW-A11Y.md`); the canvas code paths are identical but the
  real-webview run remains `[NOT RUN]` with the rest of gate 4.

## 7. Files

- `apps/codedon/src/lib/editor/minimap.ts` (new), `lib/editor/theme.ts` (minimap tokens + layout),
  `lib/editor/extensions.ts` (`minimapCompartment`, `setMinimap`, T2 drop), `components/Editor.tsx`
  (initial + live setting, T1-only).
- `apps/codedon/src/lib/model/settings.ts`, `lib/model/commands.ts`,
  `lib/model/commandsRuntime.ts`, `src/test/b6Fakes.ts`, `e2e/bridge.ts` (mutable settings snapshot),
  `e2e/gaps.minimap.spec.ts` (new), `lib/editor/__tests__/minimap.test.ts` (new),
  `lib/editor/__tests__/minimap.browser.test.ts` (new).
- `crates/config/src/settings.rs`, `catalog.rs`, `command.rs`, `keymap.rs`, `menu.rs`;
  `contract/settings.schema.json`, `contract/commands.json`, `contract/default-keymap.json`;
  `apps/codedon/src/test/b6DefaultKeymap.ts` (regenerated).
- `docs/gaps-minimap.md` (this file), `docs/PARITY-GAPS.md`,
  `docs/evidence/gaps-minimap/ide-minimap.png` + `.aria.txt`.
