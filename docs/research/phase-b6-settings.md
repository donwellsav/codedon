# Phase B6 stack research — settings, keymap, command palette, quick open, welcome/onboarding, about/updates

*Research record. Written 2026-12-02. Scope: **Phase B6** of [`../PARITY.md`](../PARITY.md) — the old
product's `settings`, `settings-search` and `settings-about` surfaces, its `palette` and `quickopen`,
its `home` welcome and five-step onboarding, the keymap editor, the palette/quick-open ranking, and
the theme token boundary; plus the settings/config/keymap machinery the old app carried in
`desktop/gpui/src/{settings,keymap,palette,welcome,onboarding}.rs` and the contract surface the new
repo still lacks (a setup/doctor read path and a recent-files source).

Governing decisions are [`../rebuild-core-architecture.md`](../rebuild-core-architecture.md) §2.3
(two-hop IPC, the shell command surface includes `settings_*`), §2.4 (restart semantics), §8.1–§8.3
(files on disk, JSONC settings, the keymap resolution requirement), §8.4 (secrets never in settings),
§9.1/§9.4 (the shell is the only OS-facing layer and the webview has no OS capability), §9.5
(updates are B7), §12 (licences), §14 (phases); [`../DECISIONS.md`](../DECISIONS.md) 1–4; the B1/B2/B3
records; the step-4 config research ([`step-4-storage-stack.md`](step-4-storage-stack.md) §8, §11.2),
the step-6 UI research ([`step-6-ui-stack.md`](step-6-ui-stack.md) §4.4, §8, §10) and the step-8 search
record ([`step-8-index-lsp-dap.md`](step-8-index-lsp-dap.md) §6). PARITY's no-cut gate applies: the
five old captures B6 owns (`settings`, `settings-search`, `settings-about`, `palette`, `quickopen`)
plus `home` — which PARITY currently assigns to the step-6 shell even though step 6 shipped no Home
surface, a stale-owner finding recorded in §16 — must be **ported and asserted**, not approximated,
and nothing is silently cut.

**This document changes no application code and no governing document.** It is a decision input:
recommendation, exact pins, verified facts, risks, B6 gates, and a numbered list of proposed edits to
PARITY / architecture / contract / DECISIONS (proposed, **not applied**).

Evidence tags are the architecture document's own: `[VERIFIED]` = checked against published metadata,
a source file or a spec, and the check is named; `[MEASURED]` = a number produced by a command on
this machine and quoted with the method; `[PAIR]` = read from a source document or code path, cited;
`[INFERENCE]` = engineering judgement from the evidence; `[PLANNED]` = decided but not yet true of
code; `[UNVERIFIED]` = assumed and must be discharged at the B6 gate named.

**Reference convention.** An unqualified `§n.m` is `docs/rebuild-core-architecture.md`. "Old repo"
means `D:\ai projects\storytold\scraplibrary` (read-only; it is the working product until parity).
"New repo" is `D:\ai projects\storytold\codedon` at scaffold steps 1–10 + B1 + B2 + B3 (working tree).
New-repo paths are cited as `crates/…`, `apps/codedon/…`, `contract/…`, `docs/…`.

---

## 0. The stack in one page

| layer | chosen | version (2026-12-02) | licence | why in one line |
| --- | --- | --- | --- | --- |
| **settings ownership** | a new **`crates/config` (`codedon-config`)** crate linked by the **shell**; settings/keymap are **files on disk** written by the shell through Tauri commands; the engine is a *reader* only (B6 wires no engine-owned setting) | no wire contract change for settings | MIT OR Apache-2.0 (ours) | the settings UI must work **when the engine does not** (a bad config or a failed engine is exactly when a user needs it); a `/v1/settings` API would put the fix behind the failure (§4.1) |
| **JSONC parse** | **`jsonc-parser`** (`serde`, `cst`) with an explicit policy (`allow_comments`, `allow_trailing_commas`; everything else off) | `=0.34.0` (2026-09-27, latest) | MIT | step-4's measured matrix stands; the CST is the write path, so comments and formatting survive (§4.4) |
| **schema + validation** | **`schemars`** generates `contract/settings.schema.json` (drift-gated); **`jsonschema`** (`default-features = false`) reports every bad key at once; **`serde_path_to_error`** names the field on the typed path | `=1.2.3` (2026-10-12), `=0.64.1` (2026-12-02, **same-day**; measured by step-4), `=0.1.20` (2025-09-15) | MIT / MIT / MIT OR Apache-2.0 | schema is the compatibility/drift contract; validation is for reporting, typed serde is truth (§4.5) |
| **settings write** | **`atomic-write-file`** + CST edit + a file-digest precondition; shell is the only writer | `=0.3.1` (2026-08-11) | BSD-3-Clause | a settings write can never be a half file; an external edit is a conflict, not an overwrite (§4.8) |
| **keymap model** | **`keyboard-types`** (`serde`) W3C `Code` + a first-party chord/sequence parser, context resolver, conflict detector and "which command runs here?" inspector, all in `codedon-config`; `keymap.json` is JSONC | `=0.8.3` (2025-10-02, latest) | MIT OR Apache-2.0 | unknown key names become load-time errors; multi-stroke sequences and contexts are data; the resolver is a pure function (§5) |
| **command ids** | one **`CommandId`** enum in `codedon-config` (serde = plain dotted strings, ts-rs union), reusing the old app's action names (`command.palette`, `quick.open`, `file.save`, …); `UiAction` becomes that enum; the native menu is a table over it | — | ours | today the palette, the web handler and the menu each own a different chord list and they already disagree (§3.3 D1); one vocabulary makes the drift a test (§6.1) |
| **palette / quick open widget** | React Aria **`Autocomplete` + `ListBox` + `ListBoxSection`** (already in the pinned RAC 1.22.1); **no new npm package** | `react-aria-components =1.22.1` (latest is 1.23.0 — not adopted this phase) | Apache-2.0 | the documented RAC command-palette composition; sections, typeahead, arrow keys and AT behaviour are Adobe-tested; `cmdk` would add Radix and a second primitive layer, `fuse.js` ranks filenames worse (§2.2, §6.2) |
| **ranking** | a TS view-model port of **VS Code's `fuzzyScorer`** (MIT, attributed) for quick open **and** the palette, plus deterministic recency tiers; no fuzzy crate | source fetched 2026-12-02; port ~400 lines | MIT (attribution required) | `deny.toml` bans `nucleo`/`nucleo-matcher` (MPL-2.0) and §12.2 already decided "palette ranking is a TS view-model"; VS Code's scorer is the ranking benchmark for path+label, and it is pure and testable (§6.3) |
| **quick-open candidates** | existing `GET /v1/search/paths` (trigram/LIKE, candidates only, UI ranks) + a new **`GET /v1/recent/files`** fed by the currently-unused `recent_files` table | next contract revision (11/12/13 — §10.1) | — | step-8 promised recency from `recent_files` but nothing writes that table and no route reads it; B6 closes that gap (§6.4, §10.2) |
| **theme** | keep CSS custom properties; add a **light token set** + `system`; `data-theme` on `<html>`; **measured contrast gate** over both sets; CM6 theme switched via a `Compartment`; xterm palette derived from tokens at runtime; **no color-customization escape hatch** in B6 | no new dependency | ours | the token boundary is already the contract; a light theme is table stakes and a contrast test makes it reviewable; per-color overrides cannot be contrast-gated (§7) |
| **welcome / recent / onboarding** | a **Home** activity destination; recent workspaces sorted from `last_opened_at`; recent files from the new route; a five-step, event-driven onboarding checklist persisted in settings; existing trust routes reused | — | ours | the old home/welcome/onboarding captures are B6's; a checklist that completes on a timer is the defect the old module avoided (§8) |
| **about / doctor / updates** | **one** About surface (a Settings tab plus the existing dialog reusing it); shell-composed **doctor checks** from existing routes + shell facts; an `update_status` shell command that is honestly `unconfigured` until B7 | — | ours | the old product had a 12-check doctor and a settings About tab; B6 ports the surface without inventing an engine doctor route (§9) |
| **contract** | **next free revision at landing** (B4 claims 11 if B3 lands first; B5 claims the one after): **+1 route, +2 types, 0 events, 0 error codes** for recent files only | rev 10 today (`contract/v1/VERSION`), 125 routes / 313 goldens | — | settings/keymap need no wire surface; the only engine addition is the recent-files read path (§10) |
| **tests** | Rust unit + shell integration + Vitest view-models/components + Playwright (Chromium **and** WebKit) parity captures + axe/aria snapshots + cross-language conformance fixtures (keymap chords, default keymap, settings schema drift) | Vitest 5.1.2, Playwright 1.65.2, axe 4.14.1 (dev-only MPL) | MIT / Apache-2.0 / MPL-2.0 dev | the repo's V3 rule: the fixture speaks the real wire, and both a11y engines are gated (§13) |

**The three findings that change decisions rather than confirm them** (expanded in §3.3, §4.1, §6.1):

1. **The palette, the menu and the web handler already disagree about the same chord, and that is a
   structural defect, not a typo.** The native menu binds Command Palette to `CmdOrCtrl+Shift+P`
   (`apps/codedon/src-tauri/src/menu.rs:37-61`), the web handler binds it to `Ctrl/Cmd+K`
   (`AppShell.tsx:55-99`) and the palette prints a third hand-written string `Ctrl/Cmd+K`
   (`lib/model/palette.ts:21-64`). The old app had the same class of risk across 89 keymap actions and
   solved it with **one keymap table that the palette reads hints from**
   (`scraplibrary/desktop/gpui/src/palette.rs:299-435`). B6 makes the chord a **generated artifact**
   (`contract/default-keymap.json`) and gates agreement on all three consumers (§6.1, G-B6-3).
2. **Settings cannot live behind the engine.** The engine can fail to start because of a config file
   (a bad LSP entry is the canonical example: `crates/lsp/src/registry.rs:196-241` already accepts a
   `settings.json`-shaped envelope but nothing calls it). If settings were a `/v1/settings` route, the
   user could not open the settings surface to fix the engine. B6 therefore puts settings/keymap in a
   shared Rust crate linked by the **shell**, writes files from the shell only, and leaves the engine a
   reader (the seam is recorded, not wired; §4.1, §10.3). No contract revision is needed for settings.
3. **The step-8 record's quick-open promise is half-true and partly wrong.** `recent_files` exists in
   migration 0001 (`crates/storage/migrations/0001_init.sql:44-51`), `Write::RecordRecentFile` exists
   (`crates/storage/src/write.rs:205-208,575,1262-1270`) and **nothing calls it**; there is no read
   route. Step-8 also guessed "path depth" as a ranking signal; VS Code's scorer — the benchmark the
   record cites for the banned Rust matchers — does **not** use depth; it uses path-identity, label
   prefix, match compactness and shorter-label/path tie-breaks
   (`src/vs/base/common/fuzzyScorer.ts`, fetched 2026-12-02). B6 corrects the record (§6.3, §16) and
   adds the owed route (§10.2).

---

## 1. Method

1. Read the governing documents first: PARITY's `settings`, `search/quickopen`, `home` and `menu/palette`
   rows and the no-cut gate; §2.3 (IPC and the `settings_*` command surface), §2.4 (restart/replay),
   §8.1–§8.3 (files, JSONC, keymap requirements), §8.4 (secrets policy), §9.1/§9.4/§9.5, §12, §14; the
   B1/B2/B3 records; the B4/B5 revision-sequencing findings
   (`phase-b4-debugger.md` §6.0, `phase-b5-tools.md` §9.1).
2. Read the **old product**, read-only, for the behaviour and the contract B6 must reproduce:
   `desktop/gpui/src/{settings,keymap,palette,welcome,onboarding,persist,paths,doctor,help}.rs`,
   `docs/ui-redesign.md` (shortcut map, settings tab, editor tabs), `docs/gpui.md` sections on
   settings/keymap/palette/welcome/doctor, `docs/ui-audit.md` (the capture findings), and the six B6
   captures + `gpui-doctor`, `gpui-palette`, `gpui-settings`, `gpui-welcome-empty`, `ui-settings` and
   `ui-welcome-empty` images.
3. Read the **new repo's actual code** where B6 must extend or replace it:
   `apps/codedon/src/{main.tsx,styles/tokens.css,styles/global.css}`;
   `components/{AppShell,ActivityBar,StatusBar,CommandPalette,AboutDialog,shell.css}.tsx`;
   `lib/model/{palette,shellReducer,shellController,engineModel}.ts`;
   `lib/editor/{theme,extensions}.ts`; `lib/api/{commands.ts,transport.ts}` and `generated/`;
   `src-tauri/src/{menu.rs,app.rs,lib.rs,commands/*,engine/data_dir.rs}`;
   `capabilities/main.json`, `tauri.conf.json`, `Cargo.toml`, `package.json`;
   `crates/{api,engine,storage,lsp,index}/src/…` for the routes/types B6 reuses or adds;
   `e2e/{shell.spec.ts,bridge.ts}` and `src/components/__tests__/shell.test.tsx`; `deny.toml`,
   `THIRD_PARTY.md`, `THIRD_PARTY-WEB.md`.
4. Read the step-4 config record in full (§8, §11.2), the step-6 UI record
   (§4.4 React Aria, §8 WCAG, §10 architecture, §16 proposed edits) and the step-8 search record
   (§6.1 ranking rules, E88) so B6 does not redecide what is already decided — and flags where B6
   *corrects* them (the depth signal, the "recent_files" gap).
5. Fetched the primary sources on 2026-12-02 and read the parts that decide behaviour: crates.io
   metadata for `jsonc-parser`, `schemars`, `jsonschema`, `keyboard-types`, `serde_path_to_error`,
   `atomic-write-file`, `tauri-plugin-updater`; npm metadata for `react-aria-components`,
   `@tanstack/react-virtual`, `cmdk`, `fuse.js`, `@leeoniya/ufuzzy`, `fuzzysort`,
   `@tauri-apps/plugin-updater`; the React Aria **Autocomplete** docs and the official
   **Command Palette** example (both `main`-adjacent, fetched); VS Code's `fuzzyScorer.ts` source and
   the VS Code `keybindings`/`settings` documentation (both `DateApproved: 12/2/2026`); Zed's
   `key-bindings` and `all-settings` documentation; the Tauri 2 window-menu guide; the W3C
   Understanding pages for WCAG 2.2 SC 1.4.3 and 1.4.11 (updated 2026-10-04); the renderer-first +
   native-menu-dedupe ADR a Tauri app in this space published (2026-04-11) because it addresses the
   exact macOS accelerator problem B6 has.
6. **Measured the thing that is cheap and load-bearing: contrast.** The WCAG 2.x relative-luminance
   formula was applied to `apps/codedon/src/styles/tokens.css` (dark, shipped) and to the proposed light
   token set; numbers are in §7.2 `[MEASURED 2026-12-02, PowerShell, WCAG 2.x formula]`. No app code was
   run, no new tool installed, and nothing was measured on macOS.
7. Checked the B1/B2/B3 records and the B4/B5 records against the working tree for contradictions that
   would change B6's plan. Found two: the contract-revision collision B4/B5 already record (§10.1), and
   the fact that `crates/lsp` already has a settings-shaped input path with no caller (§10.3) — which is
   why the "settings drive the engine" question is answered explicitly instead of left ambiguous.

---

## 2. Version table (registries fetched 2026-12-02)

### 2.1 Chosen

| crate / package | pin | published | licence | role |
| --- | --- | --- | --- | --- |
| `codedon-config` (new) | ours, `0.1.0` | — | MIT OR Apache-2.0 | settings + keymap + command ids; pure, IO only at the file boundary |
| `jsonc-parser` | `=0.34.0` (`serde`, `cst`) | 2026-09-27 | MIT | JSONC parse; CST edit path for writes |
| `schemars` | `=1.2.3` (derive, std) | 2026-10-12 | MIT | `Settings` JSON Schema; exported + drift-gated |
| `jsonschema` | `=0.64.1`, `default-features = false` | **2026-12-02** (same day; measured by step-4) | MIT | all-errors validation with JSON Pointers; default features pull reqwest/rustls and stay off |
| `serde_path_to_error` | `=0.1.20` | 2025-09-15 | MIT OR Apache-2.0 | field path for typed deserialise errors |
| `keyboard-types` | `=0.8.3` (`serde`) | 2025-10-02 | MIT OR Apache-2.0 | W3C `KeyboardEvent.code` enum for `keymap.json` |
| `atomic-write-file` | `=0.3.1` | 2026-08-11 | BSD-3-Clause | temp → fsync → rename for settings/keymap writes |
| `ts-rs` | `=12.0.1` (already pinned) | — | MIT | `CommandId` + settings/keymap payload TS bindings, drift-gated by the existing `bindings:check` |
| `react-aria-components` | `=1.22.1` (**keep**; latest is 1.23.0) | — | Apache-2.0 | `Autocomplete`, `ListBox`, `ListBoxSection`, `Switch`, `RadioGroup`, `NumberField`, `SearchField`, `Toolbar` |
| `@tanstack/react-virtual` | `=3.14.31` (latest) | — | MIT | palette/quick-open virtualization for long lists |
| `@tauri-apps/api` | `=2.13.0` (already installed; **no new plugin binding**) | — | MIT OR Apache-2.0 | window theme read (`Window.theme()` / `onThemeChanged`) — only if the shell proxies it; the webview itself uses `matchMedia` |
| `tauri-plugin-updater` | **not added in B6**; stable line is 2.14.1 (npm 2.14.1; 3.0.0-alpha.3 exists, not adopted) | — | MIT OR Apache-2.0 | B7; B6 defines only an `UpdateStatus` seam (§9.3) |

