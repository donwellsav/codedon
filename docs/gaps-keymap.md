# Gap: full keybinding coverage (default keymap, Settings → Keys, runtime dispatch)

*2026-12-03. Gap phase for `codedon` at head `1a79548` (working tree; no release work, nothing
committed). The subject is the `PARITY-GAPS.md` settings/keymap row (old audit line 322 and matrix
row 372) and B6's own limits: the compiled table shipped **23 bindings over 46 command ids**, the
old product shipped **87 bindings**, and `Settings → Keys` was a flat global-only table with no
unbound list, no conflict inspector, no import/export and no `when` scope.*

**Status in one sentence.** Every user-facing `CommandId` now has a sensible VS Code/Zed-shaped
default binding (48 commands → **56 bindings**, 0 conflicts, 0 unbound, 0 resolver problems), in
four scopes (`global`, `editor`, `search`, `terminal`), with a platform-aware reserved-chord table
and generated artifacts; `Settings → Keys` groups all commands by category, shows the live chord
and `when` context, filters, records/rebinds/resets, imports/exports, inspects conflicts and answers
"which command runs here"; and the renderer-first dispatcher is proven to execute a newly recorded
chord through the same `run()` path the menu uses.

---

## 1. Result table (measured on this host, 2026-12-03)

| gate | result |
| --- | --- |
| **Keymap coverage** | `contract/commands.json`: **48 command ids**, **48/48 bound** (`default_sequence` non-null on every row). `contract/default-keymap.json`: **56 bindings** — 50 global, 4 editor, 1 search, 1 terminal. The old product's 87 bindings covered a larger action set; the accepted direction is still "the new vocabulary is fully bound". |
| **No conflicts / no problems** | The compiled table resolves with `conflicts: []`, `problems: []` (a unit test asserts an empty problem list, not merely no errors). A same-context chord collision is reported with the later binding winning; two spellings of one keypress (`Ctrl+Shift+E` recorded vs `Mod+Shift+E` default on Windows) are normalized before comparison so a real conflict is not hidden by spelling. |
| **Contexts** | New `search` context in `Context` (`global < workspace < panel < search < editor < terminal < dialog`), matched in the renderer's `contextStack()` from the focused surface. Context-scoped defaults: editor `Ctrl+PageDown`/`Ctrl+PageUp` (next/previous tab), `Ctrl+F4` (close), `F8` (problems), search `F5` (refresh), terminal `Ctrl+J` (collapse the dock). |
| **Platform modifiers + reserved** | `Mod` is used throughout (Meta on macOS, Ctrl elsewhere); `Ctrl+Tab`/`Ctrl+Shift+Tab`/``Ctrl+` `` are explicit because they must be the same key on both platforms. Reserved table grew 7 → **16**: the 7 webview chords (`Mod+W/T/N/R/Q/L`, `Mod+Shift+L`) plus **9 macOS-only** OS chords (`Mod+Space`, `Mod+Tab`, ``Mod+` ``, `Mod+H`, `Mod+M`, `Mod+Shift+Q`, `Mod+Shift+3/4/5`). A macOS-only entry is refused on macOS and legal on Windows/Linux; the vectors assert both ends. |
| **Generated artifacts** | `contract/default-keymap.json` (56 rows: command, category, context, canonical sequence, accelerator, both display forms, menu flag, plus the 16 reserved rows), `contract/commands.json` (48 rows: id, **category**, menu flag, default sequence), `contract/keymap-vectors.json` (**23 inspector vectors** over `global`/`editor`/`search`/`terminal`, 2 conflict vectors including the cross-spelling one, prefix vectors, the reserved platform split), `contract/settings.schema.json` re-blessed unchanged. Drift-gated by `crates/config/tests/artifacts.rs` and the Vitest conformance suite. |
| **Settings → Keys** | One table grouped by category (View/File/Go/Preferences/Workspace/Engine/Help/Developer) over all 48 commands; each row shows its `when` context select, live chord pills with a `when` label, the source and per-row reset; global search over label/id/category/chord/context; unbound list (empty with the shipped table, but real); conflict inspector (conflicts, problems, reserved list, "record a chord to inspect" with matches/winner/active); Export → clipboard JSON, Import file → validated per-binding writes with an applied/refused report; Reset all / Open keymap.json / Import old keymap. Keyboard path: chord cell Enter opens the recorder, chord records, Enter commits, Escape cancels, Backspace resets; every control is a native button/select with an accessible name. |
| **Runtime dispatch** | The renderer matcher is rebuilt when the resolved snapshot changes (`matcherSnapshot !== snapshot`), so a recorded chord executes on the very next keypress; the inspector normalizes `Mod` before matching (Rust + bridge); Rust `resolve()` normalizes conflicts/prefix/shadowing across `Mod`/platform spellings; menu entries are now unique per command (no two native accelerators can collide) and every menu command has a binding. A Vitest enumerates **all 48 ids** through `run()` and fails on any "Unknown command" (no dead commands). |
| **Tests** | Rust `codedon-config`: **69 lib tests + 7 artifact drift tests** (new: full coverage, silent defaults, no duplicate chord per context, reserved platform split, context resolution, menu-accelerator uniqueness, inspector `Mod` normalization, cross-spelling conflict). Vitest: new `keymapEditor.test.ts` (10) + `commandsRuntime.test.ts` (7), `b6.test.ts` replayed over the new vectors (38). Playwright: `e2e/gaps.keymap.spec.ts` **6 journeys × 2 browsers** (list/group/when, filter, rebind+execute+default-survives, conflict+reset, inspector, export/import+execute), axe wcag2a/aa zero. |
| **Captures** | `docs/evidence/parity/ide-settings.png` re-run (bytes unchanged: that capture is the Appearance section) and `ide-menu.{png,aria.txt}` **rewritten** — the native-menu model is the Keys table, now 48 commands (aria 21 KB → 53 KB). Both are produced by `e2e/parity.captures.spec.ts`; its assertions still match (rowheaders are the command labels; the chord text is present). |
| **Docs** | this file; `PARITY-GAPS.md` rows 18 (menu), 19 (palette), 22 (settings) and matrix rows "Settings/keymap/menu/palette" and "Menu/keymap" updated with the new counts and the honest remainder. |

