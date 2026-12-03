# Gap record — LSP polish (schema-revision-26 batch)

*Closes the five follow-ups named in [`gaps-lsp-remaining.md`](gaps-lsp-remaining.md) §6, items 1–5:
semantic-token deltas/range, inlay-hint acceptance, client-side lens commands, the configuration
watcher, and server-specific signature triggers + per-language command execution. Item 6 of that
section (a real rust-analyzer run) and the wider token-colour map stay open and are named again in
§5.*

**Contract:** **no route, wire type, `VERSION`, golden or `SCHEMA_REVISION` change in this round.**
The LSP surface stays at the schema revision the batch started from (revision 25 until the combined
DAP+LSP bless moves it to 26); every new behaviour rides an existing route:

| behaviour | existing route |
| --- | --- |
| semantic-token delta/range | `POST /v1/lsp/semantic_tokens` (the request/response shapes are unchanged) |
| inlay-hint acceptance | `POST /v1/lsp/edit/preview` with the new `action` value `inlay_hint` (`action` was already a `String`), then the ordinary `POST /v1/lsp/edit/apply` |
| client-side lens commands | UI only — the engine still returns the lens read-only (`refused:"client_command"`) |
| configuration watch | no route: a background task watches the same two files the config routes read/write |
| signature trigger characters | `POST /v1/lsp/request` with `method:"signatureTriggers"` (a capability probe, not a document verb) |
| per-language `workspace/executeCommand` | `POST /v1/lsp/execute_command` (the server is chosen from the arguments' document) |

---

## 1. Semantic-token deltas and range requests

**Advertised** (`crates/lsp/src/client.rs`): the client capabilities now say
`semanticTokens.requests = { range: true, full: { delta: true } }` (previously `range:false`,
`full:true`). A server that supports deltas or range can therefore use them.

**Decoded** (`crates/lsp/src/features.rs`):

- `semantic_token_reply_from_value` distinguishes a full answer (`data` + optional `resultId`), the
  partial `data`-only shape and a delta answer (`edits` + optional `resultId`).
- `apply_semantic_token_edits` splices an LSP `SemanticTokensDelta` into the previous flat
  five-`u32`-per-token array, in order, with the edit offsets validated against the data array
  (out-of-range or non-multiple-of-five results are typed errors, never clamped).
- `encode_semantic_tokens` / `decode_semantic_token_data(_with_legend)` are the round-trip helpers;
  the final decode still goes through the one position-conversion closure, so a `utf-8` server's
  columns are translated to UTF-16 exactly as before.

**Consumed** (`crates/engine/src/services.rs`): `LspService` keeps a per-document cache of
`{ result_id, data, language }`.

1. When the server advertises deltas and the cache has a `resultId`, the engine sends
   `textDocument/semanticTokens/full/delta` with `previousResultId`.
2. A delta answer is spliced into the cached data; a full answer (the server's own documented
   fallback) replaces it.
3. Any failure — a stale `resultId` is LSP `ContentModified` — drops the cache and re-requests `full`.
   A malformed splice is also a typed error that falls back to `full`, so a bad cache can never paint
   stale colours.
4. A **range-only** server (`full:false`, `range:true`) is asked for
   `textDocument/semanticTokens/range` over the whole document. The engine computes the range in
   UTF-16 and `request_document` translates it for a `utf-8` server.
5. The wire response is still the decoded token list + `truncated`; the delta is an engine-internal
   optimisation, which is why the contract does not move.

The cache is dropped on `did_close`, on every server restart (config write, watcher reload, explicit
restart), on shutdown and when a disabled server is stopped; a restarted process's `resultId` is
never trusted.

## 2. Inlay-hint acceptance

The hint widgets remain **display-only** (`aria-hidden`, no click handler). Acceptance is an
explicit command:

- The editor's LSP bar gains **Accept inlay hint** (visible label; the native button name is the
  accessible name, so there is no label-in-name mismatch). It finds the hint under (or nearest to)
  the cursor from the last painted hint set and posts
  `lsp_edit_preview { action:"inlay_hint", path, position }`.
