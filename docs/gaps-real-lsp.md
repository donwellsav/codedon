# Gap record — real LSP servers (round B8.5d / real-server run)

*Closes the follow-up named in [`gaps-lsp-polish.md`](gaps-lsp-polish.md) §9 item 1 and
[`gaps-lsp-remaining.md`](gaps-lsp-remaining.md) §6 item 6: the new LSP surfaces had only ever been
exercised against the first-party fake server. This round installs real, permissively licensed
language servers, drives every surface through the **real `codedon-lsp` client and the real
`codedond` engine**, and fixes the incompatibilities that only a real server exposes.*

**Contract:** no route, wire type, `VERSION`, golden, `SCHEMA_REVISION` or `ErrorCode` change. Every
fix registers an existing shape: a client capability payload, detection argv, Windows URI
normalisation, a retry on an existing error code, inlay-hint range construction, and engine
open-document bookkeeping.

---

## 1. Servers used (installed locally, not committed)

No language-server binary is added to the repository or to `vendor/`. The two servers live outside
the tree and are detected by the product's normal PATH/npm-shim detection.

| server | version | licence | where / how installed |
| --- | --- | --- | --- |
| `rust-analyzer` | **1.99.0** (`b940084d 2026-09-28`) | MIT OR Apache-2.0 | `rustup` toolchain component, already present at `%USERPROFILE%\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin\rust-analyzer.exe` (`rustup component add rust-analyzer` installs it) |
| `typescript-language-server` | **6.1.0** | Apache-2.0 | `npm install typescript-language-server@latest typescript@6.0.3` into `C:\Users\dwell\.codedon-lsp` (a scratch prefix outside the repo, so no lockfile/node_modules change in the tree) |
| `typescript` (tsserver the wrapper drives) | **6.0.3** | Apache-2.0 | same npm prefix; the repo's own app dependency is also TypeScript 6.0.3 |

Versions recorded with:

```text
rust-analyzer --version
  -> rust-analyzer 1.99.0 (b940084d 2026-09-28)
node node_modules/typescript-language-server/lib/cli.mjs --version
  -> 6.1.0
node node_modules/typescript/bin/tsc --version
  -> Version 6.0.3
```

The test job takes the servers from `PATH`; it never downloads or vendors them. A workstation
without a server gets a report line and the ignored test returns (the deterministic fake matrix is
still the gate).

## 2. Exact runner

```text
# Windows (this workstation)
$env:PATH = "$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;" +
            "$env:USERPROFILE\.codedon-lsp\node_modules\.bin;" + $env:PATH

cargo test -p codedon-lsp   --test real_servers --offline -- --ignored --nocapture --test-threads=1
cargo test -p codedond      --test real_lsp     --offline -- --ignored --nocapture --test-threads=1

# Unix: rust-analyzer and typescript-language-server on PATH, then the same two ignored test commands.
```

Both files are `#[ignore]`d, so the normal suite and CI stay deterministic; CI can add one opt-in
job with the two servers pre-installed.

## 3. Fixtures

Both tests build throw-away workspaces under the OS temp directory (never the repo):

- **Rust crate** — `Cargo.toml` + `src/lib.rs` with a struct, an `impl`, a free function and two call
  sites (enough for symbols/references/rename/lens/inlay/tokens/pull diagnostics).
- **TypeScript project** — `package.json`, `tsconfig.json`, `src/index.ts` with an `interface`, a
  class, a method and a function (enough for the same surfaces).
- The engine test puts **both** in one root so one `codedond` process runs both servers, which is
  what exercises multi-server selection.

## 4. What ran

### 4.1 Protocol half — `crates/lsp/tests/real_servers.rs` (5 tests, PASS)

