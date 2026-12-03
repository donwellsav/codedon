# Gap record — LSP remaining (round B8.5c)

*Closes the six follow-ups named in [`gaps-lsp.md`](gaps-lsp.md) §6 (except the two still listed at the
end of this file): code lens UI + `workspace/executeCommand`, signature-help UI, pull diagnostics and
per-workspace LSP configuration. Governing records: the step-8 research
([`research/step-8-index-lsp-dap.md`](research/step-8-index-lsp-dap.md) §4.4/§4.5) and the B8.5
evidence ([`gaps-lsp.md`](gaps-lsp.md)).

**Contract:** schema revision **23**
(`schema_digest=fnv1a128:b1b4dd84417a8b091030cc3efd036c82`, **252 route templates**, **546 golden
cases**). This file owns the LSP portion: **3 new route templates**, **10 new wire types**, the
additive `scope`/`workspace` fields on the configuration types and one new error code.

---

## 1. What was still open (gaps-lsp.md §6, verbatim)

> 1. **Code lens UI + command execution** — needs a `workspace/executeCommand` decision (arbitrary
>    server commands; the preview/apply boundary does not cover them).
> 2. **Semantic-token deltas/range requests** …
> 3. **Inlay-hint acceptance** …
> 4. **Workspace-scoped LSP config** — the config layer is engine-wide today …
> 5. **Signature-help UI** (the engine verb exists; only the editor surface is missing).
> 6. **Pull diagnostics** (`textDocument/diagnostic`) for pull-only servers.

Items 1, 4, 5 and 6 land here; 2 and 3 stay named (they are separate edit-safety/encoding work).

## 2. What landed

### 2.1 Code lenses (`POST /v1/lsp/code_lenses`)

`LspCodeLensesRequest{workspace, path, version?, text?}` →
`LspCodeLensesResponse{lenses, truncated, resolved}`.

- The engine asks `textDocument/codeLens` through the ordinary document request path (positions are
  UTF-16 on the wire in both negotiated encodings; the `utf-8` translation happens once in
  `LspClient::request_document`).
- **Resolve:** only when the server advertises `codeLensProvider.resolveProvider`, every command-less
  lens is sent back through `codeLens/resolve` **with the server-encoded range** and its opaque
  `data`. A failed resolve is `refused:"resolve_failed"`; a lens that still has no command is
  `refused:"unresolved"`. `resolved:true` in the response means a resolve round actually ran.
- **Executable or read-only, never fake:** a resolved command is executable only when the server's
  `executeCommandProvider.commands` names that exact id. Any other id (a client-side command such as
  `editor.action.showReferences`) keeps its title as read-only text with `refused:"client_command"`;
  the UI renders a `<span aria-disabled="true">`, not a button.
- **Mutating classification** is a fail-safe policy in `crates/lsp/src/features.rs`
  (`command_is_mutating`): commands with a known read-only marker (`showReferences`, `openDocs`,
  `goTo`, `peek`, `reveal`, `preview`, …) are read-only; a mutation marker at a command-segment
  start (`apply`, `rename`, `format`, `fix`, `run`, `debug`, …) is mutating; **anything unknown is
  mutating**. Servers do not classify their own commands, so the engine does not pretend they do.
- **UI:** a CodeMirror 6 block widget above the lens range. Executable lenses are real
  `<button>` elements (tab focus, Enter/Space, `aria-label` carrying the mutating note); read-only
  lenses are text with the reason in `title`. The editor never dispatches a document change from a
  lens.
