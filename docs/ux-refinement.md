# UX refinement: the 2026 chrome pass

*Codedon `apps/codedon` (head `4b6459e`), 2026-12-04. App/UI only — no release work, nothing
committed. Evidence: [`docs/evidence/ux/`](evidence/ux/).*

This pass refines the **coding ergonomics** and **visual quality** of the shell: the chrome that is
always on screen (activity bar, sidebar, tab strip, editor chrome, dock, status bar) plus the Home and
Settings destinations. It is measured, not impressionistic: every claim below is checked by
`e2e/ux-refinement.spec.ts` in the production bundle, in Chromium (the WebView2 proxy) and WebKit
(the WKWebView proxy), at 1280×720 and 1440×900.

---

## 1. Standards the pass is measured against

The principles are taken from current first-party guidance; no assets, glyphs or theme files were
copied from any product.

| Source | Principle used here |
| --- | --- |
| **VS Code — *Modernizing the VS Code UI*** (2026-10-15) — <https://code.visualstudio.com/blogs/2026/10/15/modern-ui> | One shared system of spacing/typography/surface/token rules; a **connected active tab** instead of a floating pill; **editor tabs** are where labels and actions competed for space; the **status bar** should fit information rather than spend width on spacing; **panel separators/resize controls** must be discoverable without being visually distracting; **Layout Density** as the answer to "more spacious is not better if I see less code"; the 2026 pass **removed all-caps labels**; `activityBar.compact` for narrow windows. |
| **VS Code — modern UI workbench tokens** — <https://github.com/microsoft/vscode/blob/main/src/vs/workbench/contrib/modernUI/README.md> | Named tokens for surfaces, borders and chrome instead of per-component values; theme/high-contrast fallbacks. |
| **JetBrains — New UI / Compact mode** — <https://www.jetbrains.com/help/idea/new-ui.html> | Tool windows and toolbars are chrome, not content: consistent header heights, reduced paddings in compact mode, smaller icons/buttons for 11–13″ screens, one typography ramp for UI vs code. |
| **Apple HIG — Sidebars / Toolbars** — <https://developer.apple.com/design/human-interface-guidelines/sidebars>, <https://developer.apple.com/design/human-interface-guidelines/toolbars> | The sidebar is a navigation surface with its own material/hierarchy, not a stack of nested cards; the functional layer (chrome) floats above the content layer; group hierarchy with disclosure instead of decorative borders. |
| **Microsoft Fluent / Windows spacing + type ramp** — <https://learn.microsoft.com/en-us/windows/apps/design/style/spacing>, <https://learn.microsoft.com/en-us/windows/apps/design/style/typography> | 4-px spacing ramp and semantic gutters (8/12/16), a type ramp where caption (11–12) is for confined chrome and body for content, and focus visuals that are shape + colour, never colour alone. |
| **Zed — appearance and UI/UX checklist** — <https://zed.dev/docs/appearance>, <https://zed.dev/docs/development/ui-checklist> | Minimal chrome: the code is the interface; one quiet surface hierarchy; UI typography legible at small sizes; focus, hover and active are one language across panels, tabs and the status bar. |

## 2. What the audit found (before)

Run at the current head, production build (`vite build` + `vite preview`), via
`e2e/ux-refinement.spec.ts` with `UX_CAPTURE=before`. Measurements are
`getBoundingClientRect()`/computed-style facts, not estimates.

| # | Finding | Measurement |
| --- | --- | --- |
| 1 | **The activity bar overflowed the shell at 720 px.** 15 destinations × 36 px + gaps = 745 px for a 696 px row, so the whole shell grew to 745 px, the status bar was pushed **below the viewport**, and the page scrolled by 25 px (the tab strip was clipped at the top on every surface). | `.cd-activity` 745 px in a 720 px window; `.cd-status` at y=720 (offscreen); 4 clipped chrome regions; `window.scrollY=25`. |
| 2 | **Three activity glyphs were missing** in the Windows/WebKit fallback fonts (`⧖`, `⛓`, `⑂` painted as tofu) and the rest had mixed optical sizes. | Screenshot `before-shell.png`. |
| 3 | **138 px of stacked editor chrome** at 720: tab strip (34) + a duplicate document header (37) + the language bar (67). The path was printed twice, four nested borders separated it, and the language actions were nine boxed buttons. | `.cd-editor-host` began at y=113; `cd-editor-toolbar` + `cd-lsp-bar` + tab strip = 138 px. |
| 4 | **Tabs had no close affordance** (only a hidden `⋯`), no overflow menu, and every tab carried a 📌 marker (the model pins on open), so the strip read as noise. | `before-shell.png`. |
| 5 | **No resize affordances**: the sidebar was fixed at 280 px and the dock at 46 %, with no handle and no keyboard path. | `.cd-dock` 46 % → the editor only had 36.7 % of a 720 px window when the dock was open. |
| 6 | **The status bar was one flat row**: no cursor position, language, encoding/EOL or problems count; connection, contract, version and transport all at the same emphasis; items 16.5 px tall. | `.cd-status-item` 16.5 px; no editor facts. |
| 7 | **Settings rows were cards** (a border per row, inside the page gutter) and the page title was 15 px while the search field spanned the full 1200 px. Home used all-caps headings and a left-anchored 1100 px column, leaving dead space on wide windows. | `before-settings.png`, `before-home.png`. |
| 8 | **Dock tabs were boxed file-tabs** and the dock close was a text button; no splitter. | `before-panel.png`. |
| 9 | **Inconsistent scroll/focus language** (only `.cd-scroll` styled; several `:focus-visible` offsets), and density only changed padding — chrome heights did not respond. | — |