```text
running 5 tests
rust-analyzer: Some("rust-analyzer 1.99.0 (b940084d 2026-09-28)") from ["…\\rust-analyzer.exe"] (path)
rust-analyzer: initialized, encoding Utf16
rust-analyzer: hover=true completion=true signature=true definition=true references=true formatting=true rename=true codeAction=true documentSymbol=true
rust-analyzer: semantic(full=true, delta=true, range=true, tokenTypes=58) inlay=true workspaceSymbol=true codeLens=true codeLensResolve=true pullDiagnostics=true signatureTriggers=Some(["(", ",", "<"])
rust-analyzer: executeCommand ids=None
typescript-language-server: Some("6.1.0") from ["…\\node.exe", "…\\typescript-language-server\\lib\\cli.mjs", "--stdio"] (npm_shim)
typescript-language-server: hover=true completion=true signature=true definition=true references=true formatting=true rename=true codeAction=true documentSymbol=true
typescript-language-server: semantic(full=true, delta=false, range=true, tokenTypes=12) inlay=true workspaceSymbol=true codeLens=true codeLensResolve=true pullDiagnostics=false signatureTriggers=Some(["(", ",", "<"])
typescript-language-server: executeCommand ids=Some(["_typescript.applyRefactoring", …, "typescript.tsserverRequest"])
rust: hover ok at 0:11 / completion 120 items / signature help 1 overload / references 3 / documentSymbol 4 / formatting 0 / codeAction 3 / rename returned a WorkspaceEdit
rust: workspace/symbol 1 usable symbol
src/lib.rs: semantic full 63 tokens, resultId Some("1")
src/lib.rs: semantic delta 0 edits -> 63 tokens
src/lib.rs: semantic range 63 tokens
src/lib.rs: inlay hints 4
src/lib.rs: pull diagnostics 0 items, resultId Some("rust-analyzer")
typescript: hover ok / completion 1049 items / signature 1 overload / references 2 / documentSymbol 4 / formatting 15 edits / codeAction 1 / rename ok
typescript: workspace/symbol 2 usable symbols
src/index.ts: semantic full 40 tokens / semantic range 40 tokens / inlay hints 0 / code lenses 0
workspace/executeCommand tsserverRequest: {"type":"noContent"}
test result: ok. 5 passed; 0 failed; 0 ignored
```

Covered surfaces: detection + version probe for both servers, initialize/capabilities negotiation,
`workspace/symbol`, `textDocument/inlayHint`, semantic tokens **full + full/delta + range**, hover,
completion, signature help, definition, references, documentSymbol, formatting, codeAction, rename
(returns a `WorkspaceEdit`), code lens + `codeLens/resolve`, pull diagnostics with `resultId`,
signature triggers, `workspace/executeCommand`, shutdown and a fresh start on the same workspace.

### 4.2 Engine half — `crates/engine/tests/real_lsp.rs` (1 end-to-end test, PASS)

The real `codedond` binary, a real workspace, both real servers, every LSP route:

```text
rust-analyzer: state=available version=Some("rust-analyzer 1.99.0 (b940084d 2026-09-28)")
typescript-language-server: state=available version=Some("6.1.0")
hover: {"contents":{"kind":"markdown","value":"…pub struct Store… size = 24 (0x18)…"}}
completion: 120 items
signature triggers: {"supported":true,"triggerCharacters":["(",",","<"]}
workspace symbols: 1 rows
inlay hints: 4
semantic tokens: 63 (full) then 63 (delta)
semantic tokens after edit: 69
code lenses: 0 (resolved=true)
pull diagnostics: 0 rows, resultId=Some("rust-analyzer")
pull diagnostics (previous resultId): unchanged=false rows=0
rename applied: 1 files
typescript workspace symbols: 1 rows
executeCommand: {"type":"noContent"}
restart: pid 94540 -> 109388
hover after restart: ok
workspace config: ".codedon/lsp.json"
config write restart: pid 81156 -> 71996
watcher restart: pid 71996 -> 16780
typescript disabled by workspace layer: disabled
test result: ok. 1 passed; 0 failed; 0 ignored
```

This exercises the engine-owned parts a crate-level test cannot: real detection through
`/v1/lsp/servers` (explicit-path user layer for rust-analyzer, PATH npm shim for tsserver), UTF-16
position decoding, the semantic-token `resultId` cache + delta splice + `didChange` fallback,
rel-path projection of real Windows URIs, the edit-safety preview/apply gate over a real rename
`WorkspaceEdit`, per-language `workspace/executeCommand`, `ContentModified` retry, restart and
config-watcher document re-opening, the workspace config layer, and disabling a server.

`code_lenses` shows `0` rows: rust-analyzer 1.99 advertises `codeLensProvider.resolveProvider` but
returns no lenses for this fixture's default settings (its references/runnables lenses are setting-
gated and the client answers `workspace/configuration` with `null`). The **resolve** round is
therefore exercised by the fake matrix only; the real result still proves the engine sends
`codeLens/resolve` only when advertised and returns a resolved answer. Likewise tsserver returns no
lenses/inlay hints by default. Both are server-configuration facts recorded under §7.

## 5. Real-server incompatibilities found and fixed

Every one of these is invisible to the fake server (it accepts any capability payload, ignores the
inlay range, exits on stdin EOF, and answers the old probe argv with success), which is why the
previous rounds were green and the real run was needed.

### 5.1 Detection probed the server command instead of `--version` (blocking)

`crates/lsp/src/detect.rs` used one argv for both the spawn and the `--version` probe, so detection
ran `rust-analyzer` (or `typescript-language-server --stdio`) with stdin closed and waited for it to
exit. A real server waits for a client; the 3 s probe timed out and **every installed server was
reported `probe_timeout`/unavailable**. The fake server exits on stdin EOF, so the fake matrix never
saw it. `descriptor.version_argv` was compiled-in data that no code read.