**Ranking / palette candidates examined, not adopted as dependencies**: VS Code `fuzzyScorer` (MIT,
ported), `cmdk` 1.1.1 (MIT, Radix-based; §6.2), `fuse.js` 7.5.0 (Apache-2.0), `@leeoniya/ufuzzy`
1.0.19 (MIT), `fuzzysort` 4.0.2 (MIT). None is added; the port is the only new third-party code and
it is recorded as MIT in `THIRD_PARTY.md` with its licence text (§6.3).

### 2.2 Evaluated and rejected, or explicitly deferred

| candidate | version | licence | decision |
| --- | --- | --- | --- |
| `nucleo` / `nucleo-matcher` | 0.3.1 | **MPL-2.0** | **forbidden** — `deny.toml:90-96` bans both by name; step-8 E88 keeps ranking in the TS view-model. Research here confirms there is no reason to reopen it. |
| `cmdk` | 1.1.1 | MIT | **reject.** It bundles Radix primitives (`@radix-ui/react-{id,dialog,primitive,compose-refs}`), gives a second dialog/overlay stack beside React Aria, and its built-in filter is a prefix/substring score — it would never rank paths like VS Code's scorer. The RAC `Autocomplete` composition is a smaller delta on the stack already installed. |
| `fuse.js` | 7.5.0 | Apache-2.0 | **reject for filenames.** Bitap scoring has no path semantics; a 2026 desktop-app PR that replaced Fuse.js with VS Code's path-aware scorer reports exactly that ("filename matches now properly rank above path-only matches"). For a mixed palette it is the wrong tool. |
| `@leeoniya/ufuzzy` | 1.0.19 | MIT | **fallback only.** Tiny, fast, returns positions; its scoring is not path-aware and cannot reproduce VS Code's class thresholds. Keep as the fallback if the port fails its perf gate. |
| `fuzzysort` | 4.0.2 | MIT | **fallback only.** Zero-dependency Sublime-style matcher; same objection as uFuzzy (no label/path item model). |
| `config` 0.15.27 / `confique` 0.5.0 / `figment` | — | MIT/Apache | **reject** (unchanged from step-4 §8): no JSONC/CST and no per-key provenance. |
| `json5` 1.3.8 / `serde_json5` 0.2.1 | — | MIT / Apache | **reject** (unchanged from step-4): JSON5-loose or no comment preservation. |
| `keyring` 4.2.0 | — | MIT OR Apache-2.0 | **not B6.** Secrets stay `codedon-platform`'s job; no secret-bearing setting is introduced. |
| a second watcher for `settings.json` | — | — | **deferred, not now.** Settings reload is pull-based (`mtime` + digest) in B6; the engine keeps its last-resolved values and the UI shows an explicit "restart to apply" where a future engine-owned setting lands (§4.3, §10.3). |
| `@tauri-apps/plugin-updater` | 2.14.1 | MIT OR Apache-2.0 | **B7.** B6 ships the `UpdateStatus` type and an `unconfigured` state only (§9.3). |
| React Aria 1.23.0 | 1.23.0 | Apache-2.0 | **defer the upgrade.** 1.22.1 already exports `Autocomplete` and `ListBoxSection` (`node_modules/react-aria-components/dist/types/exports/`), so the palette does not need a version bump; upgrading a widget library in a parity phase would re-open every existing capture. |
| `@codemirror/theme-one-dark`, `@uiw/codemirror-themes` | — | MIT | **reject** (unchanged from step-7): the theme is derived from codedon tokens; a third-party theme would fork the token boundary. |

### 2.3 What is *not* a version question

- **Who writes a settings file.** A library can parse and validate; only a process can be the single
  writer. B6 makes the shell the writer and says why (§4.1); no version of any crate changes that.
- **The shape of a chord.** `keyboard-types` gives the W3C codes, not the grammar. `Mod+Shift+P`,
  `ctrl-shift-p` and `cmd-shift-p` are three different file syntaxes; the choice (one canonical
  grammar with `Mod` and a `[Code]` physical form) is ours (§5.2).
- **Whether palette ranking is a view-model.** Already decided by §12.2 + step-8 E88; the only question
  left is *which* algorithm, answered by the port (§6.3).
- **Whether a key is bindable.** The webview reserves chords (macOS `Cmd+W`, `Cmd+T`, `Cmd+N`, …), and
  `Cmd+Shift+L` was observed swallowed by WKWebView in a Tauri app (ADR 0053). A denylist plus a
  native-menu fallback is a product decision, not a crate version (§5.7).
- **Whether user colors are editable.** WCAG's contrast rules only hold for pairs we test; an arbitrary
  user color breaks the token boundary. B6 ships themes, not a color picker (a documented deferral, §7.4).

---

## 3. What exists today, and what B6 has to change

### 3.1 Baseline (honest)

The new repo is at scaffold steps 1–10 + B1 + B2 + B3: contract **schema revision 10**, 125 route
templates, 313 goldens (`contract/v1/VERSION`, `contract/v1/golden/Routes.json`). It has a real shell
(activity bar, sidebar, tabs, editor, status bar), a 7-entry command palette, a `ComboBox`-based palette
dialog, an About/diagnostics dialog, and a dark-only token set.

What B6 must change, with the exact evidence:

| fact | evidence |
| --- | --- |
| **No settings surface at all.** The word does not occur in the app's UI code; there is no settings tab, activity, dialog or command. | `grep -ri settings apps/codedon/src` → one comment in `lib/model/palette.ts:15` |
| **No keymap.** Shortcuts are hard-coded in three places: the Rust menu accelerators, the web `keydown` switch, and the palette's display strings. There is no `keymap.json`, no conflict detection, no resolver. | `src-tauri/src/menu.rs:37-61`; `components/AppShell.tsx:55-99`; `lib/model/palette.ts:21-64` |
| **Palette is a 7-item static list** with a hand-rolled 5-band `rankPalette` (prefix 100 / word-prefix 80 / substring 60 / keyword 40/20). No subsequence fuzzy, no sections, no recents, no files, no symbols, no category, no virtualization. | `lib/model/palette.ts:21-96`; `components/CommandPalette.tsx:79-121` |
| **Palette shortcut is already inconsistent** (D1): menu `CmdOrCtrl+Shift+P`, web `Ctrl/Cmd+K`; the palette advertises `Ctrl/Cmd+K`. | cited above |
| **No quick open** (files/symbols). The engine already has the candidate route. | `crates/engine/src/http/index.rs:20-29`; `crates/index/src/store.rs:756-839` ("The UI owns the ranking") |
| **No Home/welcome/onboarding/recents.** No recent workspaces list beyond the sidebar tree; no recents for files; no checklist; no doctor; no first-run state. | `components/AppShell.tsx`; `lib/model/shellReducer.ts:45-120` |
| **About exists but is engine-shaped**: versions, contract pair, engine health, paths. It has no commit, no licences, no update status, no doctor, and it is a modal, not a settings tab. | `components/AboutDialog.tsx:78-129` |
| **Theme is dark-only**, tokens are CSS variables, and two consumers already hard-code colors: CM6's theme is token-derived but `{ dark: true }`, the xterm palette is `#11131a/#e6e8ef`, and `index.html` declares `color-scheme: dark`. | `styles/tokens.css:1-71`; `lib/editor/theme.ts:120`; `components/TerminalPanel.tsx:139`; `index.html:6` |
| **Editor prefs are hard-coded**: `EditorState.tabSize.of(2)`, no word-wrap setting, no settings input at all. | `lib/editor/extensions.ts:101` |
| **Status bar has a stale placeholder** (`"step 6 shell"`) and no settings entry or chord indicator. | `components/StatusBar.tsx:75` |
| **Settings-related engine plumbing exists but is unwired**: `recent_files` table + `RecordRecentFile` write, and `LspConfig::apply_settings` with a settings-shaped envelope — neither has a caller. | `crates/storage/migrations/0001_init.sql:44-51`; `crates/storage/src/write.rs:205-208,575`; `crates/lsp/src/registry.rs:196-241`; `crates/engine/src/services.rs:526-561` |
| **`AppInfo` has no commit and no licence facts**; `ReadyReport.theme` is the literal `"dark"`. | `lib/api/generated/AppInfo.ts`; `main.tsx:52-68` |
| **Workspace trust exists and is shown** (sidebar suffix "(untrusted)"), so B6's welcome/trust story reuses a real route. | `components/Sidebar.tsx:149-156`; `lib/api/commands.ts:158-159`; `contract/v1/golden/Routes.json` (`POST /v1/workspaces/{id}/trust`) |

### 3.2 The old product's inventory for B6 (the parity source)

| surface | what the old app actually had (read from source + captures) | B6 target |
| --- | --- | --- |
| **Settings** (`ide-settings.png`) | Seven tabs — Appearance, Editor, Keys, Workspace, Agents & tools, Help & diagnostics, About. A 26-row `SETTINGS_ROWS` catalog with `id`, `label`, `description`, painted by section and searched across sections from the same table. Controls: theme value, density segmented control, toggles, page-size field, keymap/doctor/reset actions. | A Settings surface with sections, the same row model (extended with scope/control/status), search, and **no dead rows** (§4) |
| **Settings search** (`ide-settings-search.png`) | Substring filter over label + description + id; a count line ("1 matching row across sections"), a **Clear** action, and **Open section** per result; a blank query matches nothing so browse and search never show two row sets. | Same behaviour, extended with tokens/filters, reuse of the palette ranker (§4.6) |
| **Settings about** (`ide-settings-about.png`) | Version, engine version, commit, data directory, Licences (opens `THIRD_PARTY.md`), Doctor (runs the checks). | About tab with the same facts + update status; licences bundled; doctor (§9) |
| **Command palette** (`ide-palette.png`, `gpui-palette.png`) | ~22 rows from a `PaletteAction` enum with well over 100 variants; command rows show a live keymap hint and a category pill; scrap entities append with recency metadata; footer "↑↓ Enter Esc · 22 rows · Ctrl+Shift+P commands · Ctrl+P files"; `palette_commands()` builds hints from the **live keymap**. | One registry, sections (Recent/Commands/Files/Symbols), live chords, recency tiers, footer counts, prefix modes (§6) |
| **Quick open** (`ide-quickopen.png`) | A separate `Ctrl+P` overlay: filename + dim directory path on the right, 2 rows for "parser"; empty query lists roots and loaded files (cap 64); footer repeats both shortcuts. | `Ctrl+P` quick open over engine candidates, filename-first ranking, dir shown, empty query = recent files (§6.5) |
| **Home** (`ide-home.png`, `gpui-welcome-empty.png`) | "Start" heading; stat line; Open folder / Create sample workspace; Recent (5 workspaces + relative time); Receipts card (Create receipt / Verify workspace, verified state, count); Start-from-library intent cards; footer links Clone/Open library/Check my setup; a 5-step "START HERE" checklist driven by real events. | Home activity: actions, recent workspaces, receipts summary (B2 data), doctor link, onboarding checklist; library-intent cards stay B5-owned (no-cut row) (§8) |
| **Doctor** (`gpui-doctor.png`) | "Check my setup — 12 checks · 11 ok · 1 warning · 0 failing", a warning row with a copy-command action, "Continue anyway" guidance ("only the affected features are reduced"), per-check action buttons (Re-run), checked timestamp. | Shell-composed doctor with counts, statuses, details, actions, continue-anyway text, last-run persisted (§9.2) |
| **Keymap** (`keymap.rs`) | 89 actions in a conflict-priority `ACTION_ORDER`; `{"bindings": {action: "ctrl-shift-p"}}` JSON; defaults → repo `desktop/keymap.json` → user `keymap.json`; per-key warnings; conflicts reported with "A wins"; `defaults_json()` + `ensure_user_file()` to write the defaults; **flat chords only** (the source notes GPUI 0.2.2 could not do sequences). | A keymap with sequences, contexts, conflict detection, inspector, editor UI, and old-file import (§5) |
| **Onboarding** (`onboarding.rs`) | Five steps, each completed by a real app event, never a timer; unknown ids from a hand-edited file preserved; card visible while incomplete and not skipped; skip/reset. | Same discipline, new steps (§8.5) |
| **Migration data** (`persist.rs`, `paths.rs`) | `desktop.json` at `%APPDATA%\codedon` (Windows) holding `settings`, `onboarding`, `recent` (+`recent_times`), `recent_commands` (max 5), `session`; `keymap.json` beside it. | One-time import into the new `%LOCALAPPDATA%\codedon` location, non-destructive, with a report (§4.9) |

#### 3.2.1 The old settings catalog → B6 disposition (all 26 rows accounted for)

The old `SETTINGS_ROWS` table (`settings.rs:386-543`) is the parity source for the settings row set. Every
row is either shipped under a new id, merged into a fact/action row, or explicitly deferred to a named
owner (a deferred row is a `RowStatus::Deferred` catalog entry that is **not rendered**; §4.9):

| old row id | old label | B6 disposition |
| --- | --- | --- |
| `appearance.theme` | Theme | **Shipped** → `appearance.theme` (`system`/`dark`/`light`; the old value `codedon dark` imports as `dark`) |
| `appearance.density` | Density | **Shipped** → `appearance.density` |
| `appearance.reduced-motion` | Reduced motion | **Shipped** → `appearance.motion` (tri-state: `system`/`reduce`/`full`) |
| `editor.tab-width` | Tab width | **Shipped** → `editor.tabSize` |
| `editor.insert-spaces` | Insert spaces | **Shipped** → `editor.insertSpaces` |
| `editor.word-wrap` | Word wrap | **Shipped** → `editor.wordWrap` |
| `editor.format-on-save` | Format on save | **Deferred** → B7 (the save-flow formatter path does not exist; the LSP formatting route exists) |
| `keys.keymap` | Keymap | **Shipped** → `keys.editor` + `keys.openFile` + `keys.importOld` + `keys.reset` |
| `workspace.watcher` | Index watcher | **Fact/Action** → `workspace.index` (there is no watcher toggle route; the row shows index state + Rebuild instead of a lying toggle) |
| `workspace.restore-session` | Restore session | **Shipped** → `workspace.restoreSession` (§8.4 session restore) |
| `workspace.confirm-destructive` | Confirm destructive actions | **Shipped** → `workspace.confirmDestructive` |
| `workspace.default-project-check` | Default project check | **Deferred** → B1b/B5 (project creation) |
| `workspace.default-project-ci` | Default CI workflow | **Deferred** → B1b/B5 |
| `agents.acp-policy` | ACP policy | **Deferred** → the phase that adds a persisted agent policy default (no route today) |
| `agents.mcp` | MCP server | **Fact/Action** → `agents.mcp` (existing `/v1/mcp` + `mcp_verify`) |
| `help.help` | Help topics | **Deferred** → B7 (offline help content ships with the packaged docs) |
| `help.doctor` | Doctor | **Action** → `help.doctor` (§9.2) |
| `help.reset` | Reset settings | **Action** → `help.resetSettings` + `help.resetOnboarding` |
| `help.engine` | Engine | **Fact** → `about.engine` (+ `about.contract`) |
| `help.workspace` | Workspace | **Fact** → `about.dataDir` + `workspace.trust` + Home's workspace rows |
| `about.version` | Version | **Fact** → `about.version` |
| `about.engine` | Engine version | **Fact** → `about.engine` |
| `about.commit` | Commit | **Fact** → `about.commit` (new build-time stamp, §9.1) |
| `about.data-dir` | Data directory | **Fact** → `about.dataDir` |
| `about.licences` | Licences | **Action** → `about.licences` (bundled documents dialog, §9.1) |
| `about.doctor` | Doctor | **Action** → `about.doctor` (summary + run link; the row and `help.doctor` share one component) |

### 3.3 Defects and gaps in the shipped path (each becomes a B6 gate)