Before evidence: [`docs/evidence/ux/before-shell.png`](evidence/ux/before-shell.png),
[`before-settings.png`](evidence/ux/before-settings.png),
[`before-home.png`](evidence/ux/before-home.png),
[`before-panel.png`](evidence/ux/before-panel.png) (+ `-1280x720` variants, `before-home-empty.png`,
`before-sidebar-empty.png`, aria snapshots under `evidence/ux/aria/`).

## 3. What changed

### Tokens and the shared foundation
- `src/styles/tokens.css`: a real chrome token set — `--chrome-header-height`, `--tab-strip-height`,
  `--status-bar-height`, `--control-height-sm/md`, `--text-2xs`/`--line-height-*`, splitter/scrollbar/
  motion tokens, and **semantic aliases** for the legacy `--surface-raised`, `--text-tertiary`,
  `--cd-*` names (previously undefined, so those components silently used hard-coded grey fallbacks
  that did not match the token palette). `data-density="compact"` now shrinks the chrome **heights**
  too (header 34→30, tabs 34→30, status 26→24, activity bar 48→44, controls 24→22).
- `src/styles/global.css`: one scrollbar language (`scrollbar-width: thin` + WebKit thumb tokens),
  a `::selection` colour, `line-height` from a token, and one 2 px focus ring with a 1 px gap.
- `src/components/Icons.tsx` (new): 31 hand-authored 24-unit-grid line icons with a single stroke
  width, `currentColor` and `aria-hidden`. This fixes the tofu glyphs and gives the activity bar a
  consistent optical size (19 px in the bar, 12–14 px in controls).

### Activity bar
`src/components/ActivityBar.tsx`: icons instead of characters; 32×32 px targets (28 px in compact)
with 1 px gaps so **all 15 destinations fit 720 px**; the destinations are grouped into four lists
with hairline dividers; the background is the same surface as the sidebar (no double border); every
tooltip now includes the default chord (`Ctrl+Shift+E`, `Ctrl+Shift+F`, `Ctrl+Shift+D`, `Ctrl+,`),
read from the keymap contract rather than hard-coded handlers.

### Sidebar
`shell.css` + `AppShell.tsx` + `ChromeResizers.tsx` (new): the sidebar header shares the 34 px
chrome header height with the tab strip, the all-caps `EXPLORER`/`SEARCH` title became sentence case,
and a real **splitter** (`role="separator"`, `aria-label="Resize the sidebar"`, 200–480 px) sits on
the trailing edge: drag, ArrowLeft/Right (16 px), Home/End and double-click. The value persists in
`localStorage` (same for the dock) and is applied through the `--sidebar-width` token.

### Tabs
`src/components/editor/EditorWorkspace.tsx` + `shell.css`:
- a **connected active tab**: the selected tab joins the editor surface, with one 2 px accent line at
  its top instead of an underline separated by borders; inactive tabs are flat (no per-tab borders);
- **close on hover/active/focus** (× inside the tab, 20 px glyph in a 34 px row) plus the existing
  `Ctrl+F4` / `Ctrl+Alt+W` and the tab context menu (right-click / Shift+F10);
- the 📌 marker was removed (every tab is pinned by the model — the marker was pure noise) and the
  per-tab `⋯` was retired;
- a trailing **command-palette button** (the command-center affordance in the tab bar, `Ctrl+K`) and
  an **“All open tabs” overflow menu** that lists every tab (activate) and offers Close all;
- tab labels ellipsize, the strip scrolls horizontally without a visible scrollbar, and the strip is
  `aria-label="Open files"` exactly as before.

### Editor chrome
`EditorLspBar.tsx`, `Editor.tsx`: the duplicate 37 px document header is gone. The language bar now
opens with **one row**: breadcrumbs (path, still navigable), dirty marker (`.cd-editor-title`, the
selector the editor tests use), the engine's document note, and Save. Below it, the language actions
are a **single ghost row** (22 px buttons, border only on hover) instead of nine boxed buttons.
Net: 138 px → 88 px of stacked chrome at 720 px. The editor also publishes its selection as a
`codedon:editor-selection` window event (the editor owns selection; no shell state was added).