- **Confirmation + edit safety:** a mutating lens opens a labelled `role="alertdialog"` ("Run a
  mutating command?"); confirming sends `confirm:"run"`. A result that carries a `WorkspaceEdit`
  is returned as an `LspEditPlanView` preview and the editor shows "Apply edit plan" — the command
  itself never writes a file.

### 2.2 Command execution (`POST /v1/lsp/execute_command`)

`LspExecuteCommandRequest{workspace, command, arguments?, confirm?}` →
`LspExecuteCommandResponse{command, mutating, result, plan?}`.

- A command id the server does not advertise is `lsp_capability_missing` (422) before any hop.
- A mutating command without `confirm:"run"` is `lsp_confirmation_required` (403) — the engine
  enforces the confirmation the UI asked for; a caller cannot skip it.
- A `WorkspaceEdit` result is parsed and previewed through the existing single-use edit plan (root
  confinement, per-file `base_sha256`, VCS/secret refusals); `plan` is `None` for any other result.
- The command runs against the first enabled server in the workspace pool (`ensure_any`): the
  request carries no document path because `workspace/executeCommand` is workspace-scoped in LSP.

### 2.3 Signature help (CM6 over the existing generic verb)

The engine verb (`method:"signature"` → `textDocument/signatureHelp`) already existed; this round
adds the decoder (`signature_help_from_value` in `crates/lsp/src/features.rs`: overloads,
documentation, parameter labels as strings or `[start,end]` UTF-16 ranges sliced against the
signature label, active signature/parameter) and the editor surface:

- triggers after typing `(` or `,`, on any further typing while the popup is open, and on
  `Ctrl+Shift+Space`; requests are debounced (120 ms) per view;
- the popup (`role="status"`, `aria-live="polite"`, `aria-label="Signature help"`) shows the active
  overload, **every** overload label, every parameter, and marks the active parameter with
  `aria-current="true"`;
- keyboard: `Alt+ArrowDown`/`Alt+ArrowUp` cycle overloads (announced through the rebuilt panel),
  `Escape` closes. The keymap is `Prec.high`, because the base editor's `Escape` (tab-focus mode)
  runs first otherwise;
- a signature request that fails or returns nothing clears the popup; it is never an editor error.

### 2.4 Pull diagnostics (`POST /v1/lsp/diagnostics`)

`LspPullDiagnosticsRequest{workspace, path, version?, text?, previous_result_id?}` →
`LspPullDiagnosticsResponse{supported, document_version, result_id, diagnostics, truncated,
unchanged}`.

- A server that does not advertise `diagnosticProvider` answers `supported:false` with no error:
  that is the documented **fallback to push**, and the UI keeps the `publishDiagnostics` stream.
- A `kind:"full"` report is projected to `LspPullDiagnosticView` rows (UTF-16 ranges, severity,
  source, code, message); `kind:"unchanged"` answers `unchanged:true` and the UI keeps its previous
  set. A malformed report is a typed JSON-RPC-shaped failure, never an empty "all fixed" success
  (that would clear real diagnostics).
- **Merging:** the editor keeps push and pull sets separately in shell state and renders
  `mergeDiagnosticSets` (pull first, exact-identity dedupe by range/source/code/message, stale if
  either side is stale). The Problems panel merges per document the same way, so one problem is
  shown once and a pull-only server paints rows through the same gutter/Problems path as a push
  server.
- **Document state version:** the request carries the editor's version; the response carries the
  version the report was computed for and the `resultId` for the next pull. A response whose
  version is older than the editor's current version is kept but marked stale (never painted over
  newer text), the same rule the push stream already used.
- The last `resultId` per document is intentionally in-memory (module map): a restart re-pulls a
  full report rather than trusting an id it cannot verify.

### 2.5 Per-workspace configuration

- `LspConfigUpdateRequest.scope` and `LspConfigImportRequest.scope` accept `user` (default,
  `<data>/lsp.json`) or `workspace` (`<root>/.codedon/lsp.json`). Any other value is
  `invalid_request`: an unknown scope is refused, never guessed.
- `LspConfigResponse.workspace` reports `{path, present, error}` for the workspace layer; `source`
  per server row is `workspace` / `user` / `registry` (workspace wins, then user).