Fix: the spawn argv (registry args + user args) and the probe argv (`version_argv` behind the same
executable/npm-shim prefix) are built by separate helpers (`spawn_argv_for`/`probe_argv_for`).
`probe()` now runs only the version command and returns the spawn argv. A spawn failure is a new
`probe_spawn_failed` reason instead of being misreported as a timeout (found on the same run: on
Windows the npm prefix contains both the extensionless POSIX shim **and** `typescript-language-server.cmd`;
`find_in_directory` preferred the extensionless file, which cannot be spawned on Windows).

Unit tests: `the_version_probe_is_not_the_server_command`, and the PATHEXT-order change is covered by
the existing detection tests. Evidence: `/v1/lsp/servers` now reports
`version=Some("rust-analyzer 1.99.0…")` and `Some("6.1.0")` in the engine test.

### 5.2 The client advertised an incomplete `SemanticTokensClientCapabilities` (blocking)

rust-analyzer 1.99 refused `initialize` outright:

```text
Error: Failed to deserialize InitializeParams: missing field `tokenTypes`
```

LSP 3.17 requires `tokenTypes` and `tokenModifiers` arrays in the semantic-tokens client capability;
the client sent only `requests`/`formats`/`multiline`/`overlapping`. The fake server accepted the
payload. Fix: advertise the standard LSP token vocabulary in
`client_capabilities()` (`crates/lsp/src/client.rs`), with a unit test that both arrays are present.
This was a hard blocker: **rust-analyzer could not connect at all**.

### 5.3 Not every real Windows file URI mapped to the workspace path

Both real servers answer with a **lower-case drive letter**, percent-encoding the colon
differently: rust-analyzer sends `file:///c:/Users/…`, typescript-language-server sends
`file:///c%3A/Users/…`, while the client writes `file:///C:/…`. `file_uri_to_path` kept the case and
`normalize_uri` kept the encoding, so `strip_prefix(root)` failed and **every `workspace/symbol`
row was `refused`** (the engine test printed `no workspace symbol inside the fixture root`). The
same mismatch would also drop `publishDiagnostics` paths and edit-plan files.

Fix (`crates/lsp/src/client.rs`): `file_uri_to_path` upper-cases a Windows drive letter after
percent-decoding; `normalize_uri` canonicalises `file:///x:/` **and** `file:///x%3A/` to
`file:///X:/` for map keys. Unit test
`real_server_windows_uri_shapes_map_to_the_same_path` covers all three wire shapes, and the engine
test now projects symbols for both languages.

### 5.4 `textDocument/inlayHint` without a range asked for a zero-width range (silent no-op)

The route accepted an optional `range`; when absent it sent the collapsed `range_json(None, None)`
at `0:0`. The fake server ignores the range, but both real servers honour it and returned **no
hints**, so a whole-document hint request painted nothing. Fix (`crates/engine/src/services.rs`):
a missing range is now the whole-document range built from the open document text (UTF-16 length of
the last line, including a file without a trailing newline). Unit test
`the_whole_document_range_is_the_default_inlay_hint_range`; engine test prints `inlay hints: 4`.

### 5.5 `ContentModified` was surfaced as an error while the real server was loading

rust-analyzer answers `-32801 ContentModified` for **every** request while its project model loads.
The engine treated it as a failure, so the first hover/completion after opening a Rust file was an
error instead of a result (the crate test reproduced `language server rejected textDocument/hover:
content modified`). LSP defines this code as retryable. Fix: `LspError::is_content_modified()`, and
`LspClient::request_retrying` / `request_document_retrying` retry for a bounded window
(`min(deadline, 15 s)`, 100 ms apart). The engine's read-only document verbs and edit previews use
the retrying variants; the semantic-token **delta** path deliberately keeps the plain request so a
stale `resultId` still falls back to `full` immediately instead of burning the retry budget. The
related `LspError::is_method_not_found()` is now routed too: a server that advertises a provider but
answers `-32601` for one document is the same product answer as a missing capability, so the generic
request route returns `422 lsp_capability_missing` instead of `502 lsp_server_failed` (covered
deterministically by the new fake-server `--method-not-found` flag).

### 5.6 A restarted server was never told about the open documents

The pool's restart route, the config-write restart and the config watcher all start a **new**
process, but the engine kept its `documents` map. The next request therefore skipped `did_open`, and
the new process answered `ContentModified` forever (it had never seen the file); a subsequent
`didChange` for an unopened document is a protocol violation. Fix (`crates/engine/src/services.rs`):
`forget_documents()` drops the workspace's bookkeeping (and semantic cache) on restart and on
disable; `ensure_document_open` requires **both** the engine map and the live client's own document
table; `did_change` sends `didOpen` when the client has no copy; `preview` sends a `didChange` for a
document the client already holds (it used to send a duplicate `didOpen` on every preview) and reads
from disk otherwise. Engine test: `restart: pid … -> …` then `hover after restart: ok`, and the same
after the **watcher** restart (`watcher restart: pid … -> …`).