| # | defect | evidence | gate |
| --- | --- | --- | --- |
| D1 | **Three chord sources disagree** (menu vs web vs palette display) | §3.1 | G-B6-3 |
| D2 | **`UiAction` is a 6-variant enum**; the palette's 7 items and the menu's 6 items are hand-matched by `switch`, so a new command needs edits in TS, Rust and the palette table | `lib/api/generated/UiAction.ts`; `CommandPalette.tsx:34-64`; `menu.rs:24-119` | G-B6-2, G-B6-4 |
| D3 | **No settings/keymap files, no writer, no schema**; the old app's preferences have nowhere to land | §3.1 | G-B6-1, G-B6-5 |
| D4 | **Palette cannot find a file or a symbol**, the two things quick open exists for; engine route exists but the UI never calls it | `crates/engine/src/http/index.rs:20-29`; no `search/paths` caller in `apps/codedon` | G-B6-6, G-B6-7 |
| D5 | **No recents**: `recent_commands`, `recent`, `recent_times` all existed in the old app; the new shell has none and the engine's `recent_files` is dead code | `persist.rs:164-173`; `write.rs:205-208` | G-B6-8, G-B6-9 |
| D6 | **No light theme and a hard-coded dark CM6 flag**, while the old product-gaps record names "dark-only, fixed palette" a P2 defect | `tokens.css`; `lib/editor/theme.ts:120`; old `docs/product-gaps.md:94` | G-B6-10 |
| D7 | **No doctor and no first-run surface**, so a broken install has no in-app path to a named fix | old `doctor.rs`, `gpui-doctor.png`; new `AboutDialog.tsx` only | G-B6-11 |
| D8 | **Stale placeholder text** `"step 6 shell"` in the status bar | `StatusBar.tsx:75` | G-B6-12 |
| D9 | **Settings-adjacent data exists but is unreachable**: `SettingsKv` table cache is unused by the shell; `RecentFileRecord` unused; `LspConfig::apply_settings` unused | `crates/storage/src/db.rs` tables; `crates/lsp/src/registry.rs:196-241` | G-B6-9, §10.3 |
| D10 | **No licence/commit/update facts** in About; `commit` is not stamped into the shell at all | `generated/AppInfo.ts`; no `build.rs` git lookup | G-B6-13 |
| D11 | **No a11y coverage for the surfaces that do not exist**; palette tests exist but only for 7 commands and a `combobox` role | `e2e/shell.spec.ts:52-80` | G-B6-14 |
| D12 | **Migration path absent**: new data dir is `%LOCALAPPDATA%` while the old app wrote `%APPDATA%`; on macOS both are `~/Library/Application Support/codedon`, so `keymap.json` collides by name | `apps/codedon/src-tauri/src/engine/data_dir.rs:71-80`; old `paths.rs:5-12` | G-B6-15 |

### 3.4 What B6 does **not** have to build

- **Content search** (the FTS5 query UI behind `ide-search`): the Search sidebar exists and the
  `POST /v1/search/content` route is step-8's; B6 reuses the shared ranking modules but does not
  redesign content search. Its capture stays with the step-8/B-page owner (PARITY `search` row).
- **Library start-intent cards / project creation** from `gpui-welcome-empty`: B1b/B5 own project
  creation (the old "Start something" cards open a scaffold job). B6's Home links to the Library
  activity instead; the cards are entered in the no-cut ledger (§16).
- **The updater itself** (download, both signature checks, rollback): B7. B6 ships only the status seam.
- **User color themes / a theme package format**: deferred with a trigger (§7.4).
- **A settings sync service / profiles**: no old-product parity and no new requirement.

---

## 4. Settings

### 4.1 Decision: settings are shell-owned files; the engine is a reader

**Chosen.** `codedon-config` is a pure-ish crate (parse/validate/resolve/diff/write, IO only in the
file layer) linked by the **shell** (`apps/codedon/src-tauri`). The shell exposes the settings surface
to the webview as typed Tauri commands (`settings_get`, `settings_set`, `settings_reset`,
`settings_schema`, `settings_open_file`, `keymap_*` — §11). Files are the truth:

```
<data-dir>/settings.json                 JSONC, user scope (shell-written)
<data-dir>/keymap.json                   JSONC, user keymap overrides (shell-written)
<workspace>/.codedon/settings.json       JSONC, workspace scope (shell-written, trusted workspaces only)
```

**Rejected: a `/v1/settings` engine API.** Three reasons, in order:

1. **The failure case.** Settings must be reachable when the engine is not. The canonical failure is a
   malformed engine-affecting file (LSP server path/args): `crates/lsp/src/registry.rs:196-241` already
   parses `{"lsp": {"servers": …}}` and `crates/engine/src/services.rs:526-561` never calls it. If the
   settings UI lived behind the engine, a file that prevents the engine from starting would also hide
   the UI that fixes it. The shell is already the only process guaranteed to run when the window is up.
2. **No contract surface is needed.** Settings are per-user local files; nothing outside the shell
   consumes them in B6, and the engine's future consumption is a *read of the same file* (the shared
   crate makes the two resolvers identical). A route would add types, goldens, error codes, events and
   a schema revision for no external client.
3. **The architecture already says so.** §2.3 lists `settings_*` in the **shell** command surface, and
   §9.1/§9.4 make the shell the only OS-facing layer; the webview has no filesystem capability, which
   is the property that makes settings editing safe.