- **Layering is field-by-field:** a workspace row with only `initializationOptions` does not clear
  the user layer's `path`/`args`/`env`, and an absent `enabled` inherits the lower layer's switch.
- Writes go directly to `<root>/.codedon/lsp.json` (the core filesystem boundary deliberately
  refuses `.codedon`, which is engine-owned state): the engine canonicalises the root, refuses a
  symlinked `.codedon`/file, and writes temp→rename; other keys in the file are preserved. Note the
  path deviation: the step-8 research sketched `<workspace>/.codedon/workspace.json`, but that file
  is the core **workspace identity marker** in this tree, so the layer lives beside it as
  `.codedon/lsp.json`.
- **Restart on change:** after a config write the engine reconfigures the pool *and restarts every
  running server in that workspace*, because a reconfigure alone would leave the old argv/env in the
  live process. A user-layer change restarts the workspace's running servers too (the user layer
  applies to all workspaces; the current write still returns that workspace's view).
- **Import from old config:** the three old shapes are accepted exactly as before, now into either
  layer; unknown ids are reported per-entry and a good entry is never lost because a later one is
  bad.
- **UI (Settings → Language servers):** a "Write to: User settings / This workspace" layer switch,
  the workspace-layer path/presence/parse-error line, the row's `workspace` chip, and the same
  table/toggle/JSON/Detect/Import flow (every write/import carries the selected scope).

### 2.6 Wire, errors and commands

- Three new route templates (249 → **252**): `POST /v1/lsp/code_lenses`,
  `POST /v1/lsp/execute_command`, `POST /v1/lsp/diagnostics`.
- Ten new golden-pinned types (536 → **546**): `LspCodeLensesRequest`, `LspCodeLensCommandView`,
  `LspCodeLensView`, `LspCodeLensesResponse`, `LspExecuteCommandRequest`,
  `LspExecuteCommandResponse`, `LspPullDiagnosticsRequest`, `LspPullDiagnosticView`,
  `LspPullDiagnosticsResponse`, `LspWorkspaceConfigView`. `LspConfigUpdateRequest`,
  `LspConfigImportRequest` and `LspConfigResponse` gained their additive fields.
- `ErrorCode` gains `lsp_confirmation_required` (403), so `ErrorCodeVocabulary` changes.
- Shell commands (allowlist + capability + generated `commands.json` + typed client):
  `lsp_code_lenses`, `lsp_execute_command`, `lsp_pull_diagnostics`.
- The fake LSP server gained `codeLens/resolve`, `workspace/executeCommand` (read-only echo, a
  mutating command returning a `WorkspaceEdit`, and unknown ids), `textDocument/diagnostic`
  (full → unchanged by `resultId`) and flags to omit each capability
  (`--no-code-lens-resolve`, `--no-execute-command`, `--no-pull-diagnostics`).

## 3. Deliberate limits (named, not hidden)

- **Resolve is one sequential hop per unresolved lens.** A lens that resolves into another
  command-less lens is refused `unresolved` (no second round); the response's `resolved` flag says
  a round ran, not that every lens acquired a command.
- **Client-side commands are read-only.** `editor.action.showReferences` and friends cannot be run
  through LSP at all; the engine refuses them instead of pretending. A future round could map the
  known editor commands to navigation actions, but that is new product behaviour, not a fix.
- **The mutating classification is a marker policy, not a server fact.** It is fail-safe (unknown →
  confirm), and a confirmed unknown command can still be wrong; the command result is previewed
  before any edit is applied, so no write is silent.
- **`workspace/executeCommand` targets the first enabled server.** There is no per-language server
  selection in the request (LSP itself has no document in this call); executing a lens command on
  the wrong language server is possible if a workspace runs more than one. Code lenses themselves
  are requested from the document's language server.
- **Signature help trigger characters are ours** (`(`, `,`, `Ctrl+Shift+Space`). The server's
  `signatureHelpProvider.triggerCharacters` are not read yet; a server with unusual triggers still
  answers the manual and same-line typing path.