## 6. New deterministic coverage

The real-server jobs are opt-in; the parts that can be asserted without a server are now unit tests
so a regression is caught by the normal suite:

- `crates/lsp/src/client.rs`: required semantic-token capability arrays; all three real Windows URI
  shapes (lower-case drive, `%3A`, client shape) decode to one path and one normalised URI.
- `crates/lsp/src/detect.rs`: probe argv vs spawn argv for a native binary and an npm shim (with
  user args staying on the spawn command); PATHEXT candidates win over the extensionless npm shim.
- `crates/engine/src/services.rs`: whole-document inlay range (trailing newline and UTF-16 emoji).
- `crates/lsp/src/error.rs`: `is_content_modified` is exercised through the retry helpers in the
  real jobs (no fake server emits `-32801`), and `is_method_not_found` is covered deterministically
  by a new fake-server flag (`--method-not-found=<method>`): an advertised provider that refuses one
  request now yields the engine's typed `422 lsp_capability_missing`, not `502 lsp_server_failed`
  (engine `tests/index_lsp.rs`, 19 tests).

The fake matrix (`crates/lsp/tests/fake_matrix.rs`, 20 tests) is unchanged and the engine's
real-binary fake matrix (`crates/engine/tests/index_lsp.rs`) is now **19** tests (the new
`MethodNotFound` mapping) — both stay green.

## 7. Remaining (named, not hidden)

> **Update 2026-12-04:** items 1 and 2 are **closed** by the real-code-lens round
> ([`gaps-real-code-lens.md`](gaps-real-code-lens.md)). rust-analyzer 1.99.0 emits 7 lenses (4
> resolved reference lenses + 3 `Run Test` runnables) once the client advertises
> `experimental.commands` and pushes the configured `rust-analyzer.lens.*` settings; the engine
> resolves them for real and executes `rust-analyzer.runSingle` as a bounded durable job (a shell
> runnable is a typed 422 refusal). The two root causes were (a) the missing
> `experimental.commands` client capability, not the null configuration alone, and (b) the client
> never sending `workspace/didChangeConfiguration`, which is what makes rust-analyzer fetch
> `workspace/configuration`. The original text is kept below as the round's finding.

1. **Code-lens `resolve` and `workspace/executeCommand` for rust-analyzer are not covered by a real
   server**: RA 1.99 advertises `executeCommandProvider` nowhere in `initialize` and returns no code
   lenses under its default (null `workspace/configuration`) settings; tsserver returns no lenses by
   default either. The engine's resolve/execute paths are covered by the fake matrix, and a real
   `workspace/executeCommand` is covered through tsserver (`typescript.tsserverRequest`). Real lens
   coverage needs per-server `initializationOptions`/configuration answers, which the client
   deliberately does not guess.
2. **`workspace/configuration` is answered with `null`s** for every item. That is legal (servers fall
   back to defaults) and is what makes RA/tsserver return no lenses and tsserver no inlay hints; a
   future round could answer the LSP `settings` the user configures per server (additive, no route).
3. **TS `workspace/symbol` requires an open project**: tsserver answers `No Project` if no TS
   document is open and the engine surfaces that as the server's error. The engine test opens the
   document first, which is what a VS Code session always has. A future typed mapping could answer an
   empty `refused` set for `No Project`, but that would hide a real server error today.
4. **Pull diagnostics on TS is absent**: tsserver advertises no `diagnosticProvider`, so the engine's
   documented push fallback is the path it takes (the engine test verifies the rust-analyzer pull
   path instead, including the previous `resultId`).
5. **The UI e2e suite runs against the deterministic bridge**, not real servers. Real-server evidence
   stops at the engine's HTTP boundary, which is the same boundary the Tauri shell calls; no UI code
   changed in this round.
6. **`ContentModified` retry is time-bounded** (15 s, or the request deadline if shorter). A cold
   rust-analyzer on a very large crate can exceed it; the request then surfaces the protocol error
   instead of hanging the UI.

## 8. Files

- lsp crate: `src/{detect.rs,client.rs,error.rs,lib.rs}`, `tests/real_servers.rs`
- engine: `src/services.rs`, `tests/real_lsp.rs`
- docs: this file, [`gaps-lsp-polish.md`](gaps-lsp-polish.md) §9 item 1,
  [`gaps-lsp-remaining.md`](gaps-lsp-remaining.md) §6 item 6, [`PARITY-GAPS.md`](PARITY-GAPS.md)

## 9. Repository gates run for this round

See the final report; the gates are recorded in the batch hand-off together with the sibling
workstreams that share the tree.