- The engine re-requests `textDocument/inlayHint` at that position (a hint the server no longer
  offers is never accepted from a stale UI), then:
  - a hint with non-empty `textEdits` becomes a `WorkspaceEdit` and goes through
    [`EditPlans::preview`](../crates/lsp/src/edit.rs) — root confinement, per-file `base_sha256`,
    VCS/secret refusals — exactly like rename/format/code-action;
  - a hint with no edits is `403 lsp_edit_target_refused` with reason `inlay_hint_without_edit`
    (“display-only”);
  - no hint at the position is the same code with reason `no_inlay_hint`.
- The preview is rendered by the shared LSP result panel and only `Apply plan` (the explicit
  confirmation) calls `edit/apply`, which re-checks every digest. Nothing is written before it.

## 3. Client-side lens commands → in-app navigation

The engine still refuses a command outside `executeCommandProvider.commands` with
`refused:"client_command"`; that is an honest protocol fact. What changes is the UI: a **closed set**
of known VS Code editor commands is mapped to navigation in `apps/codedon/src/lib/lsp/model.ts`
(`clientLensCommand`):

- `editor.action.showReferences` and any `*.showReferences` (rust-analyzer, typescript, …):
  arguments `[uri, position, locations[]]` → the location list;
- `editor.action.goToLocations` / `editor.action.peekLocations` (and `*.goToLocations`);
- `editor.action.goToLocation` / `*.goToLocation`: `[uri, position]` → one location.

One location opens directly through `openFileAt` (same path as a Problems hit); several open a
labelled `role="dialog"` list of `path:line:column` buttons that navigate. Locations outside the
workspace root are reported, never opened. **Everything else** — an id outside the closed set, a
known command with unparseable arguments, or a non-executable command with no mapping — keeps the
read-only text with the engine's typed reason; no dead button is rendered.

## 4. Configuration watcher (debounced)

`LspService::spawn_config_watcher` starts a task at engine construction (it holds a `Weak`, so a
dropped service stops the watch):

- samples `<data>/lsp.json` and every known workspace's `.codedon/lsp.json` every **200 ms**,
  fingerprinting the bytes (FNV-1a; absent = 0);
- a changed sample is held until the same state has been stable for **250 ms** (`ConfigWatchDebounce`,
  a pure state machine with its own unit test) — a truncate+write or several quick settings changes
  cause one reload, not one per write;
- on settle it compares the **parsed** layer with what the service holds. The user layer is reloaded
  and applied to every workspace; a workspace layer is replaced in the cache. Changed layers rebuild
  the pool configuration, restart the running servers (skipping ones the new config disables) and
  stop newly disabled ones. `restart_running` clears the semantic-token cache.
- An engine-written file is already reflected in memory before it hits disk, so the watcher observes
  the change and decides there is nothing to do: the existing settings-write path still restarts a
  server exactly once.

## 5. Server-specific signature triggers and per-language commands

**Triggers** (`POST /v1/lsp/request {method:"signatureTriggers"}`): the engine returns
`{supported, triggerCharacters}` from the connected server's `signatureHelpProvider`. The editor asks
for it once per document after `did_open` (failures are silent), stores it, and the signature
extension reads the list on every keystroke — a probe that resolves after the view is created still
takes effect without a rebuild. When the server declared no list the client uses `(`/`,`; the explicit
`Ctrl+Shift+Space` request always works.

**Per-language `workspace/executeCommand`:** the request has no document, but its arguments usually
name one. The engine scans the argument JSON for the first `file://` URI under the workspace root,
maps it to the index language and asks that language's server (`ensure_for_language`); no URI keeps
the previous first-enabled-server fallback (`ensure_any`). This is a selection heuristic, not a
protocol fact — recorded as such below.

## 6. Deliberate limits (named, not hidden)

- **The delta cache is in memory and process-local.** A restart re-requests `full`; nothing is
  persisted. A server that supports deltas but always answers the delta request with a full set still
  works (that is the fallback), it just gains nothing.
- **Range is used only for the whole document.** There is no viewport-scoped overlay request: the
  engine's route is document-scoped, so a range-only server is asked for the document as one range.
  A visible-range refresh would need a new request field — a contract change, out of scope here.