### Bottom dock and panel
`shell.css` + `ChromeResizers.tsx`: flat dock tabs with an accent underline and **no boxes**; the
selected tab connects to the panel; the text Close became a 24 px quiet button; a horizontal
**splitter** (`aria-label="Resize the bottom panel"`, 18–70 %, ArrowUp/Down, Home/End, double-click)
replaced the fixed-height dock. The default stays at the previous **46 %** (the B3 Checks, B5 task
panes and the B4 debug grid were laid out to fit it at 720 px; measured at 38 % the debug panes
collapse under the console and the Checks pane becomes an unfocusable scroll region), but the dock is
now genuinely resizable — down to 18 % for a maximal editor when only a log tail is open, up to 70 %
for a terminal-heavy session. The dock/editor surfaces share the editor tone.

### Status bar
`src/components/StatusBar.tsx`: explicit hierarchy.
- **Left (connection):** engine state as a word + dot (`Ready`), then the secondary facts (contract
  pair, engine version, transport, missed-event warning) at muted emphasis at 11 px.
- **Right (coding context):** a clickable **problems** count (`⚠ 0 · 0`, opens the Problems view),
  **cursor** (`Ln 2, Col 10`, published by the editor), **language** (`rust`), **encoding/EOL**
  (`UTF-8 · LF`, from the engine's `DocumentMeta` — never inferred), **branch** (existing menu),
  workspaces, pending chord, keymap conflicts and theme.
- Items are 22 px tall inside a 26 px bar; the two real buttons (problems, branch) are 24 px, reaching
  the WCAG 2.2 minimum target size without increasing the chrome more than 2 px.

### Home and Settings
`shell.css`: Home content is a centred 1180 px column (no more dead right gutter), headings are
sentence case (the all-caps transform is gone), buttons/cards share the rounded-token language.
Settings gets a sticky, quieter header (18 px title, search capped at 560 px), a rail with an accent
bar instead of a bordered pill, and **hairline rows instead of a card per setting** (one border
family fewer). Empty states share one quiet treatment (welcome card, empty sidebar panel).

### Defects the audit surfaced and fixed along the way
These were not in the brief, but they made the 1280×720 coding viewport dishonest or an action
unreachable, so they are part of the same measured pass:
- **Library Scrapbooks candidates table** (`shell.css`): six column widths summed to 100 % for seven
  columns, so the seventh (Context) had zero width and its "Pack" action sat off the right edge at
  1280 px — the click landed on the table header instead of the button. The widths now sum to 100 %
  for all seven columns, the sticky header cannot cover a scrolled-into-view row action
  (`scroll-margin-block`), and the detail column has one scroll context instead of two nested ones.
  This restored the existing Reposcrap browser journey (which had started failing against the fixed
  shell height, not against the action itself).
- **Status-bar problems button** (`StatusBar.tsx`): the visible `0 · 0` count is now part of its
  accessible name (axe `label-content-name-mismatch`, WCAG 2.5.3) and the name no longer duplicates
  the "Problems" activity button's name, so role queries stay unambiguous.
- **Legacy component tokens** (`tokens.css`): the B1–B8 component CSS used `--cd-*` /
  `--surface-raised` names that were never defined. Mapping them to the semantic tokens is what lets
  the panels share the palette; the mapping was checked against the existing axe contrast gate (the
  muted aliases resolve to the secondary text token so text on selected/accent surfaces still
  reaches 4.5:1).

## 4. Measurements (before → after)

Production bundle, Chromium project; the same spec runs in WebKit. Full JSON:
[`evidence/ux/measurements/`](evidence/ux/measurements/).

| Measurement | Before | After | Δ |
| --- | --- | --- | --- |
| Editor host height, 1440×900 shell | 738 px | **786 px** | +48 px (+6.5 %) |
| Editor share of window, 1440×900 | 82.0 % | **87.3 %** | +5.3 pt |
| Stacked editor chrome, 1280×720 | 138 px | **88 px** | −50 px (−36 %) |
| Editor host y, 1280×720 | 113 px | **88 px** | −25 px |
| Shell height at 1280×720 | 745 px (clipped) | **720 px** | fits |
| Status bar visible at 1280×720 | no (y = 720) | **yes** (y = 694) | fixed |
| Clipped chrome regions, 1280×720 | 4 | **0** | fixed |
| Activity bar content height, 1280×720 | 745 px (overflow) | **696 px** (fits) | −49 px |
| Dock editor share, dock open, 1280×720 | 36.7 % | **38.9 %** | +2.2 pt |
| Editor host height, dock open, 1280×720 | 264 px | **280 px** | +16 px (+6 %) |
| Dock default share | 46 % fixed | **46 % default**, draggable 18–70 % | affordance added |
| Status bar items | 16.5 px tall, no editor facts | 22 px, problems/cursor/language/encoding | — |
| Chrome header heights | 33.5 / 34 / dock 31 px | **34 / 34 / 34 px** | aligned |
| Activity button target | 36×36 | **32×32** (28 compact) | still ≥ 24 |
| Tab strip closing affordance | hidden `⋯` only | **× on hover/active + overflow menu + ⌘K** | — |
| Activity icons with tofu | 3 of 15 | **0** | fixed |
| All-caps chrome labels | sidebar + Home headings | **none** | 2026 UI rule |

Density is measured by a spec assertion too: switching `data-density="compact"` shrinks the activity
bar width, tab bar and status bar through the tokens (`compact density tightens the chrome…`).

## 5. Evidence

All under `docs/evidence/ux/` (written by the final build, left uncommitted with the change):

- `before-{shell,settings,home,panel}.png` and `-1280x720` variants; `before-home-empty.png`,
  `before-sidebar-empty.png`.
- `after-{shell,settings,home,panel}.png` and `-1280x720` variants; `after-home-empty.png`,
  `after-sidebar-empty.png`.
- `aria/{before,after}-{shell,settings,home,panel,home-empty}.yml` — full `ariaSnapshot()` trees.
- `measurements/{before,after}-{surface}-{1280,1440}.json` — boxes, font sizes, padding, gaps,
  editor viewport share, overflow, clipped regions, small targets, chrome row heights.

## 6. Gates run

All from `apps/codedon`:

| Gate | Result |
| --- | --- |
| `pnpm fmt:check` | clean (Prettier applied to the changed files) |
| `pnpm lint` | clean |
| `pnpm typecheck` (app + tests + tooling) | clean |
| `pnpm test` (Vitest, 49 files) | **582/582 passed** |
| `pnpm build` (production bundle) | clean |
| `pnpm test:e2e` (Playwright, Chromium **and** WebKit, 24 functional spec files) | **336 passed, 0 failed** (4 skipped; 2 flaky passed on retry), exit 0, 3.9 min |
| Capture specs (`*.captures.spec.ts` and the phase specs that regenerate `docs/evidence/**`) | not re-run in bulk: they rewrite the committed phase/parity evidence outside this task's scope. The capture-bearing specs that also assert behaviour (`b3.spec.ts`, `b8.projects.spec.ts`, `debug.spec.ts`) were run and pass in both projects. |
| axe `wcag2a`/`wcag2aa`/`wcag21a`/`wcag21aa`, 4 audited surfaces × 2 projects | **zero violations** |
| `e2e/ux-refinement.spec.ts`: viewport/clipping/target measurements, resize keyboard path, aria landmarks, keyboard-only chrome path, density | passing in both projects |

## 7. Remaining (honest limits)

- **Real webview/screen reader still `[NOT RUN]`** for this pass: the captures are the production
  bundle in Chromium/WebKit proxies (WebView2/WKWebView proxies), as recorded in the repository's
  existing evidence policy. No macOS run was available.
- **Target size**: the status-bar facts are text (not controls) and the splitter handles are 6–7 px
  wide by design (a splitter is a continuous control, and a 24 px handle would visually double the
  boundary). The two status-bar buttons and the dock/tab controls now reach 24 px; the remaining
  sub-24 px boxes are listed in `measurements/*.json` (`smallTargets`) rather than hidden.
- **The activity bar now fits 720 px, but 15 top-level destinations is more than a 48 px column can
  present comfortably.** A future pass should consider a "More…" overflow or folding less-used
  destinations (Library/Receipts/Jobs/Workflows) into a single "Work" destination; the grouping
  dividers added here are the low-risk step.
- **Dock panel bodies are unchanged** in this pass (Tasks/Tools/Output/Debug/Terminal markup and
  their own CSS): only the dock's chrome (tabs, splitter, close, surface) was refined. Their internal
  card borders/padding are still phase-specific and were outside this pass's four audited surfaces.
- **The tab close control is an `aria-hidden` pointer affordance**, matching the product's existing
  tab-action pattern; the keyboard paths are `Ctrl+F4`/`Ctrl+Alt+W`, the tab context menu
  (right-click/Shift+F10) and the trailing "All open tabs" menu. A future pass should make the close
  control itself focusable once React Aria's `Tab` exposes a supported nested-action slot.
- **Native window chrome** (Tauri title bar, traffic lights) is not in the webview and was not
  measured; the new `--chrome-header-height` is ready for a native title bar integration.
- The **Home/Settings content** changes are styling-level (hierarchy/density); no settings schema or
  behaviour changed, and the density setting remains the existing `appearance.density` toggle.