## 2. The default table, in bands

The table is readable as a scheme rather than 56 arbitrary chords:

| band | chords | examples |
| --- | --- | --- |
| **Search & navigation** | `Mod+Shift+P`/`F1`, `Mod+K`, `Mod+P`, `Mod+O`, `Mod+S`, `Mod+Alt+W`, `Ctrl+Tab`/`Ctrl+Shift+Tab`, `Mod+0`, `Mod+B` | palette, unified palette, quick open, open workspace, save, close editor, tab MRU, focus/toggle sidebar |
| **Surface band** (`Mod+Shift+<letter>`) | Explorer `E`, Search `F`, Source Control `G`, Debug `D`, Problems `M`, Agents `A`, Library `B`, Jobs `O`, Tools `X`, Tasks `T`, Output `U`, Tools dock `K`, Terminal `J`, Home `H`, Theme `Y`, Engine restart `R`, Shortcuts `S`; receipts/workflows on `Mod+Alt+Shift+{I,W}` to stay off Web Inspector and OS-close | the VS Code family for the surfaces that have a VS Code chord, plus product-specific letters for the rest |
| **Terminal** | ``Ctrl+` `` (VS Code) and `Mod+Shift+J`; terminal-scope `Ctrl+J` | both open/collapse the shared dock |
| **Preferences band** (`Mod+Alt+<letter>`) | settings file `,`, keymap `K`, doctor `G`, motion `M`, density `D`, about `A`, licences `L` | non-destructive preferences |
| **Reset/import band** (`Mod+Alt+Shift+<letter>`) | settings reset `,`, keymap file `K`, inspect `I`, reset `R`, import old `M`, copy diagnostics `C`, reveal logs `L`, reset onboarding `H`, skip onboarding `S` | destructive or developer actions are the hardest to hit by accident |
| **Editor/search/terminal scopes** | `Ctrl+PageDown`/`Ctrl+PageUp`, `Ctrl+F4`, `F8`, `F5`, `Ctrl+J` | only apply in their surface, never globally |

`contract/default-keymap.json` is the machine-readable truth; the table is generated from
`DEFAULT_BINDINGS` in `crates/config/src/keymap.rs` and cannot drift.

## 3. Settings → Keys (what the user gets)

- **All commands, grouped**: every `CommandId` is a row, grouped by its generated category. A command
  with no binding is listed under "Unbound commands", never hidden.
- **Live chord + `when`**: each binding is a pill with the platform display and its context label;
  the row's context `<select>` chooses the scope for the next recording ("Anywhere", "Editor
  focused", "Search focused", "Terminal focused", …).
- **Rebind / reset**: clicking a chord records a replacement in that binding's context; `Record…`
  adds one in the selected context; `Reset` removes the user override (so defaults come back);
  `Reset all bindings` runs `keymap.reset`. Backspace in the recorder resets too.
- **Search**: filters by label, command id, category, rendered chord and `when` context.
- **Conflict inspector**: the resolver's conflicts and problems, the reserved chords for the current
  platform (with reasons), and a recorder that answers "which command runs here?" for a chord —
  every match with its scope/source/active flag and the winner.
- **Import/export**: Export copies the effective bindings as a `codedon-keymap/1` document
  (importable on another machine); Import reads a `keymap.json` file through the same shape, rejects
  reserved/unknown/malformed/duplicate bindings with a per-item report, and writes the accepted ones
  through the shell's validated `keymap_set_binding`. "Import old keymap" (the old product's file)
  is unchanged.
- **Keyboard/AT**: the table has a caption and scoped headers; every chord, record, reset, import
  and export control is a native button or file input with an accessible name; recorder keys are
  swallowed only while recording; status is announced through `role="status"` live regions.

## 4. Runtime dispatch (why a rebind actually works)

- `commandsRuntime.handleKeyDown()` normalizes the event, matches through `SequenceMatcher` over the
  resolved snapshot, and calls the same `run()` as the palette and the native menu (`command:invoke`)
  — one command, one implementation.
- The matcher is rebuilt whenever the snapshot object changes. Before this gap the matcher cached
  the first snapshot forever, so a recorded chord was written but not matched until the next reload
  (the e2e journey caught it); now the next keypress runs the new chord.
- `codedon_config::keymap::inspect()` resolves `Mod` for the snapshot's platform before comparing, so
  a chord recorded by a real Windows/macOS keypress finds the cross-platform default it belongs to.
- `resolve()` compares conflicts/prefixes/shadowing on the platform-resolved form. A user recording
  `Ctrl+Shift+E` on Windows now collides with the `Mod+Shift+E` default it shadows (a reported
  conflict), and an old-migration file that restates the same command is a warning, not an error
  (a migration cannot be blocked by its own compatibility file).
- Menu accelerators come from `KeymapSnapshot::menu_accelerators` (global single-stroke bindings
  only); every menu command has a binding, and the menu table has one entry per command, so two
  items can never carry the same accelerator. `keymap_set_binding`/`reset` rebuild the native menu
  from the same snapshot.

## 5. Tests and captures run (this host)

```text
# Rust — config crate (the keymap's owner)
cargo test -p codedon-config                                     # 69 lib + 7 artifact tests (1 ignored bless)
cargo test -p codedon-config --test artifacts -- --ignored export_artifacts
cargo clippy -p codedon-config --all-targets -- -D warnings      # clean
cargo fmt -p codedon-config -- --check                           # clean
node tools/gen_b6_fakes.mjs                                      # TS fixture from the artifact