- **The token palette is unchanged.** Token types still map to the existing `cd-sem-tok-*` classes;
  the wider colour map named alongside deltas in the previous record remains open.
- **Inlay hints are accepted only when the server repeats them at the exact position** the UI asked
  about (or the nearest painted hint). A hint that has meanwhile changed or disappeared is refused,
  never applied from stale text.
- **Client-command mapping is a closed list.** A future editor command can be added, but an unknown
  id is refused as text rather than guessed into a navigation. Commands that would edit (`apply`,
  `rename`, `run`, …) are never mapped.
- **Client-command arguments are the command's own schema.** The parser understands the
  `uri`/`position`/`locations` shapes that the known commands use; a known id with an unknown shape
  navigates nowhere and says so.
- **The watcher is polling, not `notify`-based.** 200 ms latency and a byte read per known file per
  tick; bounded by the number of known workspaces, and `.codedon`/file symlinks are still refused by
  the existing containment rules (the fingerprint read is only used to decide *whether* to call the
  checked loader).
- **A malformed externally-edited user layer** is ignored exactly like a malformed startup layer
  (`PersistedLspConfig::load` warns and returns defaults); the watcher then applies those defaults,
  because the file is the source of truth. The workspace layer reports its parse error through
  `LspWorkspaceConfigView.error`.
- **`signatureTriggers` is an engine-level probe value**, not an LSP method: it is documented here and
  in the engine request vocabulary, and it never reaches the server. It exists because adding a
  capability field to `LspRequestResponse` would have been a contract change.
- **The per-language command selection is an argument heuristic.** A command whose arguments name no
  document runs on the first enabled server, as before; a server that does not advertise the command
  still refuses it with the typed capability error.

## 7. Tests and measured evidence