**What is *not* claimed.** The engine does not read settings in B6 (no engine-owned setting ships in
this phase), so the "engine is a reader" statement is a *design seam*, not shipped behaviour: the seam
is `codedon-config`'s `resolve()` + `LspConfig::apply_settings`, and §10.3 records exactly what a later
phase must add (a data-dir `notify` watch or a pull with `mtime` + digest, an explicit "restart to
apply" in the UI, and a `/v1/health` settings-digest check so a stale engine is visible).

**Why workspace scope gets its own file.** §8.1 defines `<workspace>/.codedon/workspace.json` as the
folder's **identity marker** (`{schema, id, name, created_at, trusted_at}`) written atomically and used
to adopt an id after a data-dir loss. Growing settings into that file would couple two writers with
different failure rules (a settings edit must never risk the identity marker) and would make a
committed/shared settings file indistinguishable from identity. B6 therefore adds
`.codedon/settings.json`, and states the security rule: **workspace settings are applied only when the
workspace is trusted** (an untrusted folder is repo content; its file must not change editor behaviour
silently). The existing trust route is the switch; the settings surface shows "Workspace settings
ignored — workspace is not trusted" with a Trust action instead of pretending the values apply.

### 4.2 The crate: `codedon-config`

```toml
# crates/config/Cargo.toml (PLANNED, exact pins from step-4 §11.2 + the B6 decision to drop tokio)
[package]
name = "codedon-config"
edition = "2024"
license = "MIT OR Apache-2.0"

[dependencies]
codedon-model = { workspace = true }
serde = { workspace = true }
serde_json = { workspace = true }
serde_path_to_error = "=0.1.20"
jsonc-parser = { version = "=0.34.0", features = ["serde", "cst"] }
schemars = "=1.2.3"
jsonschema = { version = "=0.64.1", default-features = false }
keyboard-types = { version = "=0.8.3", features = ["serde"] }
atomic-write-file = "=0.3.1"
thiserror = { workspace = true }
tracing = "=0.1.44"

[dev-dependencies]
tempfile = "=3.27.0"
```

Two deviations from the step-4 manifest, both deliberate:

- **No `tokio`.** Step-4 predicted a `tokio::sync::watch` reload because it assumed a watcher; B6
  decides reload is **pull-based**: `resolve()` re-reads the (few-KiB) files and hashes them on each
  call, with no watcher and no mtime heuristic (a same-size same-mtime edit must not be missed). The
  crate stays dependency-light (no runtime), which makes the "settings must work while the engine is
  down" property easy to reason about.
- **No `keyring`/`platform` dependency.** B6 introduces no secret-bearing setting; `SecretRef` remains
  defined-but-unused until a phase that needs it (the seam exists in step-4's record).

Crate graph: `codedon-config → codedon-model` only. `tools/check_dag.py` must gain the edge in the same
commit (the gate is a table, not an inference). The shell depends on it via path; the engine does **not**
depend on it in B6 (see §10.3 for why, and the trigger that changes that).

### 4.3 Layering, provenance, scopes

Resolution is a pure function with four layers, one of which B6 leaves empty:

```
compiled defaults  <  user settings.json  <  workspace .codedon/settings.json (trusted only)  <  (session overrides: none in B6)
```

Each leaf is `Resolved<T> { value, source: Layer, source_path: Option<PathBuf>, source_digest }`.
Precedence and provenance are table-driven tests, not comments. The settings UI shows the provenance
("Workspace settings" / "User settings" / "Default") next to the modified marker — the honesty feature
§8.3 asks for, and the replacement for the old app's single "written to desktop.json" caption.

**Scope rules** (each is a test):

| rule | why |
| --- | --- |
| A setting id declares `scope: User` or `scope: UserAndWorkspace`; a workspace file that writes a `User`-only id produces a warning and the value is ignored (not silently applied) | matches VS Code's user-only settings for security-sensitive keys, generalized to a table |
| B6 ships **no executable-bearing or secret-bearing setting**, and the schema has a rule that future ids in `lsp.*`, `terminal.*` (external shell), `secret.*` must be `User`-only | `lsp.servers.*.path`/`args`/`env` is the concrete future case; a repo-supplied binary path must never be a workspace setting |
| Workspace scope applies only when `workspace.trusted == true`; untrusted = ignored with a visible notice and a Trust action | a cloned repo must not be able to change the editor's behaviour on open |
| **Active workspace** for the Workspace-scope editor = the workspace of the active tab, else the most recently opened workspace, else none; the UI disables the toggle with the reason ("open a workspace to edit its settings") | the shell already knows per-tab workspace ids; no new engine state |
| An object-valued leaf merges across layers; scalar/array leaves override | B6's leaves are scalars/arrays only, but the rule is written because `session.tabs` is an array and future `theme` data may be an object |

**Validation policy** (the "no support tickets" contract):

- A malformed file, or a file the schema rejects, is **never rewritten and never silently dropped**.
  The shell keeps the previous (or default) value for the affected keys, returns the errors/warnings in
  the snapshot, and the UI shows a banner. The file stays the user's.
- **Unknown keys are warnings, not fatal.** A newer binary (or a rollback) may write keys an older
  build does not know; the loader reports them against the schema's known set and keeps the raw layer
  so a later write does not erase them. The schema is deliberately `additionalProperties: true`; the
  known-set check is schema-driven (no `deny_unknown_fields`).
- **A UTF-8 BOM is stripped and recorded**; a UTF-16 BOM is refused (`settings_must_be_utf8`); an empty
  or whitespace-only file means "no settings" (defaults, `settings_empty`).
- **Duplicate keys are a warning** with both line numbers, last value wins (the parser exposes the
  duplicate properties as a `Vec`; step-4 measured this).
- **Numbers out of range are rejected, not clamped** (a clamped value is a silent lie); the per-key
  warning names the range and the current value is kept.

### 4.4 JSONC is a policy, measured by step-4

The parser policy is exactly `allow_comments` + `allow_trailing_commas`; unquoted keys, single quotes,
hex, `NaN`, `Infinity` are refused with a precise message. Step-4's matrix (19 documents × 4–5 parsers,
[`step-4-storage-stack.md`](step-4-storage-stack.md) §8.2) is the source and does not need re-measuring;
B6 adopts it unchanged and adds the file-level behaviours above. The **CST write path** is the reason
`jsonc-parser` wins: `CstRootNode` + `object_value_or_set`/`set_value` preserves comments and
formatting, so "turn on word wrap" does not rewrite the user's file.

### 4.5 Schema-driven UI: the catalog is authored, the schema validates

A generated JSON Schema cannot produce a good IDE settings page: it gives types and constraints, not
`label`, `category`, `scope`, `control`, `keywords`, `advanced`, or a path to the docs. The old app
proved the opposite shape: a hand-written 26-row `SETTINGS_ROWS` table that both the section and the
search view painted (`settings.rs:376-543`), so search could neither invent nor miss a row. B6 keeps
that shape and adds the missing columns:

```rust
// crates/config/src/catalog.rs (PLANNED)
pub struct SettingSpec {
    pub id: &'static str,            // "editor.tabSize" — the schema key path
    pub section: Section,            // Appearance | Editor | Keys | Workspace | Agents | Help | About
    pub label: &'static str,
    pub description: &'static str,
    pub keywords: &'static [&'static str], // search synonyms
    pub scope: Scope,                // User | UserAndWorkspace
    pub control: Control,            // Switch | Segmented | Number | Path | Action | Fact | Keymap
    pub values: &'static [(&'static str, &'static str)], // segmented options with labels
    pub status: RowStatus,           // Shipped | Fact | Action | Deferred { reason, owner }
    pub hidden: bool,                // internal keys (session.tabs, diagnostics.*) never painted
}
```

**The invariants are tests, not review**:

1. Every `Settings` schema property has exactly one catalog row; every `Shipped` (setting) row's `id`
   is a schema property; every `Fact`/`Action` row declares its source (a route id or a `CommandId`)
   and that source exists; `hidden` internal settings are catalogued too, so schema/catalog drift is
   impossible in either direction.
2. Every `RowStatus::Deferred` row is **not rendered** — there is no disabled grey control and no "coming
   soon" (the no-dead-controls gate). Deferred rows exist only in the doc/ledger.
3. Every `Shipped` row's control maps to a real command path; a component test drives each one and
   asserts a settings write or an action call (G-B6-1's "no dead controls" half).
4. The schema artifact `contract/settings.schema.json` is regenerated by a test and `git diff --exit-code`
   gates drift (mirrors the ts-rs bindings gate).

**B6 catalog (the shipped set, stated once).** Sections and rows:

| section | row ids | control |
| --- | --- | --- |
| Appearance | `appearance.theme` (`system`/`dark`/`light`), `appearance.density` (`comfortable`/`compact`), `appearance.motion` (`system`/`reduce`/`full`) | segmented |
| Editor | `editor.tabSize` (2/4/8), `editor.insertSpaces`, `editor.wordWrap` | segmented/switch |
| Keys | `keys.editor` (opens the keybinding editor), `keys.openFile`, `keys.importOld`, `keys.reset` | action |
| Workspace | `workspace.restoreSession`, `workspace.confirmDestructive`; facts/actions: `workspace.index` (status + Rebuild), `workspace.trust` (status + Trust) | switch/action/fact |
| Agents & tools | facts/actions: `agents.limits` (`/v1/agents/limits`), `agents.harnesses` (`/v1/agents/harnesses`), `agents.mcp` (`/v1/mcp` + Verify) | fact/action |
| Help & diagnostics | `help.doctor`, `help.shortcuts` (generated reference), `help.copyDiagnostics`, `help.revealLogs`, `help.resetSettings`, `help.resetOnboarding` | action |
| About | `about.version`, `about.commit`, `about.contract`, `about.engine`, `about.platform`, `about.dataDir`, `about.licences`, `about.updates`, `about.doctor` | fact/action |

The old 26-row mapping (all accounted for, none silently dropped) is §3.2.1; the deferred rows are
`editor.formatOnSave` (formatter-on-save path not wired; B7 owner),
`workspace.defaultProjectCheck`/`defaultProjectCi` (project creation is B1b/B5), `agents.acpPolicy`
(no persisted agent policy route yet; B4/B5 owner), `help.helpTopics` (offline help docs ship with the
packaged app in B7). Each is a `Deferred` row in the catalog with the owner named.

**Settings search is a TS view-model** (the same rule as palette ranking): the crate returns the catalog
and the resolved snapshot; the webview builds a memoised index (`id`, label, description, keywords,
section) and scores tokens. Rules:

- Tokenize on whitespace; all tokens must match at least one field (AND), like VS Code/old app.
- Field ranks: label prefix > label word prefix > label substring > id substring > keyword > description.
- Filters, parsed as tokens with a leading `@`: `@modified` (value differs from default or is explicitly
  set), `@scope:user|workspace`, `@advanced`, `@id:<substring>`, `@section:<name>`. Unknown `@token`
  is an error chip ("unknown filter"), not a silent zero-result.
- Blank/whitespace query → no results and the section view; the count line reads
  "N matching rows across sections" (old wording kept), **Clear** clears the query, each section header
  is an **Open section** button. The empty result reads "No setting matches “x”" and offers the filters.
- The search index is not rebuilt on every keystroke (catalog is static after boot); the score is O(rows)
  (≈40 rows) and is measured in the component test (target < 1 ms/keystroke on the reference host;
  the palette ranker's measurement is the same method).

### 4.6 The settings surface

- **Placement.** A `Settings` destination in the activity bar's bottom cluster (old app put Settings at
  the bottom) plus a `⚙ Settings` chip in the status bar, plus menu/palette commands
  (`settings.open`, `settings.openFile`, `keymap.open`, `keymap.openFile`). The surface is a main-area
  panel like the other activity destinations (the new shell's convention), **not** a tab: the current
  tab model is document-only (`lib/model/tabs.ts`), and inventing a non-document tab type in a parity
  phase would touch every tab consumer. This is a documented deviation from the old app ("Settings
  opens as an editor tab"), recorded in §16; the *content* parity is what the capture asserts.
- **Layout.** Left section rail (Appearance/Editor/Keys/Workspace/Agents & tools/Help &
  diagnostics/About) or horizontal section tabs at ≤880 px; search field; results/section body; row =
  title + description + provenance + control + per-row reset/menu (gear) with "Copy setting id",
  "Copy JSON", "Reset". The About/Help tabs are the same component family, so the existing AboutDialog
  becomes a thin wrapper that renders the same About panel in a modal (no duplicate content, §9.1).
- **Modified marker** and per-row reset; "Reset all" needs confirmation when
  `workspace.confirmDestructive` is on (the one setting that governs its own reset dialog is read before
  the reset — a test).
- **Live application.** Appearance and editor rows apply in the webview immediately (theme attr, CM6
  `Compartment` reconfigure); the file write is debounced 300 ms and coalesced per key. A failed write
  reverts the control and shows the error (never a UI that claims a value the file does not have).
- **Accessibility.** React Aria `Switch`/`RadioGroup`/`NumberField`/`Toolbar`/`SearchField`; every
  control has a label and description (`aria-describedby`); the search result count is an
  `aria-live="polite"` region; section headers are real headings; the section rail is a `Tabs` pattern
  or a nav list with `aria-current`; focus returns to the search field after Clear (old behaviour).
- **Error presentation.** A top banner on invalid files: "settings.json has 3 problems — defaults are
  in effect for these keys", a list with JSON Pointer + line/column + message, an **Open settings.json**
  and a **Reveal in folder** action, and a **Reload** that re-reads. Warnings (unknown keys, duplicate
  keys, ignored workspace values) are a collapsible "3 warnings" list, not a modal.

### 4.7 Write path, conflicts, and the single writer

```
read file (bytes) → strip BOM → jsonc parse (explicit policy) → duplicate-key check
  → schema validate (collect all errors) → typed deserialize with serde_path_to_error → merge layers
write: current bytes + digest → CST edit at JSON Pointer → re-parse + validate the *new document*
  → if invalid: refuse, keep file → else atomic-write-file (same-dir temp, fsync, rename)
  → re-read digest, return the new snapshot
```

- The **shell is the only writer**; the engine never writes settings or keymap (a design rule, tested by
  grepping the engine crate for the config dependency in B6).
- A file changed between read and write is a **conflict**: `settings_conflict` with both digests and a
  diff summary; the UI offers "Reload and re-apply" or "Overwrite with my change". Never a silent last
  writer.
- A write that would produce a file the schema rejects is refused **before** touching disk.
- Settings writes are user-initiated only; no background rewrites. A failed/partial previous session
  never rewrites on boot (the old app's tolerant parse did rewrite on save; B6 does not).

### 4.8 Migration from the old product (one-time, explicit, non-destructive)

The old app wrote `%APPDATA%\codedon` (Windows; old `paths.rs:5-12`) and the new app uses
`%LOCALAPPDATA%\codedon` (`data_dir.rs:71-80`). On macOS both are `~/Library/Application Support/codedon`,
so **`keymap.json` collides by name**; on Windows the old directory is a separate place. B6's migration:

1. Detect the old directory (platform rule + `CODEDON_HOME` legacy override) when the new
   `settings.json`/`keymap.json` does not exist and a `desktop.json` does.
2. Parse `desktop.json` tolerantly (the old `Settings::parse` + `Onboarding` shapes are the source;
   unknown keys kept in the report, not written).
3. Map: old `settings` → new `appearance.density` (from `Density`), `workspace.restoreSession`,
   `workspace.confirmDestructive`, editor prefs (`tab_width`, `insert_spaces`, `word_wrap`,
   `reduced_motion`); old `onboarding` → new checklist completion ids; old `recent`/`recent_times` →
   **legacy recent workspaces** (shown on Home as "Previous codedon sessions", each with an Open action
   that runs the normal register+trust flow — never silently registered); old `recent_commands` labels
   are dropped (labels are not ids; the report says so).
4. Map `keymap.json` `{"bindings": {old.action.name: chord}}` through a **checked table**
   (`command.palette` → `command.palette`, `quick.open` → `quick.open`, `file.save` → `file.save`, …);
   unknown/removed actions are listed in the report, not written; a project-level
   `desktop/keymap.json` is read only if present.
5. **Back up before writing**: copy the old files to `<data-dir>/migration/pre-b6/` (and on macOS copy
   the colliding `keymap.json` there too), write the new files atomically, record
   `migration: {from, at, source, warnings}` in settings, and show a one-time report in Settings with
   "Open report" and "Dismiss".
6. If parsing fails on any file, migrate nothing from it, keep it in place, and report — no partial
   silent merge.

Tests: fixtures built from the old `settings.rs`/`onboarding.rs`/`keymap.rs` test data and the old
`desktop.json` shape; a macOS-path collision fixture asserts the old `keymap.json` is copied to the
backup before the new file is written; a re-run is a no-op after `migration.at` is set.

### 4.9 No dead controls: the row lifecycle is the mechanism

The old app's row catalog mixed settings, facts and actions. B6 formalizes it so a row cannot be born
dead:

- `RowStatus::Shipped` — a setting with schema + writer + a test that writes and re-reads.
- `RowStatus::Fact` — read-only data from a route/AppInfo; the row renders a value, never an editable
  control; a test asserts the value renders from a fixture.
- `RowStatus::Action` — a button that invokes a registered command; the command must exist in the
  command registry and be runnable in the component test.
- `RowStatus::Deferred { reason, owner }` — not rendered; present in the catalog only so the schema/UI
  drift test and the doc can account for it.

The gate (G-B6-1) asserts: no `Deferred` id appears in the rendered DOM; every rendered control has an
effect (state change, command call, or a write); reset restores the documented default.

### 4.10 Settings tests

- Parse matrix (reuse step-4's 19-document table), BOM/UTF-16/empty/duplicate-key, unknown-key warnings.
- Layering matrix: 4 layers × 3 scopes × trusted/untrusted workspace; provenance for every leaf.
- Schema round-trip: `schemars` output is stable, includes every catalog id, `additionalProperties: true`,
  and the JSON Schema validates every shipped default.
- `jsonschema` collects all errors (a 7-error document, as measured in step-4) with JSON Pointers.
- CST write: edit `editor.tabSize` in a file with comments and tabs → the comment survives byte-for-byte.
- Conflict: change the file between read and write → `settings_conflict`, file untouched.
- Atomicity: kill between temp write and rename (test seam) → file is the old version.
- Catalog invariants (§4.5) + search tests (filters, unknown filter, blank query, count wording).
- Migration fixtures (§4.8) including the macOS collision and the no-op re-run.
- Old-app compatibility: read the old repo's `keymap.rs` test vectors as data fixtures.

---

## 5. Keymap

### 5.1 File format and command ids

`keymap.json` (JSONC, user scope) and the defaults are data:

```jsonc
{
  // Groups are evaluated in order; later groups win at the same context depth.
  "groups": [
    { "context": "global", "bindings": {
        "Mod+Shift+P": "command.palette",
        "Mod+P":       "quick.open",
        "Mod+,":       "settings.open",
        "F1":          "command.palette"
    } },
    { "context": "editor", "bindings": {
        "Mod+S": "file.save",
        "Mod+Shift+H": "replace.inFiles",
        "Mod+K Mod+C": "editor.commentLine"
    } },
    { "context": "terminal", "bindings": { "Mod+N": "terminal.new" } }
  ]
}
```

- `CommandId` lives in `codedon-config` (serde rename = dotted string; ts-rs → a TS string union).
  It **reuses the old app's action names** wherever the semantics match (`command.palette`,
  `quick.open`, `file.save`, `view.explorer`, `tab.close`, `goto.line`, …), which makes the old
  `keymap.json` import a table rather than a translation layer, and keeps the vocabulary stable for
  users who already have a keymap.
- The **default keymap** is a compiled table in the crate, exported to
  `contract/default-keymap.json` (command id → canonical chord strings + sequence) and drift-gated. The
  palette, the settings display, the web dispatcher and the native menu all read that artifact's
  content through generated/typed paths, so a chord has exactly one source (§6.1).
- Resolved output (`KeymapSnapshot`) is: `bindings: Vec<ResolvedBinding { command, sequence, context,
  source: Default|User|Legacy, group }>`, `warnings`, `conflicts`, `sources`, `digests`. The webview
  never parses `keymap.json`; it consumes the snapshot (one Rust parser, one TS matcher — §5.8).

### 5.2 Chord grammar, `Mod`, and layout independence

The canonical grammar, in a JSONC string:

```
chord    := (modifier "-")+ key   |  "[Code]"
sequence := chord (" " chord)*
modifier := "Ctrl" | "Alt" | "Shift" | "Meta" | "Mod"      // case-insensitive on read, canonical on write
key      := single printable ASCII (not "-" or whitespace) | named key | "F1".."F24"
named    := Backquote Minus Equal BracketLeft BracketRight Backslash Semicolon Quote Comma Period Slash
            Tab Enter Escape Space Backspace Delete Insert Home End PageUp PageDown
            ArrowUp ArrowDown ArrowLeft ArrowRight
```

- **`Mod` resolves at resolution time**: `Meta` on macOS, `Ctrl` on Windows. The file stays
  cross-platform; display strings use the platform's symbols (`⌘⇧P` / `Ctrl+Shift+P`).
- **Two key identities, one match.** A binding stores the logical key the user recorded (`P`) *and* the
  W3C physical `Code` (`KeyP`); matching accepts either, like Zed ("match against either the ASCII layout
  or the real layout"). This is what makes a QWERTZ or AZERTY user able to press what their keyboard
  labels say, and it is why `keyboard-types` is the right type (the `Code` enum is the physical side).
  `[KeyP]`-style physical-only bindings are accepted for users who want layout independence (VS Code's
  scan-code form is the same idea).
- **Input normalisation on the web side**: ignore `event.isComposing` (IME), ignore repeats for
  non-repeatable commands (the command registry marks which are repeatable), use `event.code` for the
  physical identity and `event.key` for the logical character, and treat `AltGraph` as a character
  producer, not a modifier. A `keydown` for a pure modifier (`Shift`/`Control`/`Meta`/`Alt`) is never a
  binding by itself.
- **Reserved chords**: the webview/OS reserves some combinations (`Cmd+W`, `Cmd+T`, `Cmd+N`, `Cmd+R`,
  `Cmd+Q`, `Cmd+L`, and on macOS at least one observed swallow, `Cmd+Shift+L`, per the Tauri ADR). The
  loader treats a curated denylist as an **error** ("reserved by the webview/OS; pick another chord") and
  the settings UI explains why. The menu keeps native accelerators for those chords where the old menu
  already had them, so a user who needs one can still reach it (§5.7).

### 5.3 Sequences, latency and WCAG 2.1.4

- Sequences are supported (`Mod+K Mod+C`), with a **1 s pending window** (Zed's default), a
  status-bar indicator "Mod+K …", and `Escape` cancelling. The indicator is a live region so a screen
  reader hears the pending prefix.
- **A sequence's first stroke must include a modifier, or be a named/non-printable key.** A bare
  character as a prefix (Zed allows `space e`) would delay every typed character and violates WCAG 2.1.4
  (Character Key Shortcuts) unless the user can disable/remap it. This deliberately diverges from Zed:
  the IDE's first job is typing. Bare single-key bindings are refused for the same reason; the one
  shipped exception class is a non-character key (`F1`, `Escape` in dialogs).
- Normal typing pays no latency: the web dispatcher only enters pending state when the first stroke
  matches a sequence prefix, and modifier-first prefixes are unambiguous.
- A pending sequence is cancelled by focus loss, window blur, `Escape`, and a command running.

### 5.4 Contexts and precedence

Contexts are an ordered tree of stack scopes (not a string mini-language with regexes, which is where
VS Code's `when` clauses become a support burden):

```
global < workspace < panel(sidebar|settings|palette) < editor < terminal < dialog
```

Each binding names exactly one context (default `global`). Resolution is a pure function over
`(context stack, chord sequence)`: the deepest matching context wins; at the same depth, the **later
group in the array** wins (user groups are appended after defaults), which makes a user override the
obvious thing. A test enumerates every pair of shipped defaults for same-context collisions and
asserts the resolver's answer equals the documented precedence.

The old app had no contexts (flat table, conflicts resolved by `ACTION_ORDER`); B6 adds them because
editor/terminal/palette/dialog scopes already exist in the new shell (a text field's `Mod+W` must not
close a tab). The context stack is produced by the shell state (activity + focus region), so "which
context am I in?" is inspectable.

### 5.5 Conflicts and the "which command runs here?" inspector

- **Same context + same sequence + two commands** → a load-time **error** in the settings UI
  ("Mod+Shift+P is bound to commands A and B") with an "Open keymap.json" action and the winning
  binding named; the runtime still resolves deterministically (later/default order) so a broken keymap
  never bricks shortcuts.
- **Prefix vs longer binding** (`Mod+K` and `Mod+K Mod+C`) → a note, not an error; the pending window
  explains the delay.
- **Shadowed by a deeper context** → a note with the context name.
- `keymap.inspect` (also a palette command: "Developer: Inspect Key Binding") takes a recorded chord
  and answers: every matching binding, its context, source (default/user), whether it would fire in the
  current context, and if not, which higher-priority binding wins. This is §8.3's explicit requirement
  and the old app's `action_for` equivalent, made visible. It is also the troubleshooting surface a user
  can screenshot.
- `keymap.resolve` is the pure function behind it; the same function powers the runtime matcher's
  lookups (single implementation, tested both ways).

### 5.6 The keybinding editor (Settings > Keys) and recording

- A table of **all commands** (bound and unbound), grouped by category, with columns: command, context,
  current chord(s), source (Default/User), conflict/warning. Filters: text (command id/label) and a
  chord filter (`@key:ctrl+k`), plus `@modified` (user bindings) — VS Code's Keyboard Shortcuts editor
  shape, which the old app did not have.
- **Record mode**: click a row's chord cell (or press Enter on it) → "Press a key combination…" → the
  cell captures `keydown`, renders the chord live, `Enter` commits, `Escape` cancels, `Backspace`
  clears. Pure modifiers are ignored; an invalid/reserved chord shows the reason inline; a conflict
  shows "Also bound to X — pick another or replace" (replace removes the other user binding, a
  confirmed action). The capture is announced (`aria-live`) and the row keeps focus.
- **Edit through the resolver/writer**: the TS layer records a chord event into a canonical chord
  string, the shell validates it (reserved, conflicts, unknown key) and writes the CST file; the
  returned snapshot re-renders the table and the menu. The TS never edits `keymap.json` directly.
- **Reset**: per binding, per category, and all (confirm). **Import old keymap** and **Open
  keymap.json** are rows/actions; the editor is the default surface and the JSON file is the escape
  hatch (both stay first-class, as in Zed).
- Accessibility: the table is a real `GridList`/table with row headers; the record cell is a button with
  `aria-keyshortcuts` reflecting the current chord and a description of how to record; no drag-only
  interactions; the settings search reaches the Keys section and the keymap editor has its own filter.

### 5.7 Native menu integration: renderer-first, native accel dedupe, keymap-driven labels

The current menu hard-codes accelerators in Rust (`menu.rs:37-61`) while the web dispatches its own
hard-coded set. Any rebindable keymap needs one decision; B6 adopts the pattern a Tauri app in this
space recorded (ADR 0052, 2026-04-11), because it preserves both real-menu discoverability and a
testable real-key path:

- **Renderer-first**: the webview's keymap dispatcher runs every shortcut, including ones the native
  menu also has. The dispatcher emits the command id into the same reducer as menu clicks.
- **Native accelerators still exist** (so the menu shows the chord and a user can click it) and are
  **rebuilt from the resolved keymap** by the shell when `keymap.json` changes (`app.set_menu` again;
  the existing code already re-sets the menu on the window for the Windows timing issue). The menu label
  shows the resolved chord text.
- **Dedupe**: a menu event carries the command id + a source; the shared dispatcher suppresses the echo
  of the same command within a short window when a renderer keypress just ran it (and vice versa), so a
  single keypress runs a command exactly once. The dedupe key is `(command_id, monotonic_ms)` with a
  50 ms window; a test presses a key with the native path simulated and asserts one run.
- **Reserved-chord fallback**: for a chord the webview swallows, the native accelerator is the only
  path; the keymap validation warning names it and says the command still works through the menu.
- **What the menu is not**: it is not a second command table. The menu is a Rust table of
  `MenuEntry { label, command: CommandId, menu_only_accelerator: bool }` over the same `CommandId` enum;
  a command with no `CommandId` cannot be a menu item. The old app's 8-menu model is the parity shape,
  scaled to the commands B6 ships.

Tests: (a) every menu entry's command id exists and is dispatchable; (b) the accelerator string matches
`default-keymap.json` for the default binding; (c) rebinding `command.palette` to `Mod+Shift+K` rebuilds
the menu and the new chord fires in the webview; (d) the dedupe test above; (e) a browser-only run (no
shell) has no menu and the web path still works (the existing Vitest/e2e split already proves this).

### 5.8 Keymap tests and the cross-language conformance fixture

The parser/resolver/conflict detection live in Rust; the matcher lives in TS. To guarantee they agree:

- `contract/keymap-vectors.json` (generated by a Rust test, drift-gated, consumed by Vitest) contains
  ~80 vectors: chord strings → canonical `{mods, key, code}`; sequences; `Mod` on both platforms; named
  keys; F-keys; digits/punctuation; layout fallback (`event.key` != `event.code`); reserved chords;
  contexts and precedence answers; conflict answers.
- Rust unit tests: parse/display round-trip for every vector; conflict table; layering (defaults →
  user groups); `defaults_json()` output equals `contract/default-keymap.json`; sequence prefix
  ambiguity; reserved error; ignore unknown commands with a warning; old-import mapping.
- TS unit tests: matcher over the vectors; pending-sequence state machine (timeout, escape, blur);
  recorder normalisation; the dispatcher's dedupe.
- The old `keymap.rs` tests are the behavioural reference; the old file's flat-chord assumption is the
  one deliberate divergence (sequences + contexts), recorded in §16.

---

## 6. Command registry, command palette and quick open

### 6.1 One registry: command ids, `UiAction`, menu table, and the drift gate

Today: `UiAction` (6 variants, ts-rs generated), the palette's 7 items, the menu's 6 items and the
web keydown switch are four hand-kept lists. B6 replaces them with:

```
codedon-config::CommandId  (Rust enum, serde dotted strings, ts-rs → TS union)
        │
        ├─ default keymap table (contract/default-keymap.json)
        ├─ menu table (Rust, {label, command, order, menu accelerator})
        ├─ palette/command metadata (TS, exhaustive Record<CommandId, CommandSpec>)
        │      { label, category, keywords, description, when? , repeatable, run }
        └─ web dispatcher (TS switch over CommandId → controller action or route call)
```

- **`CommandId` is the only intent vocabulary.** `UiAction` becomes `CommandId` (the menu emits a
  command id; the webview's reducer handles it), so a new command adds one enum variant and one TS spec
  — and TypeScript's exhaustive `Record`/`switch` makes a missing entry a compile error.
- **Availability (`when`) is a small closed set**, not a boolean expression language: `always`,
  `whenTab`, `whenWorkspace`, `whenWorkspaceTrusted`, `whenPalette`, `whenSettings`, `whenEngineReady`.
  A TS function maps shell state → allowed contexts; the palette hides disabled commands (it does not
  grey a control that cannot run and does not explain itself), while the menu shows them disabled with
  the same reason in the label tooltip.
- **Metadata lives in TS** because it is presentation (labels, keywords, categories) and must be
  rewritten with the UI; **chords and command ids live in Rust** because the keymap and menu consume
  them. The split is gated: vitest reads `contract/default-keymap.json` + `commands.json` and fails if a
  palette spec's chord differs, if a menu command is missing a spec, or if a command has no
  implementation.
- The old app's 128 `PaletteAction` variants are the inventory; B6's shipped set is the commands that
  already exist in the new app (activities, tabs, engine, settings, keymap, home, doctor, about) plus a
  few small ones (theme toggle, reset, copy) — roughly 45–60 commands, stated as a count in the
  evidence when implemented. Deferred commands (debugger, tools, library workflows) appear in the
  registry only when their surface lands; a missing command is invisible, not dead.

### 6.2 Palette component: React Aria `Autocomplete` + `ListBox` sections

React Aria's documented command-palette example uses `Autocomplete` + `TextField` + `Menu`
(`react-aria-components/docs/examples/command-palette.mdx`, fetched); the docs state `Autocomplete` is a
controller for a text input plus a collection (`Menu` **or** `ListBox`), supports sections, and supports
"filtering is done on the server" by omitting `filter` and controlling `items`. For codedon:

- **Use `Autocomplete` + `SearchField`/`Input` + `ListBox` + `ListBoxSection` + `Header`**; keep the
  existing modal `Dialog` shell and the existing `ListBoxItem` styling. `ListBox` gives the
  selectable-list semantics the current palette already has (and the e2e test's `option` role keeps
  working); `Menu` would say "menu of actions", wrong for files/symbols.
- **Do not pass `filter`**; rank in the view-model, pass the already-ranked items (the docs' async
  pattern). Sections: `Recent`, `Commands`, `Files`, `Symbols`, each with a header and a cap.
- **Modes**: one component parameterised by mode, because the old app had two overlays and VS Code has
  three entry points:
  - `quick.open` (`Mod+P`) — files by default; empty query lists recent files (not a blank panel).
  - `command.palette` (`Mod+Shift+P` / `F1`) — commands by default; empty query lists recent commands
    then all commands in category order.
  - `command.palette.unified` (`Mod+K`, the current binding) — commands + files + symbols in one list,
    with VS Code-style **prefix modes** inside the input: `>` commands only, `@` symbols, `#` content
    search (opens the Search view with the query — B6 does not build a second content-search UI),
    `:` go-to-line (editor command), default = mixed. The mode chip in the input row states the mode
    and the footer repeats the shortcuts. This unifies the three chord histories without breaking any
    existing user muscle memory.
- **Footer** (parity with the old capture): ↑↓ Enter Esc · "N results" (result count, not a fake total) ·
  the two shortcuts. The selected row's hint line shows the command description; command rows show the
  live chord (from the resolver snapshot, never a literal) and a category pill.
- **Virtualization**: `Autocomplete` keeps focus on the input; the list renders through
  `@tanstack/react-virtual` when > 40 rows (files up to 200 candidates + symbols). `aria-activedescendant`
  is React Aria's; the virtualizer must not unmount the active option (the existing tree/panel code
  already uses this pattern). A measured gate: 200 files + 50 commands, keyboard step < 16 ms on the
  reference host.
- **Recents**: on open, the palette shows `Recent` (files last opened in this workspace) + `Recent
  commands` (shell-local history); typing ranks them normally (no separate "recent" ghetto once a query
  exists). Recency is a deterministic integer bonus, not a timestamp division (§6.3).

### 6.3 Ranking: a port of VS Code's `fuzzyScorer` as the TS view-model

The choice is a **port of `src/vs/base/common/fuzzyScorer.ts`** (MIT, `Copyright (c) Microsoft
Corporation`; fetched 2026-12-02) into `apps/codedon/src/lib/model/rank.ts`, ~400 lines covering:
`prepareQuery` (multi-piece queries, quoted exact matches, path-separator normalisation, wildcard/ellipsis
stripping), `scoreFuzzy` (DP matrix with consecutive/camel/separator/start-of-word bonuses), 
`scoreItemFuzzy` (label, description, path; label-prefix and path-identity classes), and
`compareItemsByFuzzyScore` (the documented 7-step comparator). Why this specific algorithm:

- It is the only widely deployed scorer whose **item model is label + description + path**, which is
  exactly the old capture's row shape (label, hint, right-aligned dir/chord) and the palette's mixed
  sources. `fuse.js` scores a flat string; `ufuzzy`/`fuzzysort` have no item classes.
- Step-8 already measured that the two best Rust matchers are licence-banned and decided the ranking is
  a TS view-model; this port is the "what" that decision left open.
- It is testable: the algorithm's thresholds (`PATH_IDENTITY_SCORE`, `LABEL_PREFIX_SCORE_THRESHOLD`,
  `LABEL_SCORE_THRESHOLD`) and tie-breaks are named constants, so a golden table pins the order.

**codedon's additions (small, deterministic, tested):**

| signal | rule |
| --- | --- |
| recency | integer tiers from `opened_at`/`used_at` age buckets (≤1 h +300, ≤1 d +200, ≤7 d +100, ≤30 d +40), added after the VS Code score for files and commands; ties keep the score order |
| command class | commands always outrank files/symbols at equal query specificity (a section order, not a score fudge) |
| frecency cap | one boost per item, no compounding; command history capped at 5 (old app's cap), files capped at 100 |
| path display | `description` = directory, `label` = basename for files; the score sees label+description (VS Code's item accessor shape) |
| stability | no `Date.now()`/`Math.random()` inside ranking; the bonus takes `now` as an argument so snapshot tests freeze it |
| empty query | quick open = recent files (≤20), palette = recent commands (≤5) + all commands in declaration order; **never** a filesystem walk |

**The one-place correction to step-8**: "path depth" is **not** a ranking input (VS Code's comparator
never looks at depth; it prefers shorter *paths* only as a late tie-break). B6 records the correction and
does not implement a depth heuristic — the "shorter path" tie-break is the honest equivalent.

**Performance**: ranking runs over a bounded candidate set (commands ≤ ~60; files ≤ 200 from the engine
cap; symbols ≤ 100), on the main thread, debounced 60 ms for the engine round-trip; the scorer caches
per `(label, description, path, query)` within one keystroke (VS Code's own cache shape). The gate is a
measured budget: 200 candidates × 20-char labels, 10 keystrokes, p95 < 8 ms on the reference host; the
fallback if the port misses it is `ufuzzy` (already evaluated) with the item classes kept.

Tests: a golden table of `(query, candidates) → exact order` (~40 cases) recorded by hand from the
ported comparator's doc comments + the old captures' queries (`parser`, `view`, `key`, `settings`,
`theme`); property tests (ranking is a total order; identical scores fall back to declaration order;
adding an unrelated candidate cannot reorder the top 3); the VS Code source is pinned by a comment with
its commit URL, and `THIRD_PARTY.md` gets the MIT attribution row + the licence text (§16).

### 6.4 Recents: engine recent files, shell command history, welcome

| recency | owner | storage | cap |
| --- | --- | --- | --- |
| files (per workspace) | **engine** | `recent_files` table (exists), written on `POST /v1/documents/open`, read by the new `GET /v1/recent/files` route | 100 rows per workspace, response capped 50, stale rows filtered against the index's `files` table |
| commands | **shell** | `settings.json` → `session.recentCommands` (labels? **ids**; labels come from the registry) | 5 |
| workspaces | **engine** | `workspaces.last_opened_at` (exists and is updated on open); the shell sorts by it | all registered (Home shows 5) |
| legacy workspaces | **shell** | imported `desktop.json` `recent` list (surfaced only as "Previous codedon sessions") | 5 |

Command history stores **command ids** (not labels) because labels change and a label is not a
resolvable intent; the settings record is versioned (`session.historyVersion: 1`) and unknown ids are
dropped with a warning. This also fixes the old app's weakness (`recent_commands: Vec<String>` labels,
`persist.rs:164-168`).

### 6.5 Quick open: candidates from the engine, ranking in the UI

- `GET /v1/search/paths?workspace&q&limit` already returns `{candidates:[{path,lang}], truncated}` and
  its comment says "The UI owns the ranking" (`crates/index/src/store.rs:756-839`). B6 consumes it:
  - query length ≥ 2 → engine trigram/LIKE candidates (cap 200; `truncated` shown as "more files
    match — refine"), ranked by §6.3 with label=basename/description=dir.
  - query length 0–1 → **no engine call**; recent files (≤20) + registered workspace roots; typing the
    first character triggers the request.
  - debounce 60 ms; a new keystroke aborts the in-flight `invoke` (the command layer already returns a
    promise; the controller ignores stale results by request sequence) — no queued requests, no walk.
- Symbol search (`GET /v1/search/symbols`) is the third section when the query is ≥ 2 chars and the
  user has not typed a prefix; hits show `name` + `kind` + `container` + path/line; selecting opens the
  file at the line (the existing document open + editor goto seam).
- File selection opens a tab (existing `tabs/open` + `document_open`); the tab open also records the
  recent file (engine-side, no extra call).
- Empty states: "No files match — the index has not been built yet" with a **Rebuild index** action when
  `index.status.state != ready`; "No workspace open" with **Open folder**; this is the old app's
  "no dead panel" rule applied to the palette.
- Accessibility: the input is a `SearchField` with `aria-label`; the list is a `ListBox` with
  `aria-activedescendant` managed by Autocomplete; the count/mode line is `aria-live="polite"`; the
  selected row's path is announced; `aria-keyshortcuts` on the input documents the mode prefixes.

### 6.6 Search UX polish that belongs to B6

- The palette footer's result count is the ranked list's actual size (with "truncated" honesty when
  the engine caps), never a fabricated total — the old app showed "22 rows" from the visible list.
- "No matching command" (old behaviour) becomes: a per-section "No commands" + a global "No results for
  “x”. Try a shorter query or > commands." with the prefix help.
- Unit/component tests cover: prefix filters, counts, empty query per mode, recents rendering, disabled
  (`when`) commands hidden, dedupe of the same command from command+file sections.
- The content-search sidebar is **not** reworked; the `#` prefix only routes a query to it.

---

## 7. Theme and design tokens

### 7.1 Decision: two shipped themes + `system`, one token contract

- Keep **CSS custom properties as the token contract** (`styles/tokens.css`), because CM6 and xterm
  already derive from them (`lib/editor/theme.ts`, and xterm will too — §7.3) and because the
  `color-mix`/`forced-colors` behaviour is already proven.
- Add `:root[data-theme="light"]` with the **same token names** and a `color-scheme` per theme; keep
  `:root` as the dark default. `data-theme` is set on `<html>` (one line, one switch).
- `appearance.theme: "system"` follows the OS: `matchMedia("(prefers-color-scheme: dark)")` in the
  webview is the source (works in a plain browser and both webviews), and the Tauri
  `Window.theme()`/`onThemeChanged` is used only as a cross-check if the shell proxies it; B6 does
  **not** add `core:window:allow-set-theme` or any new capability (§9.4's "the webview has no OS
  capability" stays true). Native chrome follows the OS; a mixed native-chrome/webview theme is a
  recorded cosmetic limitation, with the B7 option to add the permission.
- Add `appearance.density` (comfortable/compact: spacing tokens only — the old `Density::pad` rule:
  compact multiplies padding by 0.6, never below 1 px) and `appearance.motion`
  (system/reduce/full: a `data-motion` attribute plus the existing
  `@media (prefers-reduced-motion: reduce)`; reduce disables the CSS transitions and the modal
  enter/exit animations, and the JS toast timers read the resolved value).
- **Add one token**: `--control-border`, the border used where a control's boundary is the only thing
  identifying it (inputs, switches, segmented controls). The current `--border-strong` measures 1.59:1
  against `--surface-1`, which is fine for decorative separators but not for a control boundary
  (WCAG 1.4.11 requires 3:1 where the boundary identifies the control). Proposed values: dark `#606d80`
  (3.48 / 3.29 / 3.04 against surfaces 1/2/3), light `#6b7684` (4.62 / 4.34).

### 7.2 Measured contrast (both themes)

Method `[MEASURED 2026-12-02, PowerShell, WCAG 2.x relative-luminance formula over the hex values]`;
ratios are rounded to 2 dp and thresholds are not rounded (4.49 fails 4.5). Dark values are the
**shipped** tokens except `--control-border` (proposed); light values are the **proposed** set.

| pair | dark | light | threshold |
| --- | --- | --- | --- |
| text-primary / surface-0 | 16.35 | 18.15 | 4.5 |
| text-primary / surface-1 | 15.48 | 17.08 | 4.5 |
| text-primary / surface-2 | 14.63 | 16.02 | 4.5 |
| text-primary / surface-3 | 13.52 | 14.74 | 4.5 |
| text-secondary / surface-1 | 8.86 | 8.48 | 4.5 |
| text-muted / surface-1 | 6.22 | 5.50 | 4.5 |
| text-muted / surface-3 | 5.43 | 4.75 | 4.5 |
| accent / surface-1 | 7.41 | 6.01 | 4.5 (text) |
| accent-strong / surface-1 | 9.38 | 8.60 | 4.5 |
| success / surface-1 | 8.32 | 4.73 | 4.5 |
| warning / surface-1 | 9.40 | 5.58 | 4.5 |
| danger / surface-1 | 6.08 | 6.19 | 4.5 |
| info / surface-1 | 9.75 | 5.41 | 4.5 |
| focus-ring / surface-0 | 7.83 | 6.39 | 3 (UI) |
| text-on-accent / accent | 7.73 | 6.39 | 4.5 |
| control-border / surface-1 | 3.48 (`#606d80`; 3.29/3.04 on surfaces 2/3) | 4.34 | 3 |
| border-strong / surface-1 | 1.59 | 1.53 | decorative (not gated) |

Reading: every shipped dark text token already passes AA on every surface it is used on; the light set
above was chosen so the same property holds. The only *new* requirement is `--control-border`; the
existing `--border-strong` stays decorative (separators and table lines) and must not be used as a
control's sole boundary. The test computes all pairs in a `contrastPairs.ts` table, per theme, and fails
below threshold — a new token without a pair is a test failure, so the table cannot rot.

### 7.3 Token plumbing (three consumers, one switch)

1. **CSS**: `data-theme` + `data-density` + `data-motion` on `<html>`; `color-scheme` per theme;
   `forced-colors` keeps the existing `CanvasText`/`Highlight` mapping and both themes must render in
   forced-colours (the test mounts both).
2. **CM6**: the theme extension reads `var(--…)` already, but `EditorView.theme(..., {dark: true})` is a
   compile-time flag. B6 wraps `codedonTheme()` in a `Compartment` (`editorThemeCompartment`) and
   reconfigures it on theme change with the correct `dark` flag, so CM6's own defaults (selection,
   panels, tooltips) match. A test switches theme in a browser test and asserts the editor's
   `cm-dark`/colour-scheme state and that selection/history survive the reconfigure.
3. **xterm**: xterm cannot use `var(--…)`; the palette is derived at mount/theme-change by reading
   `getComputedStyle` for the token set and assigning `term.options.theme` (background, foreground,
   cursor, selection + the 16 ANSI colours derived from success/warning/danger/info/accent roles). This
   removes the current hard-coded `#11131a/#e6e8ef` drift (`TerminalPanel.tsx:139`). The derivation is a
   pure function from token values → `ITheme`, tested with the two token sets.
4. **Boot**: the window stays hidden until `app_ready` (`app.rs:11`), so resolving the theme *before*
   `app_ready` is not a visible flash. `main.tsx` must therefore: read settings via the command client,
   apply `data-theme`, then render/report. `index.html`'s static `color-scheme: dark` meta becomes
   `content="dark light"` (or is removed; the per-theme CSS `color-scheme` is authoritative) and
   `ReadyReport.theme` reports the resolved theme instead of the literal `"dark"`
   (`main.tsx:52-68`; the golden/fixture stays string-typed).
5. **Reduced motion** is read by the toast/overlay code (the existing
   `@media (prefers-reduced-motion: reduce)` block at `shell.css:573` stays as the system fallback).

### 7.4 User overrides: themes yes, colors no (deferred with a trigger)

The prompt asks about "user overrides". B6 ships **theme choice** (system/dark/light), **density** and
**motion**; it does **not** ship a color picker or arbitrary token overrides. Reasons, stated so the
deferral is a decision:

- Every shipped token pair is contrast-gated (§7.2). An arbitrary user color cannot be gated without
  rejecting the user's choice, which is worse UX than not offering it.
- The old product had no theme picker at all and its own gaps record called dark-only a P2 defect;
  light/system is the parity-relevant fix, not a customization framework.
- B7 ships the packaged docs/licences; a user theme JSON format (`themes/<id>.json` with per-token
  values) can then be validated against the same contrast table and rejected with a reason. **Trigger**:
  a user request for a custom theme, or B7's packaging pass deciding to bundle community themes. The
  loader and token boundary are ready (tokens are already named roles).

---

## 8. Welcome, recent, onboarding

### 8.1 The Home destination

A `Home` activity destination (top of the activity bar, before Explorer), also reachable from
`view.home`/`home.open` and set as the initial activity when no tab is open (first run). Content, mapped
to the old captures:

| block | content | old capture | owner |
| --- | --- | --- | --- |
| Header | "codedon." wordmark + one-line product sentence, version | `ide-home`, `gpui-welcome-empty` | B6 |
| Stat chips | workspaces N · index `files_indexed`/`state` · receipts verified/total (from `/v1/receipts` counts) · library entries if configured (`/v1/library/status`) | `ide-home` ("322 verified scraps · 204/204 crates build") | B6 (data from existing routes) |
| Primary actions | **Open folder…** (existing dialog + register/trust flow), **New workspace…** (create in a chosen folder) | both | B6 |
| Onboarding card | the 5-step checklist with progress "Start here · n/5", skip/reset | `gpui-welcome-empty` | B6 (§8.5) |
| Recent | up to 5 workspaces: name, root path, relative time, trust badge; empty state "No workspaces yet — Open folder" | `ide-home` | B6 (§8.2) |
| Legacy recents | "Previous codedon sessions" list from migration, each with an Open action; hidden when empty | — | B6 (§4.8) |
| Receipts | counts + last receipt status; **Create receipt** / **Verify workspace** actions (B2 commands) | `ide-home` | B6 reuses B2 |
| Library | **Open the Library** link (activity) — the old Start-from-library intent cards stay B5-owned | `ide-home` footer | B6/B5 |
| Setup | **Check my setup** (doctor), **Keyboard shortcuts**, **Settings** | `gpui-doctor`, `ide-home` footer | B6 |
| Footer | links: Open the Library · Check my setup · Settings | `ide-home` | B6 |

No dead panels: every block either has data or an action-bearing empty state; the "Start something"
intent cards are a recorded B5 deferral (§16), and the Home page does not render an empty replica of
them.

### 8.2 Recent workspaces

`/v1/workspaces` returns rows ordered by `created_at ASC` (`crates/storage/src/db.rs:409`). B6 does
**not** change the engine ordering (it is a documented list order other screens may rely on); the shell
sorts a copy by `last_opened_at DESC` with `created_at DESC` as tie-break and renders 5 (all in the
settings/workspace section if the user wants more). Timestamps are fixed-precision RFC 3339 UTC, so
lexical sort is valid; a test pins it. The relative time label is computed from the injected `now`
(deterministic tests), and never from a timer per row (one interval for the page, 60 s).

Trust appears beside each row (old sidebar already shows "(untrusted)"); opening an untrusted workspace
is allowed and shows the trust banner (existing behaviour), and workspace-scoped settings stay ignored
until trusted (§4.1). The trust action calls the existing `workspace_trust` command.

### 8.3 Recent files

From the new route (§10.2): `RecentFileView { path, opened_at }`, filtered to paths still present in the
index, ordered `opened_at DESC`, capped 50. Home shows "Recent files" only when a workspace is open and
the list is non-empty (the old home did not have a file list; this is a *new* surface that the prompt's
"welcome/recent" asks for and that quick open needs — recorded as an addition, not parity). Quick open's
empty query uses the same data.

### 8.4 Session restore (the old `restore_session` promise)

`workspace.restoreSession` defaults **true** (old `DEFAULT_RESTORE_SESSION = true`). The shell persists
the tab session in settings, not in the window-state plugin (which owns window geometry only):

- `session: { version: 1, tabs: [{ workspace: WorkspaceId, path: RootRelativePath }], active: usize }`,
  capped at 20 tabs, written with the debounced settings write on tab open/close/activate (no separate
  file and no shutdown hook; a crash loses at most one debounce of tab churn). Paths are root-relative,
  so a moved workspace root does not restore stale absolute paths.
- On boot, after the engine is ready, `/v1/workspaces` is loaded and the settings snapshot is applied:
  if `restoreSession` is on and `session.version` is known, reopen tabs in order (workspace still
  registered → the normal `document_open` path), activate the recorded tab, and show a notice
  "Restored 3 tabs · 1 skipped (file missing)" — never a silent restore, never a fabricated one.
- A newer `session.version` (hand-edited or a newer build) is **not** applied: the tabs are skipped with
  a notice and the file is left alone (the old `Session::restore_plan` rule).
- Dirty buffers are **not** restored here: unsaved text belongs to the step-4 crash-draft journal
  (`CDR2`) and the editor's draft recovery; the session stores tab identity only (the old documented
  rule). This is why the two mechanisms do not fight.
- Off = no read and no write; turning it back on restores the last snapshot (the setting does not clear
  it). Session state is user-scope only (never workspace-scope; it names paths in other workspaces).
- Tests: order/active restore, cap, skipped-missing notice, version mismatch, off, a crashed process
  keeping the last debounced snapshot.

### 8.5 Onboarding: five steps, each completed by a real event

Old discipline kept (`onboarding.rs:1-30`): a step completes on a real app event, never on a timer or a
startup flag; unknown ids in a hand-edited file are preserved; the card shows while incomplete and not
skipped; skip and reset are explicit.

| # | step id | label | completing event | source |
| --- | --- | --- | --- | --- |
| 1 | `open-workspace` | Open a folder | a workspace is created/opened (any trust state) | reducer `workspaces/opened` / controller |
| 2 | `trust-workspace` | Trust a workspace | `workspace_trust` succeeds and `trusted == true` | `workspaces/loaded` state |
| 3 | `open-file` | Open a file | a tab is opened and the document loads (`document/opened`) | reducer |
| 4 | `run-check` | Run a check | a check run is created (`POST /v1/checks` returns a run id) | controller |
| 5 | `use-palette` | Use the command palette | a command runs from the palette (any command, once) | palette component/controller |

- Persisted in `settings.json` → `onboarding: { completed: [ids], skipped: bool, version: 1 }`;
  marking is debounced 300 ms with the other settings writes; a completed step can be re-shown only by
  Reset (Settings > Help & diagnostics > Reset onboarding, confirmed when `confirmDestructive`).
- A step that cannot be completed in the current state (e.g. trust with no workspace) is rendered with
  its enabling action, not a disabled checkbox; the card links to the surface that completes it.
- The card is keyboard-first (a list of steps with buttons, not a mouse-only progress bar) and
  announces completion (`aria-live`). It is dismissible via Skip with a "show again" path in Settings.
- Home hides the card when all steps are complete or skipped (old behaviour), with a "Done — hide" state
  persisted.

### 8.6 Trust integration

Reused, not rebuilt: `POST /v1/workspaces/{id}/trust` (contract rev 3), the sidebar's untrusted suffix,
and the workspace-scope rule (§4.1). Home and doctor show trust state; the settings Workspace section
has a Trust fact/action; onboarding step 2 uses the event. The old parity claim "the desktop app has
first-run onboarding" maps here.

### 8.7 Tests

Home: ordering by `last_opened_at` (fixtures with equal timestamps), trust badges, empty states have
actions, chips derive from fixture routes (no invented numbers), legacy recents render only when
migrated, onboarding card visibility matrix (0/5, partial, complete, skipped), step marking per event
(one test per step; a mark is not repeated), reset/skip flows, relative-time determinism with an
injected clock, axe + aria snapshot. Quick open's empty state ("index not built") is tested with the
index fixture.

---

## 9. About, diagnostics/doctor, updates

### 9.1 One About surface, reused by the dialog

- The Settings **About** tab and the existing `AboutDialog` render the **same** `AboutPanel` component
  (the dialog is a wrapper). That removes the current duplicate-content risk and gives the old
  `ide-settings-about` capture its target; the menu/palette `about.open` command opens the dialog, the
  Settings tab is the in-place version.
- Facts: shell version + build commit (new), contract pair (shell vs engine), engine version/state/
  pid/uptime, platform/arch, data dir + record path + engine binary, identifier, licences, update
  status, doctor summary (last run + counts + "Run doctor").
- **Build commit**: `apps/codedon/src-tauri/build.rs` records the git HEAD (`git rev-parse --short
  HEAD` at build time, empty/`unknown` in a source-less package) into `AppInfo.commit`; the packaged
  build reports `unknown` honestly. A shell test asserts the field is non-empty in a dev build and
  `unknown` when the env override is absent (the build script writes a compile-time env var, so the
  test injects it).
- **Licences**: a Licences dialog rendering `THIRD_PARTY.md` + `THIRD_PARTY-WEB.md` (bundled as text at
  build time via a small Vite virtual module that reads the repo files and computes their SHA-256; the
  Vitest gate asserts the module's hash equals the file on disk, so the shipped copy cannot drift). No
  runtime filesystem access, no new capability.
- The stale `"step 6 shell"` status-bar placeholder is removed and replaced by the settings chip/engine
  state (which is real data).

### 9.2 Doctor: shell-composed checks over existing routes and shell facts

No new engine route. The doctor view-model composes:

| # | check id | source | fail/warn conditions | action |
| --- | --- | --- | --- | --- |
| 1 | `shell` | `app_info` | always ok (informational: version, commit, platform, arch) | — |
| 2 | `engine-reachable` | `engine_status` | `failed`/`restarting` → fail with last error code; `connecting` → warn | Restart engine |
| 3 | `contract-pair` | `engine_status.health` + `app_info` | major mismatch → fail; revision mismatch → fail with "quit and update" | Restart engine / About |
| 4 | `data-dir` | `app_info.data_dir` + a shell writability probe (`diagnostics_probe` writes+removes a temp file in the data dir) | unwritable/absent → fail with path and reason | Reveal folder |
| 5 | `engine-binary` | `app_info.engine_binary` | `null` while engine not ready → warn; missing file → fail | About (path) |
| 6 | `engine-log` | shell log tail (last N lines; already collected for "Copy diagnostics") | last error line present → warn with the line | Copy diagnostics / Reveal logs |
| 7 | `settings` | `settings_get` snapshot errors/warnings | parse/schema error → fail (names the keys); warnings → warn | Open settings.json |
| 8 | `keymap` | `keymap_get` snapshot | parse error → fail; conflicts → warn; reserved → warn | Open keymap |
| 9 | `index` | `/v1/index/status` per open workspace | `degraded`/`limit`/`cold` → warn; `failed` → fail; no workspace → skip | Rebuild index |
| 10 | `lsp` | `/v1/lsp/servers` | any `failed` → warn with reason; none installed → info | Open LSP settings (B7+; row shows the servers) |
| 11 | `terminal` | `terminal_backend` + `terminal_list` | daemon unavailable → fail with the backend error | Retry |
| 12 | `mcp` | `/v1/mcp` | not configured → skip; configured but unverified → warn | Verify (existing `mcp_verify`) |
| 13 | `workspace-trust` | workspace list | an open-but-untrusted workspace → warn ("agents and jobs stay disabled") | Trust |
| 14 | `updates` | `update_status` | `unconfigured` → info ("updates are configured by the packaging phase"); error → warn | — (B7) |

- **Counts line** (in the old capture's format): "14 checks · N ok · W warnings · F failing · S skipped",
  plus "checked <relative time>" from `diagnostics.lastRunAt`. The "Continue anyway" guidance appears
  only when there is at least one failing check and the app is still usable: "You can continue; only
  the affected features are reduced." with the specific reduction named.
- **Per-check row**: status icon + label + status word + detail (one or two lines, the actual reason),
  optional version/where, action button(s). A failing check's detail never says "unknown error" when
  the route has a typed code/message.
- **Copy diagnostics** writes a JSON document to the clipboard (existing
  `clipboard_write_text` command): versions, contract, data dir, engine status/health, settings
  snapshot (values only, with paths; **no secrets exist in B6 settings**), keymap conflicts, doctor rows,
  last 20 log lines with the shell's redaction applied. The redaction boundary is the shell's
  (it already owns logs); the document is reviewed by a test that asserts no token-shaped string.
- **Last run persisted** in settings (`diagnostics.lastRunAt`, `diagnostics.lastCounts`) so About and
  Home can show "last checked"; a run is user-initiated only (Home/Settings button), never on a timer.
  Old capture's "Retry / Back to help / Re-run" affordances map to: Run again, Dismiss, per-check action.
- Doctor is a **view-model** (`lib/model/doctor.ts`) fed by one snapshot call per check (the controller
  fans out with `allSettled`, per-check timeout 2 s, and marks a check `skipped` on timeout with the
  reason — a hung route cannot hang the doctor). Unit tests use the same contract fixtures as the e2e
  bridge.

### 9.3 Updates: the B7 seam, stated honestly

`update_status` (shell command) returns:

```ts
type UpdateStatus =
  | { state: "unconfigured"; currentVersion: string; reason: string }
  | { state: "idle" | "checking" | "downloading"; currentVersion: string; availableVersion?: string }
  | { state: "available"; currentVersion: string; availableVersion: string; notes?: string; publishedAt?: string }
  | { state: "ready"; currentVersion: string; availableVersion: string }   // downloaded + both signatures verified
  | { state: "error"; currentVersion: string; code: string; message: string };
```

B6's implementation returns `unconfigured` with the reason "the updater is wired by the packaging phase
(B7)". The About row renders the fact + reason and **no button** (no dead control); when B7 returns any
other state the row grows Check/Download/Restart actions. The type is designed now so B7 does not change
the UI shape, and the restart-gating rule (§2.4: defer while agent turns/jobs run, with the reason) is
already representable (`ready` + a shell-side gate the UI displays). The `@tauri-apps/plugin-updater`
2.14.1 and its two signature checks are B7's; B6 records the pin for that phase.

### 9.4 Tests

About: every fact renders from fixtures (no "…" left after load), commit shown, licences dialog content
hash matches the repo files, update `unconfigured` has no button, doctor summary links.
Doctor: one test per check's pass/warn/fail/skip translation; per-check timeout path; counts line
exact wording; "Continue anyway" only with failures; copy-diagnostics JSON has the expected keys and no
secret-shaped strings; last-run persists and renders. Axe + aria snapshot for both.

---

## 10. Contract, engine and storage integration

### 10.1 The revision is a finding, not a detail

`contract/v1/VERSION` is **schema revision 10** (B3) and the changelog has a section per revision; the
B4 record claims the next free revision **11 if B3 lands first**, and the B5 record claims 11 if B5 lands
before B4 else 12 (`phase-b4-debugger.md` §6.0, `phase-b5-tools.md` §9.1). B6 must therefore claim
**the next free revision at the moment it lands**, not a literal:

- B3 → 10 (today).
- B4 first → 11 (DAP), B5 → 12, **B6 → 13**.
- B5 first → 11 (tools), B4 → 12, **B6 → 13**.
- B6 alone before both → **11**.

The changelog section is the authority, and the contract test refuses a current revision with no
section; a record that names a literal is stale by definition. B6's wire additions are deliberately
tiny so the collision costs nothing to sequence.

### 10.2 Recent files: +1 route, +2 types, no events/errors

**Route** (additive, authenticated/contract-headered like every route):

```
GET /v1/recent/files?workspace=<ws>&limit=<1..100>   -> RecentFilesResponse
```

**Types** (in `codedon-api`, goldens + ts-rs bindings like every other type):

```rust
pub struct RecentFileView { pub path: RootRelativePath, pub opened_at: Timestamp }
pub struct RecentFilesResponse {
    pub workspace: WorkspaceId,
    pub files: Vec<RecentFileView>,
    /// Rows dropped because the path is no longer in the index (deleted/renamed/moved).
    pub stale: u32,
    pub truncated: bool,
}
```

**Engine wiring** (the owed fix):
- On a successful `POST /v1/documents/open`, enqueue
  `Write::RecordRecentFile(RecentFileRecord { workspace_id, path, opened_at })` through the existing
  `WriteHandle` (the agents subsystem already uses `writer.execute(write).await`,
  `crates/engine/src/agents.rs:699`). The table's unique key is `(workspace_id, path)`; the write must be
  an upsert on `opened_at`. **Open item:** the current SQL is an insert path whose conflict behaviour
  must be checked at implementation (migration 0001 declares the unique key; §17 item 1) — if it is not
  already an upsert, the change is one `ON CONFLICT … DO UPDATE` clause, not a schema change.
- Read path: one indexed query `ORDER BY opened_at DESC LIMIT ?`; the index DB is separate from the
  storage DB, so the route merges: storage rows filtered against the index's `files` table when the
  index is ready, and returned unfiltered with `stale: 0` when it is cold (the response's honesty is
  the `truncated` flag plus the documented limitation; a `stale` count is only claimed when the filter
  actually ran). This keeps the route one cheap read and no walk.
- Cap: 100 rows per workspace written (prune older rows on insert with a bounded delete), response cap
  100, `truncated` when more.
- Renames: `file.renamed` handling should update `recent_files.path` in the same transaction as the
  index path update (`crates/index` + storage write) — if that is more than a small addition, the route's
  stale filter covers it and the record is deferred with the reason (B6 gate picks one).
- Tests: open two files → route order; deleted file → `stale` count; cap; workspace isolation; restart
  persistence; golden + route-table tests; the contract gate (`crates/api/tests/contract.rs`) regenerated
  by its bless test.

**No events, no error codes**: the route reads; it cannot create a new failure class beyond the existing
`workspace_not_found`/`internal`. The closed vocabularies stay closed, which is why the revision is
additive-only.

### 10.3 The engine's settings boundary: seam recorded, not wired

B6 ships **no engine-owned setting**, so the engine does not depend on `codedon-config` and does not read
`settings.json`. What exists and what B6 does with it:

- `LspConfig::apply_settings` (`crates/lsp/src/registry.rs:196-241`) is the seam for
  `{"lsp":{"servers":{...}}}` and is covered by its own tests; `engine/src/services.rs:526-561` still
  constructs `LspConfig::default()`. B6 does **not** wire it and therefore renders no LSP-path settings
  row (no dead control). The owner for wiring is whichever phase first ships an engine-affecting
  setting (B4's debugger config is the likely first), with the following required companion work,
  stated here so it is not rediscovered: (a) the engine resolves `settings.json` through
  `codedon-config` (add the dependency + DAG edge), (b) reload is pull-based on `mtime`+digest or a
  data-dir `notify` watcher if the step-5 watcher can be extended without a second supervisor,
  (c) the UI shows "restart engine to apply" until reload lands, (d) `/v1/health` exposes a settings
  digest so doctor can say "the engine has stale settings" (additive field → its own revision).
- The unused `settings_kv` cache table (`migrations/0001_init.sql:53`) remains a cache with no truth;
  B6 does not use it (files are the truth — the comment already says so).

### 10.4 What is not added

- No `/v1/settings`, `/v1/keymap`, `/v1/doctor` routes: settings/keymap are shell files (§4.1) and the
  doctor composes existing routes (§9.2).
- No new event types: settings/keymap changes are shell-local; the shell has one window (single
  instance) and returns the new snapshot from the command.
- No new error codes for the recent-files read path.
- No `@tauri-apps/plugin-*` npm binding and no new Tauri capability: the settings/keymap commands use
  the app's own typed command allowlist (`commands/allowlist.rs`, `codedon_commands!`), which is the
  existing pattern.

---

## 11. UI architecture, files and state

```
crates/config/                         NEW crate: settings schema/catalog/layers/CST write,
                                       keymap parse/resolve/conflicts, CommandId (ts-rs)
  src/{lib.rs,settings.rs,keymap.rs,command.rs,catalog.rs,write.rs,migrate.rs,schema.rs}
  tests/{settings.rs,keymap.rs,migrate.rs,conformance.rs}   + schema/keymap artifact export

crates/api/src/recent.rs               NEW wire types (recent file view/response)
crates/engine/src/http/recent.rs       NEW GET /v1/recent/files
crates/engine/src/http/documents.rs    open → enqueue RecordRecentFile
crates/storage/src/{db,write}.rs       read recent rows + upsert/prune (implementation detail)

apps/codedon/src-tauri/
  Cargo.toml                           + codedon-config (path)
  build.rs                             + git commit env
  src/commands/settings.rs             settings_get/set/reset/schema/open_file
  src/commands/keymap.rs               keymap_get/set/reset/inspect/import_old/open_file
  src/commands/diagnostics.rs          update_status, diagnostics_probe, diagnostics_copy
  src/commands/app.rs                  AppInfo + commit, ReadyReport theme
  src/menu.rs                          table over CommandId, rebuild on keymap change, dedupe
  capabilities/main.json               + the new allow-* entries (no plugin/window permission)

apps/codedon/src/
  main.tsx                             settings bootstrap before ready; theme attr; theme report
  index.html                           color-scheme dark light
  styles/tokens.css                     light set + --control-border + density/motion attrs
  lib/model/{settings.ts,settingsSearch.ts,keymap.ts,rank.ts,
             commands.ts,keymapVectors.ts,doctor.ts,home.ts,themeContrast.ts,updateStatus.ts}
  lib/api/{commands.ts,generated/*}    new command wrappers + generated types + commands.json
  components/
    settings/{SettingsView,SectionRail,SettingRow,SettingsSearch,KeymapEditor,KeyChordCell,
              AboutPanel,LicencesDialog,DoctorPanel,ResetDialogs}.tsx
    home/{HomeView,RecentList,OnboardingCard,StatChips}.tsx
    palette/{Palette,QuickOpen,PaletteSections,footer}.tsx   (replaces CommandPalette.tsx)
    AppShell.tsx / ActivityBar.tsx / StatusBar.tsx           destinations, settings chip, chord indicator
  e2e/{settings.spec.ts,keymap.spec.ts,palette.spec.ts,quickopen.spec.ts,home.spec.ts,
       doctor.spec.ts,theme.spec.ts} + bridge fixtures
```

Rules kept (the repo's existing boundary lint): `src/lib/model/**` is framework-free (no React/DOM) —
the ranker, keymap matcher, settings search, doctor model and theme-contrast data live there;
`src/components/**` renders only; `src/lib/api/transport.ts` is the only `@tauri-apps/api` importer;
the webview never reads files or holds a token. The settings surface is a **main-area activity panel**,
not a new tab type (§4.6).

State: settings/keymap snapshots live in a small `SettingsStore` (outside the shell reducer? The shell
reducer already owns tabs/activity/palette; settings state is a separate store consumed by the settings
surface and theme/keymap consumers). Decision: a dedicated `settingsStore` (subscribe/snapshot, same
`store.ts` helper) injected via the existing provider, because the shell reducer must not re-render on
every settings keystroke, and the theme/keymap consumers need the snapshot outside the settings route.
The palette/quick-open state stays in the shell reducer (`paletteOpen` today, extended with mode and
query), because it interacts with global shortcuts and focus.

---

## 12. Accessibility and keyboard for B6

Target: WCAG 2.2 AA, same as step-6 §8.5. B6's surfaces add these mappings:

| SC | requirement | B6 evidence |
| --- | --- | --- |
| 1.4.3 Contrast | text ≥ 4.5, large ≥ 3 | §7.2 measured table + the token test (both themes) |
| 1.4.11 Non-text | control boundaries/state ≥ 3:1 | `--control-border` token + the same test; focus ring 7.4/6.4 |
| 2.1.4 Character key shortcuts | single-character shortcuts can be turned off/remapped | bare-character bindings refused; every chord editable; sequences need a modifier first |
| 2.4.3 Focus order | palette → list → item; settings rail → search → rows | aria snapshots + focus-order assertions |
| 2.4.7 Focus visible | visible ring on every control | existing `--focus-ring`; forced-colours mapping |
| 2.4.11 Focus not obscured | palette/settings dialogs not covered | pixel/aria assertions |
| 4.1.2 Name/role/value | combobox/listbox/switch/radio/tab semantics | React Aria components; axe zero violations |
| 3.3.1/3.3.3 Error identification | settings errors name the key/path and the fix | error banner + per-row messages |
| 4.1.3 Status messages | counts/announcements | `aria-live` result count, chord pending, onboarding completion |

Screen-reader script (manual, recorded in evidence): NVDA on Windows/WebView2 and VoiceOver on macOS:
open Settings, search "theme", apply light, open Keymap, record a new chord, trigger a conflict, open
the palette, run a file open, mark onboarding steps, run doctor with a simulated failure. The same
surfaces are axe-scanned in both browser proxies; the palette's existing `toMatchAriaSnapshot` test is
extended to sections and quick open.

---

## 13. Testing and captures

| layer | tests | gate |
| --- | --- | --- |
| **Rust unit** (`codedon-config`) | parse matrix, layering/provenance, schema/catalog drift, CST write, conflict/atomic, keymap parse/resolve/conflicts/sequences, migration fixtures, old-keymap import, schema export drift, default-keymap export drift | G-B6-1/2/3/5/15 |
| **Rust shell** | settings/keymap commands against temp data dirs; menu rebuild + accelerator table; dedupe; `AppInfo.commit`; `update_status`; doctor probe; command allowlist == `CommandId` subset | G-B6-1/3/13 |
| **Rust engine** | `RecordRecentFile` on open; `GET /v1/recent/files` order/stale/cap/isolation; contract goldens/route table; no settings dependency; existing suites stay green | G-B6-9 |
| **TS view-model (Vitest, node)** | ranker golden table + properties + perf; command registry exhaustiveness + default-chord drift; keymap matcher over `keymap-vectors.json`; pending-sequence state machine; settings search/filters; theme contrast table (both sets); doctor translation; home ordering/relative time; update-status rendering decision | G-B6-3/4/6/10/11 |
| **Component (@testing-library)** | settings rows (every `Shipped` row has an effect), search count/empty/filters, keymap recorder (record/commit/cancel/conflict/announce), palette sections/modes/prefixes/empty, quick open empty state, doctor rows/counts/timeout, About facts/licences hash, onboarding step marking, theme switch applies attr | G-B6-1/4/6/12/14 |
| **Playwright e2e (Chromium + WebKit)** | the six parity captures (below), theme persistence across reload, keymap rebind journey (rebind → palette hint updates → key fires → menu label updated if real shell), no-dead-controls audit (drive every rendered settings control/action), axe zero on each surface, aria snapshots, doctor failure fixture | G-B6-14/16/17 |
| **Cross-language conformance** | `contract/keymap-vectors.json` consumed by Rust and Vitest; `contract/default-keymap.json`, `contract/settings.schema.json`, `commands.json` drift-gated | G-B6-2/3/5 |

**Parity captures (the B6 rows of PARITY's 35 + the two doctor/welcome captures the old app used):**

| old capture | new test | assertion |
| --- | --- | --- |
| `settings` | `e2e/settings.spec.ts` "settings sections" | section rail + Appearance rows, controls render from snapshot, axe/aria |
| `settings-search` | "settings search" | query "theme" → count wording "N matching rows across sections", Open section, Clear, no invented rows |
| `settings-about` | "settings about" | version/commit/contract/engine/data-dir/licences/doctor/update rows from fixtures |
| `palette` | `e2e/palette.spec.ts` | sections + live chords + count + footer shortcuts; typing filters; Enter runs |
| `quickopen` | `e2e/quickopen.spec.ts` | filename + directory rows for "parser"; empty query recent files; opening records recent |
| `home` | `e2e/home.spec.ts` | recent workspaces order/time/trust, stat chips from fixtures, onboarding card steps, doctor link |
| `gpui-doctor` | `e2e/doctor.spec.ts` | counts line, per-check status + action, continue-anyway, copy diagnostics |
| `gpui-welcome-empty` | `e2e/home.spec.ts` "first run" | empty recent state with action, onboarding 0/5, no dead blocks |

Captures are new baselines (old GPUI pixels are not a target); the gate is aria/structural + pixel
stability within the new app, matching the B1/B2/B3 capture discipline.

---

## 14. Risks (each with a falsifier)

| id | risk | likelihood | impact | mitigation | falsifier |
| --- | --- | --- | --- | --- | --- |
| R-B6-1 | The VS Code scorer port encodes a subtle comparator rule wrongly, so ranking feels off in a way snapshots miss | medium | medium | golden table from the source's documented classes + properties + the old captures' queries; keep `ufuzzy` as fallback | a recorded query where the port's order is materially worse on the acceptance set, or a discrepancy found by reading the source constants |
| R-B6-2 | `Autocomplete` is marked **RC** in RAC docs; an API change forces rework | medium | low | pin 1.22.1 exactly (already); the component is a thin wrapper so a swap back to `ComboBox` is one file; do not upgrade RAC in this phase | a required bugfix missing from 1.22.1 that forces 1.23 + a capture rewrite |
| R-B6-3 | Palette virtualization + React Aria focus management breaks `aria-activedescendant` or the active row unmounts | medium | medium | `@tanstack/react-virtual` with the focused index pinned; e2e keyboard journey with 200 files; axe | an axe violation or an arrow-key step where the active option is not in the DOM |
| R-B6-4 | Settings are shell-owned → engine and user disagree about an engine-affecting value | low (no engine setting ships) | medium | seam documented (§10.3); doctor digest requirement named; "restart to apply" rule before any engine setting ships | a shipped engine setting without the digest/doctor check or a stale-engine support report |
| R-B6-5 | Native accelerator + renderer both run one keypress (double action) | medium | medium | dedupe window + test; renderer-first ADR pattern | a real-shell test where one keypress runs a command twice |
| R-B6-6 | macOS WKWebView swallows a bound chord, so a rebind appears not to work | medium | medium | curated reserved-chord list + native fallback + inspector says "handled by the native menu" | a user-bindable chord that never reaches the dispatcher and has no fallback |
| R-B6-7 | Old-install migration loses/duplicates data (especially macOS `keymap.json` name collision) | medium | high | backup-before-write (§4.8), non-destructive parse-failure rule, fixtures for the collision, one-time marker | a migrated install with a lost old keymap or a duplicated binding |
| R-B6-8 | Light theme passes the mechanical test but is unreadable in practice (thin fonts, forced-colours) | medium | medium | measured table + both-theme axe + forced-colours screenshots + screen-reader script | a contrast/legibility issue found in the manual NVDA/VoiceOver pass |
| R-B6-9 | "No dead controls" rots when later phases add features | medium | medium | `RowStatus::Deferred` is unrendered; catalog test; every shipped row has an effect test | a rendered control with no effect found in review, or a deferred row in the DOM |
| R-B6-10 | CST write corrupts a file with comments/formatting the user cares about | low | high | CST + re-parse/validate before write + atomic + a comment-preservation test with a fixture file | a write that drops a comment or reformats unrelated keys |
| R-B6-11 | Contract revision collision with B4/B5 | high (process) | low | claim "next free at landing"; the tiny addition; changelog is authority | two changelog sections with the same number, or a re-bless over another phase |
| R-B6-12 | Theme switching breaks CM6 state (undo/history/selection) or xterm rendering | medium | medium | `Compartment` reconfigure (not rebuild); browser tests for history/selection; xterm theme derivation test | a theme switch that resets the editor or leaves terminal colors stale |
| R-B6-13 | Recents route's stale filtering depends on a warm index | medium | low | return rows with a documented limitation, filter when warm; a test for both states | a recent row that points at a deleted file and is not marked stale |
| R-B6-14 | Onboarding feels like a nag or marks steps that were not really done | low | medium | event-driven marking (one test per event), skip/reset, card hidden when complete | a step marked by a timer/launch or a completed checklist with no corresponding action |
| R-B6-15 | Settings search drifts from the catalog (a new key with no keywords) | medium | low | catalog/schema invariant test; keyword required by the type | a search for a shipped id that finds nothing |

---

## 15. B6 gates (each testable, in the repository's gate style)

| id | gate | test |
| --- | --- | --- |
| G-B6-1 | **Settings surface + no dead controls** | The Settings destination exists; every `Shipped` row writes and re-reads; every `Fact`/`Action` row renders from fixtures; no `Deferred` id in the DOM; reset restores defaults; axe zero on every tab. |
| G-B6-2 | **One command vocabulary** | `CommandId` is the sole intent enum; TS command specs are exhaustive (compile-time) and every id has a runnable implementation; menu entries reference only `CommandId`s; a removed/renamed id fails a test. |
| G-B6-3 | **One chord source** | `contract/default-keymap.json` is generated from the Rust defaults; a Vitest drift test asserts the palette hints, the web defaults and the menu accelerators all equal it; the D1 inconsistency is impossible by construction. |
| G-B6-4 | **Palette parity** | Sections Recent/Commands/Files/Symbols, live chords, categories, result count, footer shortcuts, prefix modes, empty states; 200-file keyboard step < 16 ms; axe + aria snapshot. |
| G-B6-5 | **Settings/keymap file integrity** | The 19-document parse matrix; BOM/UTF-16/duplicate/unknown-key behaviour; all-errors JSON Pointer list; CST comment preservation; atomicity seam; digest conflict; schema and default-keymap artifacts drift-gated. |
| G-B6-6 | **Quick open** | Engine candidates ranked in TS; empty query = recent files; `<2` chars makes no engine call; symbols section; selection opens at line; deleted-index empty state has Rebuild. |
| G-B6-7 | **Ranking quality** | The golden order table (≈40 cases) matches; properties hold; the old captures' queries produce the expected top rows; perf p95 < 8 ms on 200 candidates. |
| G-B6-8 | **Command recents** | Command ids (not labels) persist, cap 5, unknown ids dropped with a warning; palette shows Recent for an empty query and recency only as an integer bonus. |
| G-B6-9 | **Recent files owed route** | Opening a document records `recent_files`; `GET /v1/recent/files` order/cap/isolation/stale tests; route in the contract table + golden; no new events/errors; contract gate green. |
| G-B6-10 | **Theme + contrast** | Both token sets parsed from `tokens.css`; every `contrastPairs` pair passes (4.5 text / 3 UI); `--control-border` present; forced-colours keeps borders; theme switch persists and updates CM6/xterm; no `dark: true` hard-code left. |
| G-B6-11 | **Doctor** | Every check's pass/warn/fail/skip from fixtures; counts wording; continue-anyway only with failures; per-check timeout; copy-diagnostics redaction; last-run persisted. |
| G-B6-12 | **Dead text/placeholder audit** | `"step 6 shell"` gone; no status/About placeholder shows a literal that is not data; a grep gate for the old placeholder string. |
| G-B6-13 | **About/commit/licences/update** | Commit stamped (dev) / `unknown` (packaged); licences dialog hash matches repo files; `update_status` unconfigured renders no button; every About fact from a fixture. |
| G-B6-14 | **Accessibility** | axe zero on Settings/Home/palette/quick open/doctor/About, both browser proxies; aria snapshots; NVDA + VoiceOver script recorded; focus order; 2.1.4 rules (no bare-character bindings). |
| G-B6-15 | **Migration** | Old `desktop.json` + `keymap.json` fixtures import with a report; unknown/removed actions listed; backup exists; macOS name-collision fixture; re-run no-op. |
| G-B6-16 | **Parity captures** | The six B6 captures + doctor + first-run capture exist in both browser proxies with aria/pixel assertions; PARITY's B6 row is updated to landed with the evidence link. |
| G-B6-17 | **Real-shell keyboard proof** | A debug Tauri build (the existing launch smoke path) records: a rebind applied from the UI reaches the webview dispatcher **and** the rebuilt native menu, one run per keypress (dedupe); the smoke report carries the proof. |
| G-B6-18 | **No new licence/dependency surprise** | `cargo deny` clean with `codedon-config`'s closure; `pnpm licenses list --prod` clean; `THIRD_PARTY.md` has the VS Code scorer MIT row + licence text; no `@tauri-apps/plugin-*` npm binding; no new capability in `capabilities/main.json` except the app's own `settings_*`/`keymap_*` allow entries. |

---

## 16. Proposed edits to the governing documents (proposed, **not applied**)

1. **PARITY.md**: mark the B6 row `settings/settings-search/settings-about`, `palette`, `quickopen` and
   `home` as landed with the evidence link when B6 closes; **reassign the `home` row from "app shell
   (Step 6)" to B6** (step 6 shipped no Home surface; B6 lands welcome/recent/onboarding, so the row's
   owner was stale, not the feature dropped); add the two extra asserted captures (`doctor`,
   first-run/welcome-empty); move the "Settings/search/quick-open polish" bullet to the landed list; add
   the no-cut rows: (a) library "Start something" intent cards → B5, (b) offline help topics → B7,
   (c) `formatOnSave` → B7/owner, (d) project creation defaults → B1b/B5, (e) engine-owned settings
   (`lsp.servers`, index caps) → the phase that first needs them, with the `codedon-config` reader seam
   named.
2. **`rebuild-core-architecture.md` §2.3**: the `settings_*` command surface is now concrete:
   `settings_get/set/reset/schema/open_file`, `keymap_get/set/reset/inspect/import_old/open_file`,
   `update_status`, `diagnostics_probe`; no engine settings route.
3. **§8.3 Settings**: clarify that in the rebuild the **shell is the writer** and files are the truth;
   workspace scope lives in `<workspace>/.codedon/settings.json` (not `workspace.json`, which stays the
   identity marker) and applies only in trusted workspaces; engine-owned settings are a later phase with
   a pull/mtime reload and a `/v1/health` digest.
4. **§8.1 Files on disk**: add `settings.json`/`keymap.json` are shell-owned; add
   `.codedon/settings.json`.
5. **§9.1/§9.4**: record that B6 calls **no** new window/OS permission and no plugin JS binding; theme
   is webview-level only (native chrome follows the OS; adding `core:window:allow-set-theme` is a B7
   option with a reason).
6. **§12.2 Excluded**: add `cmdk`, `fuse.js` (evaluated for B6, rejected with reasons) and record the
   VS Code scorer as **included MIT with attribution** (a new `LICENSES/` text + `THIRD_PARTY.md` row).
7. **§14 phases**: B4/B5/B6 revision sequencing — B6 takes the next free revision at landing; the
   changelog is the authority.
8. **DECISIONS.md**: add decision 5 "Settings are shell-owned files; the engine reads them (B6)" and
   decision 6 "One `CommandId` + generated default keymap; renderer-first shortcuts with native-menu
   dedupe (B6)".
9. **step-8 record**: correct E88's "path depth" signal (not used by VS Code's comparator) and note the
   `recent_files` write/read gap closed in B6 (with the route reference).
10. **Old-product docs (read-only)**: no edit; the B6 evidence cites `scraplibrary/desktop/gpui/src/…`
    as `[PAIR]`.

---

## 17. Unverified and open items (each names where it is discharged)

| # | open item | discharged by |
| --- | --- | --- |
| 1 | Exact current `RECENT_FILE` upsert SQL (whether `(workspace_id,path)` conflict already updates `opened_at` or needs a migration/`ON CONFLICT` edit) | B6 implementation (G-B6-9); the table + unique key are present in migration 0001 |
| 2 | Whether `Autocomplete` + `ListBox` + `virtualizer` preserve the active option under 200 rows in WebKit | B6 browser test (G-B6-4), both proxies |
| 3 | The reserved-chord list per webview/OS (which chords never reach the renderer) | B6 real-shell smoke matrix (G-B6-17) + the documented ADR-0053 class of findings; the initial list is a curated seed |
| 4 | The exact dedupe window/mechanism against real Tauri menu events on Windows and macOS | B6 G-B6-17 (debug build launch smoke); the 50 ms window is a starting value |
| 5 | Menu labels/accelerator rendering of multi-platform chord strings (e.g. `⌘⇧P`) after `set_menu` | B6 G-B6-17 screenshots on both OSes |
| 6 | CM6 theme `Compartment` reconfigure preserving history/selection in both engines | B6 browser test (G-B6-10) |
| 7 | xterm palette derivation performance/readability (16 ANSI colours from 6 tokens) | B6 G-B6-10 + the existing terminal capture pair |
| 8 | Old `desktop.json` field edge cases (hand-edited unknown keys, `session` version, `recent_times` gaps) | B6 migration fixtures (G-B6-15) built from the old `persist.rs`/`settings.rs` test shapes |
| 9 | Whether `file.renamed` updates `recent_files.path` in one transaction or the stale filter is enough | B6 G-B6-9 (choose the smaller correct change; if the transaction is more than small, the stale filter ships with the limitation recorded) |
| 10 | Light-theme readability in practice (mechanical contrast passes; thin fonts/forced colours are judgement) | B6 NVDA/VoiceOver script + both-theme screenshots (G-B6-14) |
| 11 | Perf of the scorer on the reference Windows host and on WebKit/macOS | B6 G-B6-7 (p95 budget); fallback `ufuzzy` |
| 12 | The exact "next free" revision when B6 lands (B4/B5 order) | the changelog at landing; B6 declares "next free" in its evidence (G-B6-9's contract gate) |

---

## 18. Sources

**Fetched 2026-12-02** (primary; behaviour-deciding):

- crates.io API (`https://crates.io/api/v1/crates/<name>` and `/versions`): `jsonc-parser` (0.34.0,
  2026-09-27), `schemars` (1.2.3, 2026-10-12), `jsonschema` (0.64.1, 2026-12-02; 0.64.0 on 2026-12-01),
  `keyboard-types` (0.8.3, 2025-10-02), `serde_path_to_error` (0.1.20, 2025-09-15),
  `atomic-write-file` (0.3.1, 2026-08-11), `tauri-plugin-updater` (stable 2.14.1; 3.0.0-alpha.3
  2026-10-14), `nucleo-matcher` (0.3.1, MPL-2.0), `fuzzy-matcher` (0.3.7, 2020); docs.rs
  `https://docs.rs/tauri-plugin-updater/latest/tauri_plugin_updater/`.
- npm registry (`https://registry.npmjs.org/<pkg>/latest`): `react-aria-components` (1.22.1 installed,
  1.23.0 latest), `@tanstack/react-virtual` (3.14.31), `cmdk` (1.1.1), `fuse.js` (7.5.0),
  `@leeoniya/ufuzzy` (1.0.19), `fuzzysort` (4.0.2), `@tauri-apps/plugin-updater` (2.14.1).
- Microsoft VS Code documentation, *Keyboard shortcuts*
  (`https://code.visualstudio.com/docs/configure/keybindings`, doc `DateApproved: 12/2/2026`) and *User
  and workspace settings* (`https://code.visualstudio.com/docs/configure/settings`, same date) —
  keybinding evaluation order, chords, remove/disable, scan-code bindings, conflicts (Show Same
  Keybindings), the troubleshooting log, `systemWide`; settings scopes, filters (`@modified`, `@ext`,
  `@lang`, `@tag`), modified indicator, reset, precedence, user-only security settings, object merge.
- Microsoft VS Code source `src/vs/base/common/fuzzyScorer.ts`
  (`https://raw.githubusercontent.com/microsoft/vscode/main/src/vs/base/common/fuzzyScorer.ts`, MIT) —
  `prepareQuery`, `scoreFuzzy`, `scoreItemFuzzy`, `compareItemsByFuzzyScore`, the class thresholds and
  tie-breaks.
- React Aria Components docs: **Autocomplete**
  (`https://raw.githubusercontent.com/adobe/react-spectrum/092229c6/packages/react-aria-components/docs/Autocomplete.mdx`;
  RC, `Autocomplete` + `TextField`/`SearchField` + `Menu`/`ListBox`, sections, controlled input,
  "filtering done on the server" pattern) and the **Command Palette** example
  (`…/docs/examples/command-palette.mdx`: `Autocomplete filter={contains}` + `TextField` + `Menu` in a
  `Dialog`/`Modal`); `ListBoxSection`/`Header` exports verified in the installed 1.22.1 type files.
- Zed docs: *Key bindings* (`https://zed.dev/docs/key-bindings`: keymap editor, contexts/precedence,
  sequences and pending indicator, `use_key_equivalents`, `null` disabling, non-QWERTY) and *All
  settings* (`https://zed.dev/docs/reference/all-settings`: `base_keymap`,
  `command_palette.use_command_history`, Settings Editor search).
- Tauri v2 *Window Menu* guide (`https://v2.tauri.app/learn/window-menu/`; menu building/`set_menu`,
  JS/Rust APIs).
- W3C WAI *Understanding SC 1.4.3* (`https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html`,
  updated 2026-10-04) and *SC 1.4.11*
  (`https://www.w3.org/WAI/WCAG22/Understanding/non-text-contrast.html`) — contrast thresholds, no
  rounding, focus/UI boundaries.
- Tauri renderer-first shortcut ADR 0052 (2026-04-11,
  `https://github.com/refactoringhq/tolaria/blob/64db3602cd14e637163990fc11d8eef98b768cac/docs/adr/0052-renderer-first-shortcut-execution-with-native-menu-dedupe.md`)
  and its follow-up ADR 0053 on macOS WKWebView reserved-chord swallowing — the pattern and the risk B6
  adopts (§5.7).
- `cmdk` README (`https://raw.githubusercontent.com/pacocoursey/cmdk/main/README.md`: auto filter/sort,
  no virtualization, Radix dependency, `shouldFilter`) and the 2026 superset PR that replaced Fuse.js
  with VS Code's path-aware scorer for quick open
  (`https://github.com/superset-sh/superset/pull/3136`) — the rejection basis for both.

**Read in the new repo** (citable paths, working tree):

- `docs/PARITY.md` B6 row + no-cut gate; `docs/rebuild-core-architecture.md` §2.3, §2.4, §8.1–§8.4,
  §9.1/§9.4/§9.5, §12, §14; `docs/DECISIONS.md` 1–4; `docs/research/{step-4-storage-stack.md,step-6-ui-stack.md,step-7-editor-stack.md,step-8-index-lsp-dap.md}`;
  `docs/research/phase-b4-debugger.md` §6.0; `docs/research/phase-b5-tools.md` §9.1.
- `apps/codedon/src/{main.tsx,styles/tokens.css,styles/global.css,index.html}`;
  `components/{AppShell,ActivityBar,StatusBar,CommandPalette,AboutDialog,shell.css}.tsx`;
  `lib/model/{palette,shellReducer,shellController,engineModel,tabs}.ts`;
  `lib/editor/{theme,extensions}.ts`; `lib/api/{commands.ts,transport.ts,generated/*}`;
  `src-tauri/src/{app.rs,menu.rs,engine/data_dir.rs,commands/*}`; `src-tauri/{Cargo.toml,tauri.conf.json,capabilities/main.json}`;
  `crates/{api,engine,index,lsp,storage}/src/…`; `contract/v1/{VERSION,CHANGELOG.md,golden/Routes.json,golden/*}`;
  `e2e/{shell.spec.ts,bridge.ts}`; `deny.toml`; `THIRD_PARTY.md`; `THIRD_PARTY-WEB.md`.

**Read in the old repo** (read-only, `[PAIR]`):

- `desktop/gpui/src/{settings.rs,keymap.rs,palette.rs,welcome.rs,onboarding.rs,persist.rs,paths.rs,doctor.rs,help.rs,ide.rs}`;
  `docs/{gpui.md,ui-redesign.md,ui-audit.md,product-gaps.md,zed-compat.md}`; the captures
  `docs/img/{ide-settings,ide-settings-search,ide-settings-about,ide-palette,ide-quickopen,ide-home,gpui-doctor,gpui-palette,gpui-settings,gpui-welcome-empty,ui-settings,ui-welcome-empty}.png`.