# Rust — shell (menu table + snapshot)
cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml --lib   # 121 passed
cargo clippy --manifest-path apps/codedon/src-tauri/Cargo.toml --all-targets -- -D warnings  # clean
cargo fmt --manifest-path apps/codedon/src-tauri/Cargo.toml -- --check                        # clean

# Rust — the rest of the workspace (test targets; the engine binary and shell are covered above/not buildable here)
cargo test --workspace --exclude codedond --exclude codedon-app --tests   # exit 0, every suite green

# Web — the keymap editor, runtime and conformance
pnpm typecheck                                                   # 3 TS configs, clean
pnpm lint                                                        # clean
pnpm test                                                        # 446 Vitest tests passed
pnpm build                                                       # vite build ok
pnpm licenses:check                                              # 79 shipped / 285 total packages in allowlist
pnpm third-party:web:check                                       # npm audit trail matches the installed graph
pnpm bindings:check (CODEDON_CARGO=rustup run 1.99.0 cargo)      # generated files current; fails only on the
                                                                 # uncommitted diff (see caveat 8)
python tools/check_dag.py                                        # 18 crates, every edge points down
cargo deny check                                                 # advisories/bans/licenses/sources ok

# Browser evidence (both projects; production bundle + typed bridge)
pnpm playwright test e2e/gaps.keymap.spec.ts --project=chromium --retries=0   # 6/6
pnpm playwright test e2e/gaps.keymap.spec.ts --project=webkit --workers=1 --retries=0  # 6/6
pnpm playwright test e2e/b6.spec.ts                                           # 18/18 (9 × 2 browsers)
pnpm playwright test e2e/parity.captures.spec.ts --project=chromium -g "ide-settings|ide-menu"  # 4/4, captures rewritten
```

The focused keymap Vitest set is 61 tests: 10 `keymapEditor` + 7 `commandsRuntime` + 38 `b6`
(conformance/drift) + 6 `b6Settings` component tests. The cross-language vectors are replayed
there: every chord vector, all 23 inspector vectors (including the `Ctrl+Shift+G`/`Mod+Shift+G`
case), the conflict vectors and the reserved platform split must agree between the Rust resolver
and the TypeScript matcher, and the command/category/default-sequence drift gate fails if either
side changes alone.

**WebKit note.** The two WebKit runs show the repo's known parallel-load flake: one full run at
`--workers=4 --retries=0` lost a browser (`Target page, context or browser has been closed`) on two
tests, and the committed configuration's one retry covers it. `--workers=1 --retries=0` is 6/6
deterministic; the failures were infrastructure, not product assertions. `ide-menu` and
`ide-settings` captures were regenerated (`ide-menu` aria 21 KB → 53 KB because the table now lists
48 commands).

## 6. Honest remainder (each names why)

1. **The real-window native menu was still not exercised.** A launched Tauri window is outside the
   Playwright proxy; the Rust menu table/accelerator tests and the in-app Keys-table capture stand in
   for it, exactly as recorded in `docs/parity/WEBVIEW-A11Y.md` and B6 §7.5. Gate 4 `[NOT RUN]`.
2. **Real WebView2/WKWebView key delivery is `[NOT RUN]`.** Playwright's Chromium/WebKit proxies
   deliver the chords; the real-webview matrix remains the gate-4 item (no Tauri driver/msedgedriver/
   NVDA on this host).
3. **A recorded chord is stored platform-specific.** The recorder emits what the platform produced
   (`Ctrl+…`/`Meta+…`); the compiled defaults stay portable `Mod+…`. Resolution/conflict/inspector
   normalize both, and the runtime matches both, but a user override is not rewritten to `Mod` — so
   a `keymap.json` copied from Windows to macOS keeps literal Ctrl chords. The export documents this;
   converting recorded chords to `Mod` is a possible follow-up (an explicit `Mod` choice in the
   recorder would be the UI for it).
4. **Export goes through the clipboard, not a file picker.** `Export keymap` copies an importable
   JSON document (the shell has no file-dialog plugin capability); `Open keymap.json` is the
   file-writing escape hatch, and Import reads a file and writes through the validated shell
   command. This is documented in the UI copy and here.
5. **The macOS reserved list is curated, not exhaustive.** 9 OS chords are reserved and tested; the
   OS owns more shortcuts than any static list can enumerate, so a future real-window smoke matrix
   should extend it.
6. **42 of 48 commands are menu items.** `command.palette.unified`, `sidebar.focus`,
   `appearance.motion.toggle`, `appearance.density.toggle`, `keymap.inspect` and `onboarding.skip`
   are palette/table-only by design (they are discoverable in Settings → Keys and the palette); the
   six omissions are explicit, not dead.
7. **No per-workspace keymap.** The user `keymap.json` is global (the shell's B6 design); a workspace
   layer would need the trusted-workspace scoping the settings files already have.
8. **Shared-tree gates at the time of writing.** This working tree is shared with the concurrent
   `gap-debug-attach` phase, which owns the DAP attach/source changes (`crates/{api,dap,engine}`,
   `src-tauri/src/commands/dap.rs`, `e2e/debug.spec.ts`, `ide-debug` capture, `commands.json`
   registry). The keymap gates above are green; three whole-tree gates are not, and none involves a
   keymap file:
   - `cargo fmt --all --check` was clean on the final run (the concurrent DAP files were formatted by
     their owner after the first attempt); `cargo fmt -p codedon-config` and the shell manifest were
     clean throughout.
   - `cargo test --workspace --exclude codedon-app` could not finish: with two Rust builds sharing
     `target/`, `codedond`'s DAP/document test targets saw `E0463`/ICE and missing `typst_pdf`/`krilla`
     rlibs, and `codedon-library`'s `b1_measure` example does not compile against the current
     committed `ReportArtifacts` (a pre-existing tree state, unrelated to keymap). The narrowed
     `cargo test --workspace --exclude codedond --exclude codedon-app --tests` **exits 0** (every
     test target green), so the keymap-adjacent crates are clean.
   - `cargo test` for the shell fails `tests/bindings.rs::the_capability_grants_exactly_the_allowlist…`
     because `allow-dap-processes` is in the allowlist but not yet in
     `capabilities/main.json` — the concurrent agent's DAP command, not the menu/keymap code.
   - `pnpm bindings:check` regenerated the DAP types into the tree (they were stale mid-flight) and
     then correctly fails on the resulting uncommitted diff; a second run reports the same set, i.e.
     the generated files are current. It cannot pass in a deliberately-uncommitted tree.
9. **No chord-conflict auto-resolution UI.** The inspector names the winner and the row is editable,
   but there is no one-click "keep this command" action; the user rebinds or resets.
10. **The context stack is state-derived, not DOM-focus-derived.** `contextStack()` infers `editor`
    from an open tab + Explorer/Search activity and `terminal` from the open dock; a user binding
    scoped to `editor` therefore applies whenever the editor surface is the visible route, not only
    when the CodeMirror element holds focus. That matches the shipped B6 design and the runtime
    tests; DOM focus tracking would make it exact.
11. **Native accelerators are only string-validated here.** Menu items pass
    `Chord::accelerator()` strings (muda's documented `Code` spellings: letters, `Comma`, `Tab`,
    `Backquote`, `F1`–`F24`); the Rust menu test proves the table is well-formed and unique, but the
    OS's own parse of the accelerator happens when the real window is built (gate-4 item 1).

## 8. Uncommitted paths (this gap only)

Rust/config:

- `crates/config/src/command.rs` (category vocabulary)
- `crates/config/src/keymap.rs` (search context, full default table, reserved table/platform split, normalization, artifacts, tests)
- `crates/config/src/menu.rs` (expanded menu table)
- `crates/config/src/chord.rs` (`Platform::parse`)
- `contract/default-keymap.json`, `contract/commands.json`, `contract/keymap-vectors.json`, `contract/settings.schema.json` (regenerated)

Shell Rust:

- `apps/codedon/src-tauri/src/menu.rs` (snapshot literal + unique-menu test)

TypeScript/UI:

- `apps/codedon/src/lib/model/keymap.ts` (search context, reserved view, context labels)
- `apps/codedon/src/lib/model/keymapEditor.ts` (new view model: groups/unbound/filter/export/import/inspector)
- `apps/codedon/src/lib/model/commandsRuntime.ts` (context stack, matcher rebuild, export/import)
- `apps/codedon/src/components/settings/SettingsView.tsx` (Keys surface rewrite)
- `apps/codedon/src/components/shell.css` (Keys styles)
- `apps/codedon/src/test/b6Fakes.ts`, `apps/codedon/src/test/b6DefaultKeymap.ts` (generated fixture)
- `tools/gen_b6_fakes.mjs` (fixture generator emits the reserved list)

Tests/captures/docs:

- `apps/codedon/src/lib/model/__tests__/b6.test.ts`
- `apps/codedon/src/lib/model/__tests__/keymapEditor.test.ts` (new)
- `apps/codedon/src/lib/model/__tests__/commandsRuntime.test.ts` (new)
- `apps/codedon/e2e/gaps.keymap.spec.ts` (new)
- `apps/codedon/e2e/bridge.ts` (stateful keymap + inspector)
- `docs/evidence/parity/ide-settings.{png,aria.txt}`, `ide-menu.{png,aria.txt}` (regenerated)
- `docs/gaps-keymap.md` (this file), `docs/PARITY-GAPS.md`

The concurrent `gap-debug-attach` work shares this working tree (`dap_processes` client/`Dap*`
bindings, `contract/v1` files); those paths are not part of this gap and are not listed above.

## 9. Appendix — the generated default table (56 bindings)

Regenerate with cargo test -p codedon-config --test artifacts -- --ignored export_artifacts; this is contract/default-keymap.json in readable form. The parenthesised ditor/search/	erminal marks are context-scoped bindings (all unmarked rows are global).

| command | category | sequence | Windows display |
| --- | --- | --- | --- |
| `activity.agents` | View | `Mod+Shift+A` | Ctrl+Shift+A |
| `activity.changes` | View | `Mod+Shift+G` | Ctrl+Shift+G |
| `activity.jobs` | View | `Mod+Shift+O` | Ctrl+Shift+O |
| `activity.library` | View | `Mod+Shift+B` | Ctrl+Shift+B |
| `activity.problems` | View | `F8` _(editor)_ | F8 |
| `activity.problems` | View | `Mod+Shift+M` | Ctrl+Shift+M |
| `activity.receipts` | View | `Mod+Alt+Shift+Y` | Ctrl+Alt+Shift+Y |
| `activity.tools` | View | `Mod+Shift+X` | Ctrl+Shift+X |
| `activity.workflows` | View | `Mod+Alt+Shift+W` | Ctrl+Alt+Shift+W |
| `command.palette` | View | `F1` | F1 |
| `command.palette` | View | `Mod+Shift+P` | Ctrl+Shift+P |
| `command.palette.unified` | View | `Mod+K` | Ctrl+K |
| `dock.debug` | View | `Mod+Shift+D` | Ctrl+Shift+D |
| `dock.output` | View | `Mod+Shift+U` | Ctrl+Shift+U |
| `dock.tasks` | View | `Mod+Shift+T` | Ctrl+Shift+T |
| `dock.terminal` | View | `Ctrl+Backquote` | Ctrl+Backquote |
| `dock.terminal` | View | `Ctrl+J` _(terminal)_ | Ctrl+J |
| `dock.terminal` | View | `Mod+Shift+J` | Ctrl+Shift+J |
| `dock.tools` | View | `Mod+Shift+K` | Ctrl+Shift+K |
| `sidebar.focus` | View | `Mod+0` | Ctrl+0 |
| `sidebar.toggle` | View | `Mod+B` | Ctrl+B |
| `tab.next` | View | `Ctrl+PageDown` _(editor)_ | Ctrl+PageDown |
| `tab.next` | View | `Ctrl+Tab` | Ctrl+Tab |
| `tab.previous` | View | `Ctrl+PageUp` _(editor)_ | Ctrl+PageUp |
| `tab.previous` | View | `Ctrl+Shift+Tab` | Ctrl+Shift+Tab |
| `view.explorer` | View | `Mod+Shift+E` | Ctrl+Shift+E |
| `view.search` | View | `Mod+Shift+F` | Ctrl+Shift+F |
| `file.save` | File | `Mod+S` | Ctrl+S |
| `tab.close` | File | `Ctrl+F4` _(editor)_ | Ctrl+F4 |
| `tab.close` | File | `Mod+Alt+W` | Ctrl+Alt+W |
| `workspace.open` | File | `Mod+O` | Ctrl+O |
| `quick.open` | Go | `Mod+P` | Ctrl+P |
| `view.home` | Go | `Mod+Shift+H` | Ctrl+Shift+H |
| `appearance.density.toggle` | Preferences | `Mod+Alt+D` | Ctrl+Alt+D |
| `appearance.motion.toggle` | Preferences | `Mod+Alt+M` | Ctrl+Alt+M |
| `keymap.importOld` | Preferences | `Mod+Alt+Shift+M` | Ctrl+Alt+Shift+M |
| `keymap.open` | Preferences | `Mod+Alt+K` | Ctrl+Alt+K |
| `keymap.openFile` | Preferences | `Mod+Alt+Shift+K` | Ctrl+Alt+Shift+K |
| `keymap.reset` | Preferences | `Mod+Alt+Shift+R` | Ctrl+Alt+Shift+R |
| `settings.open` | Preferences | `Mod+,` | Ctrl+, |
| `settings.openFile` | Preferences | `Mod+Alt+,` | Ctrl+Alt+, |
| `settings.reset` | Preferences | `Mod+Alt+Shift+,` | Ctrl+Alt+Shift+, |
| `theme.toggle` | Preferences | `Mod+Shift+Y` | Ctrl+Shift+Y |
| `workspace.refresh` | Workspace | `F5` _(search)_ | F5 |
| `workspace.refresh` | Workspace | `Mod+Alt+R` | Ctrl+Alt+R |
| `workspace.trust` | Workspace | `Mod+Alt+T` | Ctrl+Alt+T |
| `engine.restart` | Engine | `Mod+Shift+R` | Ctrl+Shift+R |
| `about.licences` | Help | `Mod+Alt+L` | Ctrl+Alt+L |
| `about.open` | Help | `Mod+Alt+A` | Ctrl+Alt+A |
| `help.copyDiagnostics` | Help | `Mod+Alt+Shift+C` | Ctrl+Alt+Shift+C |
| `help.resetOnboarding` | Help | `Mod+Alt+Shift+H` | Ctrl+Alt+Shift+H |
| `help.revealLogs` | Help | `Mod+Alt+Shift+L` | Ctrl+Alt+Shift+L |
| `help.shortcuts` | Help | `Mod+Shift+S` | Ctrl+Shift+S |
| `onboarding.skip` | Help | `Mod+Alt+Shift+S` | Ctrl+Alt+Shift+S |
| `view.doctor` | Help | `Mod+Alt+G` | Ctrl+Alt+G |
| `keymap.inspect` | Developer | `Mod+Alt+Shift+I` | Ctrl+Alt+Shift+I |

Reserved on every platform: `Mod+W`, `Mod+T`, `Mod+N`, `Mod+R`, `Mod+Q`, `Mod+L`, `Mod+Shift+L`. macOS-only: `Mod+Space`, `Mod+Tab`, `Mod+Backquote`, `Mod+H`, `Mod+M`, `Mod+Shift+Q`, `Mod+Shift+3`, `Mod+Shift+4`, `Mod+Shift+5`.

