# Gap record — LSP depth (B8.5 follow-up, round B8.5b)

*Closes the LSP row of [`PARITY-GAPS.md`](PARITY-GAPS.md) §4 and §5.1: the depth verbs and the
configuration/import surface the old engine documented
(`docs/rust-engine.md:264-267` — `status`, `GET/PUT config`, `import`, `sync`, `complete`, `hover`,
`definition`, `references`, `symbols`, `format`, `diagnostics`, `rename`, `rename/apply`,
`code-actions`, `code-actions/apply`, `signature`, `inlay-hints`, `workspace-symbols`,
`semantic-tokens`). Governing record: [`scaffold-b8.3-b8.6-evidence.md`](scaffold-b8.3-b8.6-evidence.md)
§7 (the deliberate limits this round discharges) and
[`research/step-8-index-lsp-dap.md`](research/step-8-index-lsp-dap.md) §4.*

**Contract:** the combined round is **schema revision 19**
(`schema_digest=fnv1a128:cccc62f135c1f47a1009503d7d09f08e`, **228 route templates**, **496 golden
cases**). This file owns the LSP portion: **7 new route templates** and **17 new wire types**.

---

## 1. What was missing (the B8.5 evidence §7 list, verbatim)

> `workspaceSymbol`, `semanticTokens`, `inlayHints` and signature-help *UI* are not surfaced (the
> engine's routes/tables for them are future work); `codeAction` uses a cursor-collapsed range
> because `LspRequest` carries a position, not a range.

The old engine also had `GET/PUT config` and `import`, and a project-config file (validation +
server order) that the rebuild had replaced with an unwired `LspConfig::apply_settings` seam
(`crates/lsp/src/registry.rs`; research §4.4).

## 2. What landed

### 2.1 Wire (additive; revision 19)

| route | request → answer | rules and honesty |
| --- | --- | --- |
| `POST /v1/lsp/workspace_symbols` | `LspWorkspaceSymbolsRequest{workspace, query, language?, limit?}` → `LspWorkspaceSymbolsResponse{symbols, truncated, refused}` | `workspace/symbol` against the active language's server (or the first enabled server). Every absolute `file://` location is projected to a `RootRelativePath`; an outside-root location increments `refused` and is **never** opened. 200 default / 1,000 hard. |
| `POST /v1/lsp/inlay_hints` | `LspInlayHintsRequest{workspace, path, version?, text?, range?}` → `LspInlayHintsResponse{hints, truncated}` | `textDocument/inlayHint`; positions translated once by the client (UTF-16 for the UI). Label/kind/tooltip/padding only — `textEdits` are not offered (accepting a hint is not part of this surface). 2,000 cap. |
| `POST /v1/lsp/semantic_tokens` | `LspSemanticTokensRequest{workspace, path, version?, text?}` → `LspSemanticTokensResponse{tokens, truncated}` | `textDocument/semanticTokens/full`; the relative five-integer stream is decoded against the **server's own legend** (`SemanticTokensLegend`) and converted from the negotiated encoding to absolute UTF-16 (`crates/lsp/src/features.rs`). Unknown legend indices are named `unknown`, never guessed. 20,000 cap; full request only (no delta/range). |
| `GET /v1/lsp/config` | `LspServersQuery{workspace, language?}` → `LspConfigResponse{servers, max_servers_total, max_servers_per_root}` | Per-server effective row: enabled, path, args, env **names** (values are stored but never echoed), `initializationOptions`, install hint, observed state, version, `registry`/`user` source. |
| `PUT /v1/lsp/config` | `LspConfigUpdateRequest{workspace, servers:[LspServerConfigChange]}` → `LspConfigResponse` | Applies enable/path/args/env/`initializationOptions` (JSON `null` clears), persists to `<data>/lsp.json` atomically (temp + rename), reconfigures every open pool and **stops** a disabled server. `reset:true` forgets the stored row. |
| `POST /v1/lsp/config/import` | `LspConfigImportRequest{workspace, config: Value}` → `{imported, skipped, config}` | Accepts the settings envelope (`{"lsp":{"servers":{…}}}`), an array of `{id,…}` rows, or a bare id-keyed object. Unknown ids and malformed entries are reported with a reason; a good entry never fails because a later one is bad. |
| `POST /v1/lsp/config/detect` | `LspConfigDetectRequest{workspace}` → `LspServersResponse` | Drops the 60 s detection cache and re-probes; the same status shape as `GET /v1/lsp/servers`. |

`LspRequest` gained `range`, and `codeAction` now passes it: the server sees the **selection**, not
a collapsed cursor (the preview route uses the same range). The generic document-scoped method
table gained `codeLens` (see §3). The client now advertises `textDocument.semanticTokens`,
`textDocument.inlayHint`, `textDocument.codeLens` and `workspace.symbol`; the DAP/LSP code was also
touched to keep the capability list in one place (`crates/lsp/src/client.rs`).

### 2.2 Engine

- `crates/lsp/src/features.rs` (new): pure decoders — `decode_semantic_tokens`,
  `inlay_hints_from_value`, `workspace_symbols_from_value`, `code_lenses_from_value` — with the
  relative-encoding and UTF-8→UTF-16 length rules unit-tested without a server.
- `crates/lsp/src/registry.rs`: `LspConfig.disabled` (enable switch) + `enabled` accepted by
  `apply_settings`; `crates/lsp/src/pool.rs`: `reconfigure`, `invalidate_detection`, `ensure_any`,
  `ServerState::Disabled`; `crates/lsp/src/error.rs`: `ServerDisabled` (maps to the existing
  `lsp_server_not_found` code, never silently swallowed).
- `crates/engine/src/services.rs`: `LspService::{workspace_symbols, inlay_hints, semantic_tokens,
  config, set_config, import_config, detect}` plus `PersistedLspConfig` (atomic `<data>/lsp.json`)
  and the reapplied test-only fake-server override. `crates/engine/src/http/lsp.rs` + `http/mod.rs`:
  the seven handlers/routes.
- The fake server (`crates/lsp/src/bin/codedon-fake-lsp.rs`) answers `workspace/symbol`,
  `textDocument/inlayHint`, `textDocument/semanticTokens/full`, `textDocument/codeLens` and echoes
  the requested code-action range, all in either position encoding.

### 2.3 Command layer

Seven allowlisted thin proxies (`lsp_workspace_symbols`, `lsp_inlay_hints`,
`lsp_semantic_tokens`, `lsp_config`, `lsp_config_set`, `lsp_config_import`, `lsp_config_detect`);
the command registry, allowlist, capability file and `commands.json` agree (4/4 binding tests).

### 2.4 Editor UI

- **Workspace symbol picker** (`components/editor/WorkspaceSymbolPicker.tsx`): a labelled RAC
  dialog + `SearchField`; server-side query, ArrowDown into the result list, Enter opens the row at
  `path:line:column` through the controller. Truncation and outside-root refusals are shown.
- **Inlay hints** and **semantic tokens**: CodeMirror 6 state fields + decoration builders in
  `components/editor/lspExtensions.ts` (`buildInlayHintDecorations`,
  `buildSemanticTokenDecorations`, the two effects and `applyInlayHints`/`applySemanticTokens`).
  The Editor fetches both after the debounced `did_change`; hints are decorative widgets
  (`aria-hidden`), tokens are mark decorations over exact UTF-16 ranges. **Decision:** semantic
  tokens are an additive overlay on the Lezer grammar, not a replacement — the grammar still colours
  a document when a server has no tokens, and an overlay never changes the document text.
- **Code action menu at the selection** (`EditorLspBar.tsx`): the selection range is sent in the
  request; the offered actions open in the existing ARIA `ContextMenu` at the selection, and choosing
  one previews that index as an edit plan (Apply stays the existing preview→apply safety).
- **Language servers in Settings** (`components/settings/LspSection.tsx`): the server table (state,
  version, install hint, enabled switch, args/env names), a per-server `initializationOptions` JSON
  editor (local parse validation; the server's schema is passed through), Detect servers, and Import
  old configuration with the refused entries listed verbatim.

## 3. Deliberate limits (named, not hidden)

- **Code lens is engine-only.** The generic request table answers `codeLens` (a read-only list of
  ranges + command titles), but the UI does not paint them and the command is never executed:
  `workspace/executeCommand` is a separate, arbitrary-command surface that is out of this round's
  scope. The old engine's lens commands were its own; showing a dead lens would be a dead control.
- **Semantic tokens are full-request only** (no `semanticTokens/full/delta`, no range requests, no
  multiline/overlapping tokens); the client advertises exactly that. A server that only offers a
  range provider is not asked.
- **Inlay hints do not accept edits.** The server's `textEdits` are parsed away; accepting a hint
  (a source edit) would need the same preview/apply plan as rename and is not wired.
- **Config env values are stored but not echoed** by the config route (names only): an env value is
  frequently a credential, and the settings surface has no secret class yet.
- **Import accepts three old shapes** (documented in the type). A shape outside those three is
  `unknown_shape` rather than a guess; unknown server ids are `unknown_server` (a config row the UI
  cannot render is not silently persisted).
- **Workspace symbols choose a server from the active document's language**, falling back to the
  first enabled server. There is no per-language multi-server merge.
- **The overlays are T1-only** (the heavy compartment), like the rest of the LSP integration; a T2
  document gets no hints/tokens, which is the same rule as hover/completion.
- **No real rust-analyzer run in this round's gate** (the workspace symbols/semantic token shapes
  are protocol-level and exercised by the fake server in both encodings; the real-server matrix
  from step 8 is unchanged).

## 4. Tests and measured evidence

```text
[VERIFIED on this tree, Windows 11, Rust 1.99.0, Node 26.13.0, pnpm 12.9.1]

crates/lsp/src/features.rs unit tests                6 (relative decode, utf-8 length, malformed/
                                                        unknown legend, hints, workspace symbols,
                                                        code lenses)
cargo test -p codedon-lsp --test fake_matrix         13 passed (2 new: all four overlay methods in
                                                        utf-16 + utf-8, and the code-action range
                                                        echo)
cargo test -p codedond --test index_lsp              8 passed (3 new: overlays in both encodings,
                                                        config list/disable/re-enable, import three
                                                        shapes + detect)
cargo test -p codedon-api --test contract            8 passed, 1 ignored (bless) — revision 19,
                                                        496 goldens, 228 routes
cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml --test bindings
                                                     4 passed (registry = allowlist = capability)
pnpm vitest run src/lib/lsp/__tests__/model.test.ts  11 passed (new projections: symbol rows,
                                                        hints, tokens, code-action indices, config JSON)
pnpm test:browser -- .../editorView.browser.test.ts  22 passed (Chromium + WebKit; new: inlay-hint
                                                        widgets are aria-hidden/decorative, semantic
                                                        marks hit the exact UTF-16 ranges, zero-length
                                                        tokens are dropped, replacement clears marks)
pnpm exec playwright test e2e/b8.lsp-editor.spec.ts   12/12 Chromium + 12/12 WebKit (new: symbol
                                                        picker keyboard path, overlays paint, Settings
                                                        table/toggle/JSON/detect/import; axe 0 each)
pnpm exec playwright test e2e/b8.captures.spec.ts     2 new chromium captures:
                                                        docs/evidence/b8.3-b8.6/ide-lsp-symbols.png,
                                                        docs/evidence/b8.3-b8.6/ide-lsp-settings.png
```

Accessibility: the picker is a labelled RAC `Dialog` inside a focus trap, the result rows are real
buttons with `name — container (kind) at path:line:column` names, the Settings table has a caption
and labelled switches/textareas, and every new Playwright test runs `@axe-core/playwright`
(`wcag2a`/`wcag2aa`) asserting zero violations. The switch keyboard path is Space on the focused
switch (the decorative track has `pointer-events:none`).

## 5. Files

- lsp crate: `src/{features.rs (new),client.rs,error.rs,lib.rs,pool.rs,registry.rs}`,
  `src/bin/codedon-fake-lsp.rs`, `tests/fake_matrix.rs`
- api/contract: `src/lsp.rs`, `src/{lib.rs,bindings.rs,routes.rs}`,
  `tests/support/fixtures.rs` (17 LSP goldens), `contract/v1/*` (revision 19, combined bless)
- engine: `src/services.rs`, `src/http/{lsp.rs,mod.rs}`, `tests/index_lsp.rs`
- shell: `src-tauri/src/commands/{index_lsp.rs,mod.rs,allowlist.rs}`,
  `src-tauri/capabilities/main.json`, `src-tauri/tests/bindings.rs`
- UI: `src/lib/lsp/{model.ts,__tests__/model.test.ts}`,
  `src/components/editor/{lspExtensions.ts,EditorLspBar.tsx,WorkspaceSymbolPicker.tsx}`,
  `src/lib/editor/extensions.ts`, `src/components/Editor.tsx`,
  `src/components/settings/{SettingsView.tsx,LspSection.tsx}`, `src/lib/model/settings.ts`,
  `src/components/shell.css`, generated `src/lib/api/generated/{Lsp*,commands.json}`
- e2e: `e2e/{bridge.ts,b8.lsp-editor.spec.ts,b8.captures.spec.ts}`
- captures: `docs/evidence/b8.3-b8.6/ide-lsp-symbols.png`, `ide-lsp-settings.png`

## 6. Remaining (still open after this round)

1. **Code lens UI + command execution** — needs a `workspace/executeCommand` decision (arbitrary
   server commands; the preview/apply boundary does not cover them).
2. **Semantic-token deltas/range requests** and a per-language token-colour map wider than the
   current 16 classes.
3. **Inlay-hint acceptance** (server `textEdits` through the edit-plan gate).
4. **Workspace-scoped LSP config** — the config layer is engine-wide today; research §4.4 layers it
   per workspace (`<workspace>/.codedon/workspace.json`).
5. **Signature-help UI** (the engine verb exists; only the editor surface is missing).
6. **Pull diagnostics** (`textDocument/diagnostic`) for pull-only servers.

None of these is required by the old route list this round closes; each is a named follow-up rather
than a hidden cap.

**Follow-up:** round B8.5c closes items 1 (code lens UI + `workspace/executeCommand`), 4
(workspace-scoped config), 5 (signature-help UI) and 6 (pull diagnostics) — see
[`gaps-lsp-remaining.md`](gaps-lsp-remaining.md). Items 2 (semantic-token deltas/range) and 3
(inlay-hint acceptance) remain there too.