- **Pull diagnostics is document-scope full only.** No workspace diagnostics, no
  `relatedDocuments`, no `@`-partial results; the pull result id map is not persisted across an app
  restart.
- **The workspace layer is loaded on first use and on writes.** An external edit to
  `.codedon/lsp.json` while the engine runs is not watched; the next config read/write or engine
  start picks it up. The response exposes the layer's file state so the UI is not guessing.
- **Env values stay out of the config echo** (names only) and the workspace file is plain JSON; the
  user layer and the workspace layer share that rule.
- **No semantic-token deltas/range and no inlay-hint acceptance** — untouched from the previous
  round (items 2 and 3 of gaps-lsp.md §6).

## 4. Tests and measured evidence

```text
[VERIFIED on this tree, Windows 11, Rust 1.99.0, Node 26.13.0, pnpm 12.9.1]

crates/lsp unit tests (features + client)           39 passed (new: lens args/data/resolve params,
                                                        signature overloads + parameter ranges,
                                                        pull full/unchanged/malformed, command policy)
cargo test -p codedon-lsp --test fake_matrix         17 passed (new: codeLens resolve + advertised
                                                        commands + executeCommand edit; signature
                                                        help; pull full→unchanged + unsupported
                                                        fallback; both position encodings)
cargo test -p codedond --test index_lsp              12 passed (new: code_lenses resolve/executable/
                                                        mutating/refused, executeCommand confirm
                                                        matrix + preview-not-apply + unadvertised,
                                                        pull supported/unchanged/fallback, workspace
                                                        layer round-trip + restart + import + scope
                                                        refusal)
cargo test -p codedon-api --test contract            8 passed, 1 ignored (bless) — revision 23,
                                                        546 goldens, 252 routes
pnpm vitest run src/lib/lsp/__tests__/model.test.ts  16 passed (lens rows, signature view, pull rows,
                                                        merge dedupe/stale, workspace status/source)
pnpm test:browser -- .../editorView.browser.test.ts  15 tests × Chromium+WebKit, 30 passed (new: real
                                                        lens buttons + read-only refusal, signature
                                                        panel active parameter, tooltip show/clear)
pnpm exec playwright test e2e/gaps.lsp-remaining.spec.ts
                                                     10 passed, 2 skipped (captures are Chromium-only);
                                                     both Chromium+WebKit; axe 0 each
pnpm exec playwright test e2e/b8.lsp-editor.spec.ts  12/12 both browsers (updated settings flow still
                                                        green: the new `scope` field is additive)
```

Accessibility: lens buttons get focus and Enter/Space through the native button semantics; read-only
lenses are `aria-disabled` text (not focusable fake controls); the signature popup is a polite live
region with the active parameter `aria-current`, and its shortcuts are documented in the Playwright
test; the confirmation/preview dialogs are labelled `alertdialog`/`dialog` with real buttons. Every
new Playwright test runs `@axe-core/playwright` (`wcag2a`/`wcag2aa`) with zero violations.

Committed captures: [`docs/evidence/gaps-lsp-remaining/ide-lsp-code-lens.png`](evidence/gaps-lsp-remaining/ide-lsp-code-lens.png)
(the lens row and the mutating-command confirmation dialog) and
[`ide-lsp-signature-help.png`](evidence/gaps-lsp-remaining/ide-lsp-signature-help.png) (two overloads,
active parameter), each with its `.aria.txt` snapshot.

## 5. Files

- lsp crate: `src/{features.rs,client.rs,error.rs,lib.rs}`, `src/bin/codedon-fake-lsp.rs`,
  `tests/fake_matrix.rs`
- api/contract: `src/{lsp.rs,error.rs,routes.rs,bindings.rs}`,
  `tests/support/fixtures.rs`, `contract/v1/*` (revision 23, 546 goldens), `contract/v1/CHANGELOG.md`