```text
[VERIFIED on this tree, Windows 11, Rust 1.99.0, Node 26.13.0, pnpm 12.9.1]

cargo test -p codedon-lsp --offline
  42 unit tests (new: delta splice/insert/delete/two-edit/out-of-range/ragged, full-vs-delta reply,
                  inlay-edit lookup, capability advertisement)
  20 fake-matrix tests over the real wire (new: full→delta apply + stale ContentModified + range-only
                  server; server-declared `;,<` triggers; inlay textEdits found at the hint position)
cargo test -p codedond --test index_lsp --offline      18 passed (new: semantic delta apply + stale
                  fallback + range-only, hint preview/apply/display-only refusal, workspace external
                  edit restart, user external edit disable+stop, trigger probe for two server lists,
                  two-server per-language executeCommand routing)
cargo test -p codedond --lib services::                4 passed; the whole engine lib suite is
                                                       140 passed, 1 ignored (new: the 200/250 ms
                                                       debounce state machine — baseline, change,
                                                       second write resets, one fire, later edit fires)
pnpm vitest run src/lib/lsp/__tests__/model.test.ts    19 passed (new: client-command mapping for
                  showReferences/goToLocation, unknown id null, trigger parse/fallback)
pnpm test:browser -- src/lib/editor/__tests__/editorView.browser.test.ts
                                                       17 × Chromium+WebKit = 34 passed (new: known
                  client lens is a navigable button while an unknown one stays read-only text; a
                  server-declared trigger fires and the client fallback does not); the whole
                  browser-mode suite is 60 passed across its 4 files
pnpm exec playwright test e2e/gaps.lsp-polish.spec.ts  4 × Chromium+WebKit = 8 passed, axe 0 each
                  (client lens → location dialog → tab; hint accepted through preview+apply; display-
                  only hint refused with no Apply; signatureTriggers probe + `(` popup)
pnpm exec playwright test e2e/{gaps.lsp-remaining,b8.lsp-editor,gaps.lsp-polish}.spec.ts
                                                       42 passed, 2 skipped (the two Chromium-only
                  captures in WebKit) — the two older LSP journeys stay green with the new lens row
                  and the server-trigger path.
```

The full `pnpm test` (Vitest) run on the settled shared tree is **505 passed, 0 failed**. (An earlier
sample caught the sibling DAP half's command-wrapper drift — `dap_inline_values` — while that half
was still landing; it is green after the wrapper landed.) The full Playwright suite caught one real
axe `label-content-name-mismatch` on this round's inlay-hint button; it was fixed by using the
visible text **Accept inlay hint** as the native button name (no `aria-label` overriding it), and
`e2e/editor.spec.ts` axe is green in both browsers.

Repository gates for this round are listed in §9; the cross-cutting UI/engine suites are run as part
of the batch (the sibling DAP half and this LSP half share the tree).

## 8. Files

- lsp crate: `src/{client.rs,features.rs,lib.rs}`, `src/bin/codedon-fake-lsp.rs`,
  `tests/fake_matrix.rs`
- engine: `src/services.rs`, `tests/index_lsp.rs`
- UI: `src/lib/lsp/{model.ts,__tests__/model.test.ts}`,
  `src/components/editor/{lspExtensions.ts,EditorLspBar.tsx}`, `src/components/Editor.tsx`,
  `src/lib/editor/{extensions.ts,__tests__/editorView.browser.test.ts}`
- e2e: `e2e/{bridge.ts,gaps.lsp-polish.spec.ts}`
- docs: this file, [`PARITY-GAPS.md`](PARITY-GAPS.md)

## 9. Remaining (after this round)

1. **A real rust-analyzer/typescript-language-server run** of the new surfaces — **closed by the
   real-server round** ([`gaps-real-lsp.md`](gaps-real-lsp.md)): rust-analyzer 1.99.0 and
   typescript-language-server 6.1.0 drive the crate-level surfaces and every engine LSP route
   (semantic full/delta/range, inlay hints + acceptance lookup, pull diagnostics with `resultId`,
   signature triggers, per-language `executeCommand`, restart and config-watch re-opening). That run
   found and fixed six real incompatibilities (probe argv, the required semantic-token capability
   arrays, Windows URI drive-letter/`%3A` shapes, the collapsed inlay-hint range, `ContentModified`
   retry, and restarted-server document bookkeeping); see that record §5. Real code-lens `resolve`
   and rust-analyzer `executeCommand` remain fake-matrix coverage because RA 1.99 advertises neither
   under the client's `null` `workspace/configuration` answers (named in the same record §7).
2. **A viewport-scoped semantic-token range request** (needs an additive request field — this round
   deliberately did not touch the contract).
3. **The wider semantic-token colour map** (the previous record's item 1 second half).
4. **`workspace/executeCommand` without a document argument** remains first-enabled-server; a
   per-language request would need an additive `language`/`path` field.
5. **Config watch is polling**; a platform `notify` backend would remove the latency if it ever
   matters. Registry changes inside an already-open workspace (new server installed) still need the
   Detect action.

### Repository gates run for this round

```text
cargo fmt --all --check                              PASS
cargo clippy --workspace --all-targets --offline -- -D warnings
                                                     PASS
cargo test -p codedon-lsp --offline                  PASS (42 unit + 20 fake-matrix; real_servers 1
                                                     ignored by design)
cargo test -p codedond --test index_lsp --offline    PASS (18)
cargo test -p codedond --lib --offline               PASS (140 passed, 1 ignored)
cargo deny check                                     PASS (advisories/bans/licenses/sources ok)
python tools/check_dag.py                            PASS (19 crates, every edge downward)
python tools/gen_third_party.py --check              PASS (THIRD_PARTY.md matches Cargo.lock+tree)
pwsh tools/check-licence-gate.ps1                    PASS (AGPL fixture rejected, exit 4)
pnpm typecheck / lint / fmt:check                    PASS (settled shared tree)
pnpm third-party:web:check / licenses:check          PASS
pnpm test                                            PASS (505 passed, 45 files)
pnpm test:browser                                    PASS (60 passed)
playwright e2e/{gaps.lsp-polish,gaps.lsp-remaining,b8.lsp-editor}.spec.ts
                                                     42 passed, 2 skipped (Chromium-only captures),
                                                     axe 0
```

`cargo test --workspace` and `cargo test -p codedon-api --test contract` are deliberately **not**
recorded green here: the shared tree's combined revision-26 bless (the sibling DAP half's new
routes/types) is the batch owner's step, and the contract gate is expected to be red until it runs.
This LSP half changes no contract file; the root's final batch run is the authority.