- engine: `src/services.rs`, `src/http/{lsp.rs,mod.rs}`, `tests/index_lsp.rs`
- shell: `src-tauri/src/commands/{index_lsp.rs,mod.rs,allowlist.rs}`,
  `src-tauri/capabilities/main.json`, `src-tauri/tests/bindings.rs`
- UI: `src/lib/lsp/{model.ts,__tests__/model.test.ts}`,
  `src/components/editor/{lspExtensions.ts,Editor.tsx}`, `src/lib/editor/extensions.ts`,
  `src/components/b3/ProblemsView.tsx`, `src/components/settings/LspSection.tsx`,
  `src/lib/model/shellReducer.ts`, `src/components/shell.css`, generated
  `src/lib/api/generated/{Lsp*,commands.json}` and `src/lib/api/commands.ts`
- e2e: `e2e/{bridge.ts,gaps.lsp-remaining.spec.ts,b8Helpers.ts}`
- captures: `docs/evidence/gaps-lsp-remaining/ide-lsp-{code-lens,signature-help}.{png,aria.txt}`

## 6. Remaining (still open after this round)

1. **Semantic-token deltas/range requests** and a token-colour map wider than the current classes.
2. **Inlay-hint acceptance** (server `textEdits` through the edit-plan gate).
3. **Client-side lens commands** (a known-editor-command → navigation mapping) rather than refusing
   them read-only.
4. **Watching `.codedon/lsp.json`** so an external edit applies without a config read/write.
5. **Server-specific signature trigger characters** and multi-server per-language execution for
   `workspace/executeCommand`.
6. **A real rust-analyzer run** of the new surfaces; the protocol shapes are exercised by the fake
   server in both encodings, which is the same boundary step 8 accepted. **Closed by the real-server
   round** ([`gaps-real-lsp.md`](gaps-real-lsp.md)): rust-analyzer 1.99.0 and
   typescript-language-server 6.1.0 now run the crate surfaces and every engine LSP route, which
   found six real incompatibilities (see that record §5).

### Repository gates run for this round

```text
cargo fmt --all --check                              PASS
cargo clippy --workspace --all-targets --offline -D warnings
                                                     PASS (after fixing two lints)
cargo test -p codedon-lsp --offline                  39 unit + 17 fake-matrix PASS
cargo test -p codedond --test index_lsp --offline    12 PASS
cargo test -p codedon-api --test contract --offline  8 PASS, 1 ignored (bless)
cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml
      --test bindings --features custom-protocol     4 PASS (registry = allowlist = capability;
                                                     commands.json current)
cargo deny check                                     PASS (advisories/bans/licenses/sources ok)
python tools/check_dag.py                            PASS (19 crates, every edge downward)
python tools/gen_third_party.py --check              PASS (THIRD_PARTY.md matches Cargo.lock+tree)
pwsh tools/check-licence-gate.ps1                    PASS (AGPL fixture rejected, exit 4)
pnpm typecheck / lint / fmt:check                    PASS
pnpm third-party:web:check / licenses:check          PASS
pnpm test                                            464 PASS (41 files)
pnpm test:browser                                    30 PASS (15 × Chromium+WebKit)
playwright e2e/gaps.lsp-remaining.spec.ts             10 passed, 2 skipped (capture-only in WebKit)
playwright e2e/b8.lsp-editor.spec.ts                  24 passed (both browsers)
```

`cargo test --workspace --offline` (attempted with `-j 2` while other branches were still in the
shared tree): **PASS**, all suites green. The first two attempts exposed two real follow-ons that are
fixed here: `crates/api/tests/support/fixtures.rs` built a nested `Value` object whose key order
depended on serde_json's `preserve_order` feature unification (now canonical order), and two HEAD
tests hardcoded the old revision/route count (`crates/engine/tests/{core,agents_workflow}.rs`, now 23
and 252).
