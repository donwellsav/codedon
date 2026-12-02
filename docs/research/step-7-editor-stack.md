# Step 7 stack research — `codedon-document` + CodeMirror 6 integration

*Research record. Written 2026-12-02. Scope: **scaffold step 7** — the Rust document crate
(`codedon-document`: position mapping, encoding/EOL detection, save/conflict, three-way merge,
large-file tiers) and the CodeMirror 6 editor in the webview wired to open/save/dirty/conflict,
including IME, bidi, screen-reader editing, LSP-result rendering and the step-7 measurement harness.
Requirements are [`../rebuild-core-architecture.md`](../rebuild-core-architecture.md) §4 (E1–E7),
§8.7 S4 (crash drafts), §12 (licence policy), §14 step 7, and
[`step-6-ui-stack.md`](step-6-ui-stack.md) §6/§10/§12 (the CM6 decision, the command layer and the
step-7 gate it already wrote).*

**This document changes no application code.** It is a decision input: exact pins, the protocol and
type shape `codedon-document` must have, the CM6 extension stack, rejected alternatives, risks with
falsifiers, the measurable step-7 gate, and proposed edits to the governing documents (§11, proposed
— **not applied**).

It continues the finding numbering: step 3 E1–E15, step 4 E16–E25, step 5 E26–E39, step 6 + 7's
stack E40–E56. **This record's findings are E57–E74.**

Evidence tags are the architecture document's own:

`[VERIFIED]` = checked against published metadata, a package's own declarations/source or a doc page, and the check is named;
`[MEASURED]` = a number produced on this machine, quoted with the command and the inputs;
`[PAIR]` = read from a first- or third-party source document, cited;
`[INFERENCE]` = engineering judgement from the evidence above, not observed;
`[PLANNED]` = decided but not yet true of any code;
`[UNVERIFIED]` = assumed and **must be discharged** at the named step.

**Reference convention.** An unqualified `§n.m` means `docs/rebuild-core-architecture.md`; "the UI
decision" means `docs/rebuild-ui-foundation.md`; "the step-6 record" means
[`step-6-ui-stack.md`](step-6-ui-stack.md); "this §n.m" means this document. A version in backticks
with `=` is an exact pin.

**Where the repository actually is.** `crates/` holds `model`, `api`, `core`, `engine`, `storage`.
**Step 6 landed in this tree while this research ran** (`apps/codedon/` with Vite 8.4.1, React 19.3.1,
Vitest 5.1.2, Playwright 1.65.2 — see §1); it contains **no CodeMirror dependency yet**, because CM6 is
step 7's to add. So no version in §2 is constrained by existing editor code, the pins here are additive
to `apps/codedon/package.json`, and the contract work in §3.7 is still additive.

---

## 0. The stack in one page

Versions verified **2026-12-02** against the npm registry, the crates.io API and the package files
themselves (§12) unless marked *measured*.

| layer | chosen | version (2026-12-02) | licence | why in one line |
| --- | --- | --- | --- | --- |
| Rust document crate | **`codedon-document`** (new, depends on `codedon-model` only) | workspace `0.1.0` | MIT OR Apache-2.0 | position mapping, encoding/EOL decision, save/conflict, merge inputs, tier classification — no text engine, no fs, no LSP |
| text positions | hand-rolled `LineIndex` (byte starts + UTF-16 line starts) over `&str` | — | — | CM6 offsets are UTF-16 code units and Rust is bytes; one table makes both directions O(log n) with no new dependency (§3.2) |
| line scanning | **`memchr`** | `=2.8.3` | Unlicense OR MIT | `\n` scan at SIMD speed; already a transitive dep of `ignore` in the step-5 graph |
| encoding | **`encoding_rs`** | `=0.8.44` | (Apache-2.0 OR MIT) AND BSD-3-Clause | WHATWG decoder/encoder, `for_bom`, streaming decoders; all three licences are on `deny.toml`'s allow-list, no exception (§3.3) |
| encoding *detection* | **`chardetng`** | `=1.0.0` | Apache-2.0 OR MIT | Firefox's detector, 1.0.0 (2026-03-30) with explicit `Utf8Detection`/`Iso2022JpDetection` controls; `chardet` is LGPL-3.0 → excluded (§3.3) |
| digest | **`sha2`** (already pinned) | `=0.11.3` | MIT OR Apache-2.0 | the step-5 `FileDigest`; save/conflict compares the *file bytes*, so the digest is of the encoded bytes (§3.4) |
| atomic write | **`atomic-write-file`** (already pinned) | `=0.3.1` | BSD-3-Clause | same-directory temp → `sync_all` → rename, already the step-5 write path (§3.4) |
| diff / three-way merge | **`similar`** | `=3.2.1` | **Apache-2.0 (not dual)** | 3.x added `similar::merge` (`TextMerge`, `MergeRegion`, `MergeResolution`, `ConflictStyle`) — structured regions the UI can accept/reject, one crate for hunks *and* merge (§3.5) |
| property tests | **`proptest`** (dev-only) | `=1.12.0` | MIT OR Apache-2.0 | round-trip laws over mixed ASCII/CJK/emoji/CRLF; no existing dev-dep in the workspace |
| editor | **CodeMirror 6**, explicit composition (no `codemirror` meta package) | pins in §2.1 | MIT | viewport virtualization, `bidiSpans`, `perLineTextDirection`, `announce`, `cspNonce`, `Compartment`, native IME/multi-cursor (§4) |
| CM6 core pins | `@codemirror/state` `=6.7.6`, `@codemirror/view` `=6.44.2`, `@codemirror/commands` `=6.11.2`, `@codemirror/search` `=6.7.3`, `@codemirror/language` `=6.13.1`, `@codemirror/autocomplete` `=6.20.4`, `@codemirror/lint` `=6.9.8`, `@codemirror/merge` `=6.13.0` | as listed | MIT | `view` 6.44.0 fixed a bidi-isolate bug and a stuck-composition bug — exactly the two gates that are hardest to test, so the pin is load-bearing (§4.1) |
| languages | 26 `@codemirror/lang-*` Tier-1 packages + **`@codemirror/language-data` `=6.5.2`** + **`@codemirror/legacy-modes` `=6.5.5`** | per package, §2.1 | MIT | `language-data` lists **143** languages; `legacy-modes` has **102** StreamLanguage mode modules (103 `.js` files under `mode/`, the extra being the `simple-mode` helper); long tail is dynamic-import only (§5) |
| Lezer | `@lezer/common` `=1.5.7`, `@lezer/highlight` `=1.2.5`, `@lezer/lr` `=1.4.13` (+ per-grammar) | as listed | MIT | transitive but pinned: a grammar bump changes highlighting, so it is a recorded upgrade (§5.3) |
| LSP transport | **the existing engine seam**: typed Tauri commands for requests + the step-5 SSE ring for `publishDiagnostics` | — | — | no WebSocket (the engine has none), no JSON-RPC tunnel in the webview (E5); §4.10 |
| LSP position encoding | **UTF-16 at the UI boundary**, translated once in the engine | — | — | CM6 offsets *are* UTF-16 code units and LSP's default is UTF-16 `[VERIFIED codemirror.net/docs/guide; docs.rs lsp-types 0.97]`; the engine still negotiates `general.positionEncodings` with the server (§4.10) |
| view/extension tests | **`vitest` `=5.1.2` + `@vitest/browser` `=5.1.2` + `@vitest/browser-playwright` `=5.1.2`** | as listed | MIT | CM6 *view* code cannot be tested in jsdom (no layout engine); state/logic stays in node Vitest, view goes to real Chromium/WebKit (§7) |
| integration/a11y/perf | **`@playwright/test` `=1.65.2`** + **`@axe-core/playwright` `=4.14.1`** | as listed | Apache-2.0 / **MPL-2.0 dev-only** | `toMatchAriaSnapshot()`/`page.ariaSnapshot()`, axe scans, and the perf harness driver (§6, §7) |
| real-app (macOS) | **WDIO 10.2.0 + `@wdio/tauri-service` 1.5.1** (step 6's stack) | as listed | MIT | the only automation path in a WKWebView; needed for the macOS half of G7-3/G7-13 (§6.3) |

**Eight findings that change decisions rather than confirm them** (detail in the named section):

1. **CM6 line breaks count as *one* UTF-16 unit even when the file uses CRLF, and the
   `lineSeparator` facet holds a single separator string** `[VERIFIED codemirror.net/docs/guide
   "Document Offsets"; VERIFIED @codemirror/state 6.7.6 `d.ts`, `EditorState.lineSeparator`]`.
   Therefore mixed-EOL files cannot round-trip byte-identically through CM6's text alone: step 7
   stores an RLE **EOL run-map** in `codedon-document` and re-serialises on save. This is the only
   way G7-4's "byte-identical, no truncation" is true for the files users actually have. (§3.2, E57)
2. **`encoding_rs` is a *replacement* transform in both directions**: decode turns malformed bytes
   into U+FFFD, encode turns unmappable characters into numeric character references
   `[VERIFIED docs.rs encoding_rs 0.8.44]`. Any buffer opened lossily, or in a legacy encoding, must
   therefore be **read-only** unless the user explicitly converts to UTF-8, or the IDE silently
   rewrites content it never understood. (§3.3, E58)
3. **`encoding_rs` has no UTF-16 encoder** — the *output* encoding of `UTF_16LE`/`UTF_16BE` is UTF-8
   `[VERIFIED docs.rs encoding_rs, `output_encoding`]`. UTF-16 save is hand-written (`str::encode_utf16`
   + BOM), and BOM-less UTF-16 is not detectable, so it is refused with a hint rather than guessed.
   (§3.3, E59)
4. **Step 5's route caps make the tier table unreachable**: write is capped at **1 MiB**, read at
   **1 MiB default / 4 MiB hard** `[VERIFIED crates/core/src/boundary.rs `FsCaps`]`, while E4 requires
   T1 ≤8 MiB and T2 ≤64 MiB. Step 7 needs contract **revision 4**: a streamed read, a raw-body write
   (Tauri `InvokeBody::Raw` exists for exactly this `[VERIFIED docs.rs tauri 2.13.0]`), encoding/EOL
   metadata, and a merge route. Without it, "large file support" is a claim the engine refuses at the
   first byte. (§3.6/§3.7, E61)
5. **`similar` 3.x does have a three-way merge** — `similar::merge::TextMerge` returns structured
   `MergeRegion`s with `MergeResolution::{Ours, Theirs, …}` `[VERIFIED docs.rs similar 3.2.1, merge
   module]` — so E1.2's plan is sound, but only on 3.x, and §4.2's licence line is wrong (`similar`
   3.2.1 is **Apache-2.0 only**, not "Apache-2.0 OR MIT") and its "already a workspace dependency"
   claim is false (it is in no manifest). `diffy` is not needed. (§3.5, E62)
6. **`@codemirror/lsp-client` is official (Marijn/codemirror), 1.5 years old, 13 releases, ~74k
   downloads/week — and still the wrong tool**: it assumes a `Workspace` that loads files, it has no
   code actions, inlay hints, semantic tokens or document symbols, and it ships `marked` for markdown
   `[VERIFIED npm @codemirror/lsp-client 6.3.1 metadata + `dist/index.d.ts`]`. Rejected, with named
   revisit conditions. (§4.10, E65)
7. **The 16 ms keystroke-to-paint gate cannot be measured with the Event Timing API**: `duration` is
   quantised to 8 ms and entries are buffered only at ≥104 ms (`durationThreshold` does not change
   buffering) `[VERIFIED MDN PerformanceEventTiming]`; LoAF is **not Baseline / experimental**
   `[VERIFIED MDN PerformanceLongAnimationFrameTiming]`. The harness must be in-app rAF marks plus a
   long-task assertion, with Event Timing only as a WebView2 cross-check. (§7.4, E71)
8. **CM6's own history says the two riskiest behaviours are recent fixes**: `view` 6.44.0 (2026-11-25)
   fixed a **bidi isolate resolution bug** and a **"stuck in composing state when the browser fails to
   fire compositionend"** bug, and 6.44.1/6.44.2 followed within a day
   `[VERIFIED @codemirror/view CHANGELOG 6.44.0–6.44.2]`. An exact pin is not cargo-culting here: the
   IME and bidi gates are testing code that changed last week. (§4.5/§4.6, E70)

**The three decisions a reader may disagree with, stated plainly:** (a) legacy-encoded and
lossy-decoded files are **read-only** until explicitly converted (E58); (b) mixed line endings are
preserved with an **EOL run-map** rather than normalised, which adds a field to the read/write and
draft formats (E57/E74); (c) LSP traffic uses **typed commands + the existing SSE ring**, with
**UTF-16 pinned at the UI boundary**, and `@codemirror/lsp-client` is *not* shipped (E63/E64/E65).
Each has a named falsifier (§9).

---

## 1. Method

1. Read the requirements and boundaries first: `../rebuild-core-architecture.md` §4.1 E1–E7
   (no Rust text engine, buffer identity/save protocol, position mapping as a type, large-file tiers,
   LSP in the engine, DAP, generated bindings), §8.7 S4 (crash-draft journal format), §10 V1–V8, §12
   (dependency/licence policy), §14 step 7 (its gate is the baseline this document makes measurable);
   `../rebuild-ui-foundation.md` §1–§5 (R1–R22, including R3 multi-cursor, R4 IME, R8 a11y, R13
   languages) and §8 (G-1…G-12, falsifiers F1–F6); the step-6 record §6 (CM6 decisions it already
   made), §10 (command layer, token boundary), §12 (G7-1…G7-14), §14 risks R6-4/R6-14.
2. Read the repository, not a summary: `Cargo.toml` (workspace pins, `similar` **absent**),
   `rust-toolchain.toml` (1.99.0), `deny.toml` (allow-list: MIT, Apache-2.0, BSD-2/3, ISC, Unicode-3.0,
   Zlib, CC0-1.0, BSL-1.0, Unlicense), `crates/core/src/boundary.rs` (the actual caps and the write
   path: `FsCaps { write_bytes: 1 MiB, read_default_bytes: 1 MiB, read_max_bytes: 4 MiB }`,
   `write_lock`, `DigestConflict`), `crates/engine/src/http/files.rs`, `contract/v1` (routes, error
   vocabulary incl. `file_conflict` 409, `FileReadResponse`/`FileWriteRequest`/`Hunk`/`FileDiff`
   goldens), `crates/api/src/error.rs` (`details: BTreeMap`).
   **Note on timing:** while this research ran, **step 6 was scaffolded in this same working tree**
   (`apps/codedon/` appeared at 08:49–08:50 on 2026-12-02, untracked at the time of writing). Its
   `package.json` already pins `vitest 5.1.2`, `jsdom 31.0.1`, `@playwright/test 1.65.2`,
   `@axe-core/playwright 4.14.1`, `typescript 6.0.3`, `vite 8.4.1` — all consistent with this record —
   and carries **no CodeMirror dependency yet**, which is step 7's to add. This record is not a review
   of that code; nothing here is constrained by it beyond those versions.
3. Queried live registries on 2026-12-02: the npm registry `/latest` **and** full packuments for
   publish dates, version counts and weekly downloads; `unpkg` `.d.ts`/CHANGELOG text for the exact
   declarations quoted here; crates.io `/api/v1/crates/<name>` for max stable, SPDX, MSRV, edition,
   features; `docs.rs` for `encoding_rs`, `chardetng`, `similar`, `lsp-types`, `tauri`.
4. **Read the code of the packages, not just their summaries.** The CM6 tarballs
   (`@codemirror/view|state|merge|lsp-client|language-data|legacy-modes`) were downloaded and their
   `dist/*.d.ts` and `CHANGELOG.md` read, so every API claim in §4 is a declaration, not a blog post.
   The same for `tauri::ipc::InvokeBody`, `similar::merge`, `chardetng::EncodingDetector`,
   `Encoding::{for_bom, decode, encode, output_encoding}`.
5. Read the primary docs where behaviour decides: the CodeMirror System Guide (document offsets,
   viewport, update cycle, decorations), the reference for `bidiSpans`/`announce`/`cspNonce`/
   `lineSeparator`/`forceParsing`/merge options, MDN for Event Timing and LoAF, Playwright's aria
   snapshot documentation, and the Chromium DevTools protocol for `Input.imeSetComposition`.
6. **No number in this record is presented as a measurement of the editor.** This session's shell has
   no browser harness, no Rust toolchain on PATH and no macOS machine, so there is no CM6-on-50k-line
   measurement, no WKWebView measurement and no IME trace here. Every threshold in §8 is a
   *specification for step 7's gate*, and §13 names exactly which step discharges each unknown.
7. Every important claim is stated so a later step can fail it. Where this pass could not verify
   something (a WKWebView behaviour, a Vitest-browser detail, a real server's position encoding), it is
   `[UNVERIFIED]` and names the step that must discharge it.

**What this pass does not do.** It does not build the editor into `apps/codedon` (which step 6 was
scaffolding concurrently — §1), does not run CM6 in a webview, does not benchmark 10 MB opens, does not
run NVDA/Narrator/VoiceOver, does not synthesize OS IME composition, and does not implement the
contract revision it proposes.

---

## 2. Version table (registries fetched 2026-12-02)

### 2.1 Chosen

**Rust (`codedon-document` + the engine's document routes). All versions are the current max stable
on crates.io on 2026-12-02; every one satisfies the workspace's `rust-version = "1.98"`.**

| crate | pin | licence | MSRV | role / note |
| --- | --- | --- | --- | --- |
| `encoding_rs` | `=0.8.44` | (Apache-2.0 OR MIT) AND BSD-3-Clause | 1.88 | decode/BOM/encode; `for_bom` → `(encoding, bom_len)`, `decode` → `(Cow<str>, actual, had_errors)`, `encode` → `(Cow<[u8]>, actual, had_unmappable)`; no UTF-16 encoder |
| `chardetng` | `=1.0.0` | Apache-2.0 OR MIT | 1.40 | `EncodingDetector::new(Iso2022JpDetection)`, `feed(&mut, &[u8], last) -> bool`, `guess(Option<&[u8]>, Utf8Detection)`; the 1.0 API is *not* the 0.1 recorded in §4.2 |
| `similar` | `=3.2.1` | **Apache-2.0** | 1.85 | `TextDiff` (hunks) + `similar::merge::{TextMerge, MergeRegion, MergeResolution, ConflictStyle}`; features `text` (default) enough; **not** in any manifest yet |
| `memchr` | `=2.8.3` | Unlicense OR MIT | 1.61 | line-start scanning for `LineIndex` |
| `sha2` | `=0.11.3` | MIT OR Apache-2.0 | — | already pinned (step 4/5); digest of the *encoded* bytes |
| `atomic-write-file` | `=0.3.1` | BSD-3-Clause | — | already pinned; the write path step 5 built |
| `proptest` (dev) | `=1.12.0` | MIT OR Apache-2.0 | 1.88 | G7-1 round-trip laws; dev-dependency only |

**Web (`apps/codedon/package.json`). CM6 core set is exactly the step-6 record's pins — this record
confirms them and adds the test-side packages.** Already present in the step-6 shell (verified in the
tree): `vitest 5.1.2`, `jsdom 31.0.1`, `@playwright/test 1.65.2`, `@axe-core/playwright 4.14.1`,
`typescript 6.0.3`, `vite 8.4.1`. **Step 7 adds:** every `@codemirror/*` and `@lezer/*` row below, plus
`@vitest/browser` / `@vitest/browser-playwright` (the browser-mode test runner).

| package | pin | licence | notes |
| --- | --- | --- | --- |
| `@codemirror/state` | `=6.7.6` | MIT | `EditorState.lineSeparator`, `readOnly`, `allowMultipleSelections`, `Compartment`, `changeFilter`, `transactionFilter`, `isolateHistory` annotation |
| `@codemirror/view` | `=6.44.2` | MIT | `announce`, `cspNonce`, `contentAttributes`/`editorAttributes`, `perLineTextDirection`, `bidiSpans`/`bidiIsolatedRanges`, `setTabFocusMode`, `rectangularSelection`, `drawSelection`, `requestMeasure` |
| `@codemirror/commands` | `=6.11.2` | MIT | `history`/`historyKeymap`, `addCursorAbove/Below`, `selectLine`, `deleteLine`, `toggleComment`, `indentWithTab`, `defaultKeymap` |
| `@codemirror/search` | `=6.7.3` | MIT | panel + `searchKeymap` + `selectNextOccurrence` (**lives here, not in `commands`** — see §4.9) + `highlightSelectionMatches` |
| `@codemirror/language` | `=6.13.1` | MIT | `syntaxTree`, `ensureSyntaxTree`, `forceParsing`, `foldGutter`/`codeFolding`, `bracketMatching`, `indentOnInput`, `syntaxHighlighting` |
| `@codemirror/autocomplete` | `=6.20.4` | MIT | `autocompletion({override})`, `CompletionResult.{from,to,options,validFor,filter,update,map}`, `startCompletion`, `closeCompletion` |
| `@codemirror/lint` | `=6.9.8` | MIT | `setDiagnostics(state, diagnostics) → TransactionSpec` (push path from SSE), `lintGutter`, `diagnosticCount`, `nextDiagnostic` |
| `@codemirror/merge` | `=6.13.0` | MIT | `unifiedMergeView`, `MergeView`, `Chunk`, `acceptChunk/rejectChunk`, `DiffConfig.{scanLimit,timeout,override}`, `deletedChunkMaxLines` (new in 6.13.0) |
| `@codemirror/language-data` | `=6.5.2` | MIT | 143 `LanguageDescription`s, dynamic `load()` |
| `@codemirror/legacy-modes` | `=6.5.5` | MIT | 102 StreamLanguage mode modules (103 `.js` files under `mode/`); **per-mode imports only**, never the barrel |
| `@codemirror/lang-javascript` | `=6.2.5` | MIT | JS/JSX/TS/TSX (**there is no `@codemirror/lang-typescript`** — a 404 verified today) |
| `@codemirror/lang-markdown` | `=6.5.3` | MIT | |
| `@codemirror/lang-python` | `=6.2.1` | MIT | |
| `@codemirror/lang-rust` | `=6.0.2` | MIT | |
| `@codemirror/lang-json` | `=6.0.2` | MIT | |
| `@codemirror/lang-html` | `=6.4.12` | MIT | |
| `@codemirror/lang-css` | `=6.3.1` | MIT | |
| `@codemirror/lang-cpp` | `=6.0.3` | MIT | |
| `@codemirror/lang-java` | `=6.0.2` | MIT | |
| `@codemirror/lang-go` | `=6.0.1` | MIT | |
| `@codemirror/lang-sql` | `=6.10.0` | MIT | dialects via config (MySQL/PostgreSQL/SQLite/PLSQL/MSSQL/MariaDB) |
| `@codemirror/lang-xml` | `=6.1.0` | MIT | |
| `@codemirror/lang-php` | `=6.0.2` | MIT | |
| `@codemirror/lang-yaml` | `=6.1.3` | MIT | |
| `@codemirror/lang-sass` | `=6.0.2` | MIT | Sass/SCSS |
| `@codemirror/lang-less` | `=6.0.2` | MIT | |
| `@codemirror/lang-liquid` | `=6.3.4` | MIT | |
| `@codemirror/lang-wast` | `=6.0.2` | MIT | |
| `@codemirror/lang-angular` | `=0.1.4` | MIT | 0.x but official; Angular templates |
| `@codemirror/lang-vue` | `=0.1.3` | MIT | 0.x but official |
| `@codemirror/lang-jinja` | `=6.0.1` | MIT | Jinja templates |
| `@codemirror/lang-lezer` | `=6.0.2` | MIT | for `.grammar` files |
| `@lezer/common` | `=1.5.7` | MIT | |
| `@lezer/highlight` | `=1.2.5` | MIT | |
| `@lezer/lr` | `=1.4.13` | MIT | |
| `@lezer/javascript` | `=1.5.7` | MIT | |
| `@lezer/python` | `=1.1.20` | MIT | |
| `@lezer/rust` | `=1.0.3` | MIT | |
| `@lezer/markdown` | `=1.8.3` | MIT | |
| `@lezer/json` | `=1.0.3` | MIT | |
| `@lezer/html` | `=1.3.13` | MIT | |
| `@lezer/css` | `=1.3.9` | MIT | |
| `@lezer/cpp` | `=1.1.6` | MIT | |
| `@lezer/java` | `=1.2.1` | MIT | |
| `@lezer/go` | `=1.0.1` | MIT | |
| `@lezer/php` | `=1.0.6` | MIT | |
| `@lezer/xml` | `=1.0.6` | MIT | |
| `@lezer/yaml` | `=1.0.4` | MIT | |
| `@codemirror/theme-one-dark` | `=6.1.3` | MIT | optional reference theme; product theme is generated from the token audit |
| `vitest` | `=5.1.2` | MIT | node-environment unit tests |
| `@vitest/browser` | `=5.1.2` | MIT | real-browser unit/extension tests |
| `@vitest/browser-playwright` | `=5.1.2` | MIT | the provider package for the above (new split from `@vitest/browser`) |
| `jsdom` | `=31.0.1` | MIT | **only** for framework-free TS view-models, never for CM6 view code |
| `@playwright/test` | `=1.65.2` | Apache-2.0 | `toMatchAriaSnapshot`, perf harness driver, whole-UI journeys |
| `@axe-core/playwright` | `=4.14.1` | **MPL-2.0 dev-only** | the §12.1b written exception, unchanged; never in a shipped bundle |

**Transitive-but-pinned (recorded because a bump changes behaviour):** `style-mod` `=4.1.5` (MIT,
CM6's injected CSS), `crelt` `=1.0.7`, `w3c-keyname` `=2.2.8`, `marked` `=18.4.0` (MIT; only if
`lsp-client` were ever adopted — it is not), `vscode-languageserver-protocol` `=3.18.7` (MIT; not
shipped — the engine owns the protocol).

### 2.2 Evaluated and rejected, or explicitly deferred

| candidate | version on 2026-12-02 | licence | status | why |
| --- | --- | --- | --- | --- |
| `@codemirror/lsp-client` | `6.3.1` (13 releases since 2025-07-02; 73,852 downloads/week) | MIT | **rejected** | a second LSP client in the webview: needs a `Workspace` that loads files, has **no code actions / inlay hints / semantic tokens / document symbols**, bundles `marked` 18 + a `sanitizeHTML` hook, and puts the fs/edit-safety boundary on the wrong side of the process line (E5). Its protocol shapes are the reference for §4.10. |
| `codemirror` (meta package, `basicSetup`) | `6.0.2` | MIT | **not used** | `basicSetup` bundles extensions step 7 will configure explicitly (search panel, autocompletion, lint, fold gutter, history). Composing explicitly is what makes the T2 `Compartment` swap possible; the meta package buys nothing. |
| Monaco `monaco-editor` | `0.58.0` | MIT | rejected (fallback for diff surface only, per step-6 §6.10) | ~5× bundle, worker/AMD loader in a webview, and screen-reader support is "paged text", not an editable tree |
| CodeMirror 5 | 5.x (last line) | MIT | rejected | no bidi API, no modern a11y model, maintenance mode |
| `@replit/codemirror-vim` | `6.4.0` | MIT | deferred | additive later feature (keymap layering); not step 7 |
| `@uiw/codemirror-themes` | `4.25.14` | MIT | rejected | unneeded theme bundle; the product theme is derived from the token audit |
| `web-tree-sitter` | `0.27.2` | MIT | rejected for the editor | a second parser runtime (WASM) for colour only; E2's falsifier does not fire for the 143-language set |
| `@vscode/tree-sitter-wasm` | `0.3.1` | MIT | rejected | same reason; relevant only to the *index* (step 8, native tree-sitter, not WASM) |
| Shiki / `@shikijs/core` | `4.6.0` | MIT | rejected for the editor | a TextMate-grammar highlighter with no incremental parse; correct for static docs/agent output, wrong for a live editor |
| `rune-highlights` | vendored | MIT | rejected | the old Rust highlighter; redundant under Lezer (E2) and a second parse to keep in sync |
| `chardet` | `0.2.4` | **LGPL-3.0** | forbidden | not on the allow-list; `chardetng` is better and permissive |
| `content_inspector` | `0.2.4` (2018) | MIT/Apache-2.0 | rejected | unmaintained; its job (binary sniff) is a NUL-in-first-8 KiB check step 5 already does |
| `diffy` | `0.5.2` | MIT OR Apache-2.0 | **not needed** | a good 3-way merge (`diffy::merge`), but `similar` 3.x also has one, and one diff crate is better than two. Named as the fallback if `similar::merge` fails its gate. |
| `imara-diff` | `0.2.0` | Apache-2.0 | rejected | faster diff engine, no merge, and no measured need yet |
| `ropey` | `1.6.1` | MIT | rejected | a Rust rope re-opens the "second text model" problem E1 exists to prevent |
| `memmap2` | `0.9.12` | MIT OR Apache-2.0 | rejected | needs `unsafe`, forbidden by `[workspace.lints] unsafe_code = "forbid"` in non-platform crates; a bounded `pread`-style reader is enough for T2/T3 |
| `encoding_rs_io` | `0.1.8` | MIT OR Apache-2.0 | deferred | only needed if a 64 MiB decode must stream; `decode()` on one buffer is fine inside the 64 MiB tier cap and simpler to bound |
| `insta` | `1.49.0` | Apache-2.0 | rejected | snapshot testing the merge/hunk output duplicates the contract goldens' job |

### 2.3 What is *not* a version question

- **Whether CM6 owns text layout.** No (E1). Step 7 is the Rust *seam*, not a second editor.
- **Whether the file on disk is the engine's.** Yes; the UI never writes a path and never holds a
  capability. The write goes UI → shell → engine (`PUT /v1/files/write`, revision 4 shape).
- **Whether the editor holds the whole document.** It does, for T1/T2 — that is CM6's design and the
  reason T2 is a *memory* event, not a rendering event. T3 is the only tier that streams.
- **Whether the LSP client moves into TS.** No (E5). `lsp-client`'s version does not change that.
- **Whether a `Compartment` can swap the language extension at runtime.** Yes, that is what
  `Compartment.reconfigure` is for, and it is the mechanism T2 needs.

---

## 3. `codedon-document` — the Rust side of the seam

### 3.1 Crate shape and dependency direction

```
crates/document/            package codedon-document   (new at step 7)
  src/position.rs           Position { line, utf16_col }  <-> ByteOffset <-> CharIndex
  src/line_index.rs         LineIndex: line_starts (u32) + utf16_starts (u32) + EolMap
  src/eol.rs               EolMap: RLE (run_len, Eol) — the CRLF/mixed-EOL answer (§3.2)
  src/encoding.rs          detect + decode (lossy flag) + encode (mappable check) + BOM
  src/document.rs          DocumentMeta { encoding, eol_map, lossy, binary, base: FileStamp }
  src/save.rs              save/conflict decision function (pure: disk stamp + served stamp + base in)
  src/merge.rs             three-way merge wrapper over similar::merge
  src/tier.rs              T1/T2/T3 classification from (len, lines)
```

Engine-side state is **not** here: the per-buffer session registry that makes `conflict_base`
decidable (§3.4) lives in `crates/engine`, next to the routes that serve documents, and the crate stays
a pure transformation library.

Dependency direction: `codedon-document` depends on **`codedon-model` only** (the crate-graph rule §3.2
rule 2, checked by `tools/check_dag.py`). It does **not** depend on `codedon-core` (fs) or
`codedon-api`: it is a pure library of transformations, which is what makes it testable without a temp
dir, a socket or a webview. The engine route layer (`crates/engine/src/http/files.rs`, extended) calls
it; the contract types live in `codedon-api`.

**Why a crate and not free functions in `core`:** position mapping is the one thing every crossing
touches (LSP requests, DAP breakpoints, agent edits, search results, review hunks, index offsets —
E1.3). Its tests are property tests over a large generated corpus, its bug class is silent
off-by-one corruption, and it must never depend on a filesystem. A crate with a pure API is the
cheapest way to keep that boundary honest.

### 3.2 Positions: UTF-16 code units in, bytes out, and the EOL run-map (E57)

**The facts that decide the model** `[VERIFIED codemirror.net/docs/guide, "Document Offsets"]`:

> "These represent character counts—more precisely, they count UTF16 code units (so astral characters
> count as two units). Line breaks *always* count as a single unit (even when you configure a line
> separator that is longer than that)."

And for the separator itself `[VERIFIED @codemirror/state 6.7.6 `dist/index.d.ts`,
`EditorState.lineSeparator`]`:

> "By default, any of `"\n"`, `"\r\n"` and `"\r"` is treated as a separator when splitting lines, and
> lines are joined with `"\n"`. When you configure a value here, only that precise separator will be
> used, allowing you to round-trip documents through the editor without normalizing line separators."

So the model must be:

| concept | value | why |
| --- | --- | --- |
| `Position` | `{ line: u32, utf16_col: u32 }` | LSP's shape; CM6-compatible; DAP-compatible after a column rename |
| CM6 offset | UTF-16 code units, line breaks count **1** | CM6's own definition; a CRLF file's CM6 offset for line 2 starts 2 units earlier than the UTF-16 count of the file bytes |
| `ByteOffset` | byte index into the file's UTF-8 text | the engine, the index and `similar` all speak this |
| `CharIndex` | Unicode scalar index | DAP/LSP utf-32 servers, and the "refuse a surrogate split" rule |
| line terminator | **not part of the line**; stored separately in `EolMap` | CM6's `Line` excludes the terminator, and step 5's write path needs the original bytes back |

**The `LineIndex`** is two `Vec<u32>`s of equal length `lines + 1`: byte offset of each line start and
the UTF-16 offset of each line start (computed as `prev + line.chars().map(char::len_utf16).sum()`).
For a 400k-line, 8 MiB file that is ~3.2 MB of index — bounded, built once on open, O(log n) for every
crossing. `memchr` finds `\n`; `\r\n` is detected from the preceding byte, and the terminator's length
and kind are appended to the `EolMap`.

**The problem CM6 cannot solve: mixed line endings.** `lineSeparator` is a *single* string facet, so a
document that mixes `\n` and `\r\n` cannot be represented by one facet value; setting it to `"\r\n"`
rewrites every LF line on save (data change), and leaving the default joins everything with `"\n"`
(also a data change). G7-4 demands byte-identical save, so `codedon-document` owns an **RLE EOL map**:

```
Eol = Lf | CrLf | Cr | None            // None only for the final line (no trailing newline)
EolMap = Vec<(run_len: u32, Eol)>      // [ (412, CrLf), (1, Lf), (300, Lf) ] for a mixed file
```

- Cost: one entry per *change of terminator*, not per line. The overwhelming majority of files have
  exactly one entry; the pathological worst case (alternating endings) is ~4 bytes per line and is
  capped by the tier (a 64 MiB T2 file is ~8 M lines → 32 MB worst case, which the tier policy
  refuses: `EolMap` over 1 MiB of runs → open read-only as T2 with `eol: mixed-varying`, never lose the
  map silently).
- Save: `codedon-document::serialize(text_utf8, eol_map) -> Vec<u8>` re-inserts the terminators, so a
  file that came in with `CRLF` (or a mixed distribution) goes out byte-identical.
- The UI sets `EditorState.lineSeparator` from the *dominant* terminator anyway (`"\r\n"` or `"\n"`)
  so editing behaviour (newline insertion, `Enter` between lines) matches the file; the map — not the
  facet — is the authority on save. The two must agree on the dominant terminator, and a unit test
  asserts that (`dominant(eol_map) == line_separator`).
- `\r`-only files (classic Mac) are mapped to a single `Cr` run and are otherwise treated like CRLF.

**Surrogate safety.** CM6 documents are UTF-16 unit sequences and *can* contain a lone surrogate
(programmatic insertion, a bad paste). `TextEncoder`/Rust `String` will silently replace it with
U+FFFD, so a save would change bytes. Rule: the document layer's `validate_utf16(text) -> Result<(),
Position>` runs on the save path (and on paste via `EditorView.clipboardInputFilter`), and refuses
`invalid_utf16` with the offending UTF-16 offset. This is a G7-1 and G7-4 sub-case, not an edge
case to discover later.

**Refusals, not truncation** (G7-1): a `utf16_col` that lands inside a surrogate pair, a
`byte_offset` inside a multi-byte sequence, or a `utf16_col` past the line length is an `Err`, never a
clamped value. The type is deliberately not `From`-able in a lossy direction.

**Tests** (property, `proptest`): for generated corpora over `{ASCII, CJK, combining marks, emoji
(BMP and astral), CRLF/LF/mixed, tabs, trailing no-newline, empty file}`,
`Position → ByteOffset → CharIndex → Position` round-trips; `LineIndex` incremental rebuild after a
`ChangeSet` equals a full rebuild; `EolMap` serialisation is byte-identical to the input for every
generated corpus; lone surrogates are refused at the exact offset.

### 3.3 Encoding: detect, decode, decide, encode (E58, E59)

Decision order (each step has one owner and one error):

1. **Binary sniff** (already step 5): NUL in the first 8 KiB → `file_binary`; the editor does not open
   it. Keep step 5's rule — do not re-implement it in `codedon-document`; the route passes
   `binary: true` and the document layer is never constructed.
2. **BOM** `[VERIFIED docs.rs encoding_rs `for_bom`]`: `Some((UTF_8, 3))`, `Some((UTF_16LE, 2))`,
   `Some((UTF_16BE, 2))`, else `None`. A UTF-8 BOM is *kept* (it is part of the file; save must
   re-emit it) and recorded as `bom: Some(Utf8)`.
3. **Valid UTF-8** (`Encoding::utf8_valid_up_to` is the fast path): `UTF-8`, lossless, no detection
   needed. This is the overwhelming majority of files and must not consult `chardetng`.
4. **ASCII-only** (the `feed()` return is `false`): UTF-8/ASCII, lossless.
5. **BOM-less UTF-16**: **not guessed.** The Encoding Standard only allows UTF-16 with a BOM, and a
   byte heuristic (many NULs) is how editors corrupt files. If the NUL-sniff did not fire but the
   content is 50 % NULs in one byte lane, return `file_encoding_unsupported` with
   `details: {hint: "utf-16-without-bom"}` and offer "Open as UTF-16LE/BE" as an explicit action.
6. **Legacy detection** `[VERIFIED docs.rs chardetng 1.0.0]`:
   `EncodingDetector::new(Iso2022JpDetection::Deny)` (this is a file, not email; ISO-2022-JP as a
   *guess* is a corruption risk), `feed(bytes, true)`,
   `guess(None, Utf8Detection::Allow)`. `Utf8Detection::Allow` is correct here — the browser rule that
   denies UTF-8 detection exists to keep the *web* from depending on it, not to make a file editor
   mis-decode UTF-8 (and step 3 already proved the bytes are not valid UTF-8, so the detector cannot
   return UTF-8 anyway).
7. **Decode** with the chosen encoding, `decode()` (BOM-sniffing variant, so the BOM resolves the
   actual encoding and is removed from the text), and **record `had_errors`**. A file with malformed
   bytes decodes with U+FFFD replacements; it opens with `lossy: true`.

**The read-only rule (E58).** A buffer is `writable` iff `lossy == false` **and** the encoding can
round-trip every scalar it contains. Legacy decoders produce Unicode the encoder may not map back
(e.g. a Windows-1252 byte that maps to a character with no CP1252 encoding, or any non-ASCII scalar
outside the encoding's repertoire); `encoding_rs::encode` replaces those with decimal numeric
character references `[VERIFIED docs.rs encoding_rs, `encode`: "unmappable characters replaced with
decimal numeric character references"]`, which is *silent content corruption* on save. So:

- `encoding_rs::encode(text) -> (Cow<[u8]>, actual, had_unmappable)`; if `had_unmappable`, the save is
  refused (`file_encoding_unmappable`, `details: {first_offset, encoding}`) and the UI offers
  **"Convert to UTF-8"** (an explicit, recorded action that changes `encoding` and rewrites the file).
- `lossy: true` buffers are **read-only** with a status-bar note ("file has invalid bytes; opened
  read-only") and a **Save As UTF-8 (repairs)** action. They never auto-save; G7-2's "no silent
  reload of a dirty buffer" has a sibling here: no silent re-encode of a buffer the engine could not
  read faithfully.
- A **legacy-encoded but losslessly decodable** file (the common case: Shift-JIS/CP1252 source files
  that are ASCII-compatible plus a few accented chars) is writable *in its own encoding*, because the
  encode round-trip is verified per save: encode, then **re-decode and compare to the text**; mismatch →
  refuse. That check is cheap relative to the write and is the only honest way to promise "no
  truncation, ever".
- **UTF-16 save is hand-written** (E59): `encoding_rs`'s output encoding for UTF-16 is UTF-8, so it
  has no UTF-16 encoder. `codedon-document` does `text.encode_utf16()` → LE/BE bytes, and re-emits the
  BOM if `bom` was set. Round-trip is exact for all well-formed UTF-16 (which the surrogate rule
  guarantees).

`DocumentMeta` (what the route returns and the UI keeps):

```rust
pub struct DocumentMeta {
    pub encoding: EncodingKind,     // Utf8 | Utf16Le | Utf16Be | Legacy(&'static Encoding name)
    pub bom: Option<Bom>,           // Utf8 | Utf16Le | Utf16Be
    pub eol: EolKind,               // Lf | CrLf | Cr | Mixed
    pub lossy: bool,                // decode produced U+FFFD
    pub writable: bool,             // lossless && mappable (provisional until first save)
    pub tier: Tier,                 // T1 | T2 | T3 (read-only viewer)
    pub base: FileStamp,            // mtime_ns, size, sha256 of the file bytes (see §3.4)
    pub line_index_ready: bool,     // false only for T3
}
```

**Why not `chardet`:** LGPL-3.0, absent from `deny.toml`'s allow-list, unmaintained since 2017.
**Why not `content_inspector`:** 2018, MIT/Apache but untouched; its binary sniff is already in step 5
and duplicating it risks two disagreeing answers.
**Why not "always UTF-8, lossy conversion on save":** that is what the previous editor did by refusing
files; it is a data-loss design, not a fallback.

### 3.4 Save and conflict: extending step 5's protocol (E61)

Step 5 already owns the correct primitive `[VERIFIED crates/core/src/boundary.rs]`: `write()` takes
`base_digest`, checks it **under the per-workspace write mutex**, honours `create` semantics, enforces
the secret policy, computes the digest of the bytes it will write, and writes atomically
(temp → `sync_all` → rename). The conflict code is `DigestConflict → file_conflict, 409`, already in
the closed vocabulary. Every read returns `meta.digest` of the returned content (and `null` when the
read was truncated — deliberate, because a prefix hash is not an identity).

What step 7 adds:

1. **Save request carries the *editor* representation plus the encoding decision**, and the engine
   encodes. `FileWriteRequest` v4:
   `{ workspace, path, text_utf8 (raw body for large files), encoding, bom, eol_map,
   base_digest, create }`. The digest compared is of the **encoded bytes**, so a save that changes
   encoding is a different file by definition and cannot be a `base_digest` match — the UI makes
   conversion an explicit action and re-reads after it.
2. **Five-outcome decision function** (`save::decide(disk: Option<FileStamp>, base: FileStamp,
   ours_hash... )`), each with one UI state:

   | engine answer | when | UI |
   | --- | --- | --- |
   | `ok` | disk digest == `base_digest` (or created) | clear dirty, new `base`, status-bar "saved", receipt log line |
   | `conflict_external` | disk digest ≠ `base_digest`, buffer clean | **auto-reload is allowed** (nothing to lose); announce "file reloaded" via `EditorView.announce` |
   | `conflict_external` | disk digest ≠ `base_digest`, buffer dirty | **no auto-merge, no auto-reload, no auto-overwrite**: dialog *Merge…* / *Reload (discard)* / *Overwrite (explicitly labelled)*; Merge opens the hunk view (§3.5) |
   | `conflict_base` | the engine no longer has the `base` it expected (stale stamp, e.g. after an engine restart or an out-of-band write it recorded) | re-read and re-present; never write |
   | `conflict_base`/`file_not_found` | disk missing | "file deleted on disk" — Save re-creates (explicit) or Save As |
   
   **How `conflict_base` is decidable:** it needs *engine-side* state, because "the base is stale"
   is not a fact about the disk alone. Step 7 adds a **bounded per-buffer session registry** in the
   engine (`document_id → { revision, base: FileStamp, last_served_digest }`, LRU, evicted on close) —
   the same shape as the LSP pool's bounds. A save whose `revision` is behind the registry's, or whose
   `base_digest` is not the one the engine last served, is `conflict_base`; a save whose base matches
   the served stamp but not the disk is `conflict_external`. On the wire both are **one code,
   `file_conflict` (409), with `details.kind ∈ {external, base, deleted}`** plus
   `{disk_digest, disk_mtime, served_digest}` — a closed enum in `details`, not three new error
   names, so the vocabulary does not grow and the UI still branches exhaustively.
3. **External-change detection before save.** The watcher already emits `file.changed` with a digest
   *when cheap* (step 5: ≤1 MiB and readable; rescans carry `digest: null`). So: digest present →
   compare to `base.digest`; digest absent → `stat` (mtime_ns + size) and, on a suspected change,
   a full read+digest. Any mismatch marks the tab `externally-changed` (a badge, not a reload). G7-2
   asserts this exact matrix with a fixture each.
4. **No truncation, ever** (E4's own rule): the write path takes the full text, and the 1 MiB cap is
   raised to the tier cap (§3.6); a save that exceeds the cap is refused with `file_too_large`
   *before* writing, never truncated to fit. The response's digest is the digest of the file bytes
   actually written, so "digest returned == bytes on disk" stays true (step 5's property).
5. **Draft journal integration (S4), with one format addition (E74).** The crash-draft header is
   UTF-8 JSON, so a **v2 header adds `encoding`, `bom`, `eol_map`** (and the existing base
   mtime/size/saved-sha256-prefix). Without them a recovered CRLF/Shift-JIS buffer would be saved with
   the wrong bytes the moment the user hits Save after a crash — the recovery path itself would break
   G7-4. The payload stays verbatim UTF-8 text; the caps (≤4 MiB payload, skip with
   `draft_skipped_oversize`) and the two-CRC framing are unchanged. Draft writes are driven by the
   shell on edit-idle (500 ms) and on hide/quit, as S4 specifies.
6. **Save latency budget.** The UI → shell → engine path for a 10 MB document is bytes, not JSON:
   `invoke` with a raw body (`InvokeBody::Raw`) is the supported shape `[VERIFIED docs.rs tauri 2.13.0
   `ipc::InvokeBody::{Json, Raw}`]`, and the step-6 measurement says a JSON number-array costs
   **1,080 ms and ~2,450 MiB page RSS for 50 MiB vs 112 ms raw** `[PAIR michalwolinski/tauri-vs-electron-ipc-memory]`.
   Step 7 therefore defines `document_save(workspace, path, meta, bytes: ArrayBuffer)` and
   `document_open(...) -> ArrayBuffer` and records their numbers in G7-4/G7-13.

### 3.5 Three-way merge: `similar`, structured regions, engine-side (E62)

The current release, **`similar` 3.2.1, ships a `merge` module** (whatever the 2.x line contained,
§4.2's `2.x` pin is stale) `[VERIFIED docs.rs similar 3.2.1, module merge]`:

> "Three-way, line-oriented text merging. A merge compares `base` to two descendants, conventionally
> called `ours` and `theirs`. Non-overlapping edits are combined automatically while overlapping,
> non-identical edits are retained as structured conflicts."
> `TextMerge::from_lines(base, ours, theirs)`; `merge.is_conflicted()`;
> `merge.regions() -> &[MergeRegion]`; `MergeResolution` per region; `ConflictStyle`; `TextMergeConfig`.

That is exactly the shape E1.2 asks for (*"returned as hunks the UI renders; a merge that cannot be
resolved automatically returns conflicts, never a guess"*), and it is better than `diffy::merge`'s
conflict-marker string because the UI needs **per-region accept/reject**, not a text blob to parse.

Design:

- `codedon-document::merge` exposes
  `merge3(base: &str, ours: &str, theirs: &str, cfg) -> MergeOutcome { regions: Vec<Region>, text: String, conflicted: bool }`
  where `Region` carries `{ resolution: Ours|Theirs|Both|Conflict, base_range, ours_range, theirs_range, lines }`
  in **byte offsets + line numbers**. The UI converts with `LineIndex` (§3.2); it never does string
  arithmetic on the text.
- **The engine computes; CM6 renders.** Two renderings: the hunk list in a diff panel (primary, works
  for any size), and `@codemirror/merge`'s view for bounded interactive resolution (§4.4).
- Budget: merge is `O(n log n)`-ish but pathological inputs exist (`similar` documents "very, very
  long" worst cases for diff and provides deadlines; whether `TextMergeConfig` exposes one is
  `[UNVERIFIED]`). Step 7 therefore imposes the budget **in our wrapper** — merge runs on the blocking
  pool behind a wall-clock budget (e.g. 150 ms) and a cancellation check — and on expiry the engine
  returns `MergeOutcome { conflicted: true, regions: coarse }`: a coarse conflict is honest ("the
  merge could not be computed precisely; showing the whole changed region"), a wrong merge is not.
- **Correction to §4.2:** the licence entry (`similar` `2.x`, "Apache-2.0 OR MIT") is wrong twice —
  3.2.1's SPDX is **`Apache-2.0`** and the crate is **not** in `[workspace.dependencies]` today. Both
  are allowed (Apache-2.0 is on the allow-list) but the document must say what is true.
- `diffy` stays a named fallback: if `similar::merge` fails on CJK/emoji boundary cases (line-oriented
  merging is line-oriented; a change *inside* a line that both sides touched is a conflict either way)
  the switch is one module.

### 3.6 Large files: the tiers are unreachable until the contract changes (E61)

E4's table (≤8 MiB / ≤400k lines = T1; 8–64 MiB or >400k = T2; >64 MiB = T3 viewer) is the product
decision. Step 5's caps are **1 MiB write, 1 MiB default read, 4 MiB hard read**
`[VERIFIED crates/core/src/boundary.rs `FsCaps::default`]`. Step 7 therefore needs three changes, all
in the engine/contract, none in CM6:

| need | today | step 7 |
| --- | --- | --- |
| open a 10 MB file | `GET /v1/files/read` clamps to 4 MiB and sets `truncated: true` with `digest: null` | `GET /v1/files/read` gains an explicit `max_bytes` up to **the tier cap** and a streamed/raw response; full-file digest computed while reading; `truncated` only for T3 windows |
| save a 10 MB file | `PUT /v1/files/write` body cap 4 MiB route / 1 MiB content, JSON string | raw-body write up to the tier cap (`DefaultBodyLimit::max` on that route only, axum-native), content length header checked against the tier cap before buffering |
| open a 70 MB file | refused | T3: `GET /v1/files/window?start_byte&max_bytes` (line-aligned, bounded), read-only viewer; "open as T2 (may be slow)" is an explicit warned action |

Constants (in `codedon-document::tier`, not scattered):

```
T1_MAX_BYTES   = 8 * 1024 * 1024
T1_MAX_LINES   = 400_000
T2_MAX_BYTES   = 64 * 1024 * 1024
T3_WINDOW_BYTES= 256 * 1024      // viewer window, line-aligned
```

The threshold set is benchmarked, not asserted: a CI perf job opens 10 MB/1 M-line fixtures and fails
when it regresses past the recorded budget (E4's own requirement). The webview-side consequence (a
10 MB document is ~20 MB of UTF-16 in the renderer, plus CM6's rope) is measured as heap in G7-13, not
waved away.

**Why `memmap2` is not the answer:** `unsafe` is forbidden outside the platform crate, and a truncated
mmap is SIGBUS. A bounded read + the line index is simpler and testable; the only case mmap would help
(T3 windows) is served by `File::read_at`/`read_exact` at line-aligned offsets in the engine.

### 3.7 Contract revision 4 (additive, one bump, re-blessed goldens)

Following the revision-3 precedent (step 5 §11.6), step 7 asks for **schema_revision 4**:

1. **`FileReadResponse`** gains `document: DocumentMeta` (encoding, bom, eol, lossy, writable, tier) and
   `content` becomes optional for the windowed route. `meta.digest` becomes non-null for any complete
   read up to the tier cap.
2. **`FileWriteRequest`** gains `encoding`, `bom`, `eol_map` (RLE array), and a raw-body form; response
   gains the new `FileMeta`/`DocumentMeta` after the write.
3. **`ErrorCode`** additions (closed vocabulary): `file_encoding_unmappable`, `invalid_utf16`,
   `file_tier_exceeded`. **No new conflict codes**: `file_conflict` stays single and gains
   `details.kind ∈ {external, base, deleted}` (§3.4), and a merge result is a **successful 200 body**
   (`{conflicted: bool, regions: [...]}`), not an error.
4. **New routes** (step 7 scope, all engine-side): `GET /v1/files/window` (T3),
   `POST /v1/documents/open` (read+decode+meta in one call — saves a round trip and keeps encoding
   decisions in Rust), `PUT /v1/documents/save` (raw body), `POST /v1/documents/merge` (base/ours/
   theirs sha + region result), `POST /v1/documents/convert` (explicit encoding change),
   `POST /v1/documents/close` (releases the per-buffer session registry entry), plus `draft_*` for S4
   recovery. `GET /v1/files/read`/`PUT /v1/files/write` stay for non-editor callers.
5. **New event type** `lsp.diagnostics` (added now so the step-7 fake LSP and the step-8 real pool share
   one shape; `EventTypeVocabulary` is closed, so this is a revision-4 line).
6. **`Hunk`/`FileDiff` stay as-is** — they are the review surface (step 8/agents), and this record
   adds `MergeRegion` rather than overloading `Hunk`.

The shell's generated bindings (`ts-rs`) make this a compile error until regenerated — the drift gate
doing its job (step-6 §10.3).

### 3.8 Tests (the Rust half of the gate)

- `position`: property tests (§3.2), plus a golden fixture set (CJK, emoji BMP/astral, CRLF, mixed EOL,
  lone surrogate, empty, no trailing newline, 4-byte scalar, combining marks) used by *both* Rust and
  the TS adapter tests so the two sides cannot drift.
- `encoding`: fixtures for UTF-8 ±BOM, UTF-16LE/BE ±BOM (write then read is byte-identical),
  CP1252/Shift-JIS samples (lossless writable), a malformed UTF-8 file (lossy → read-only), an
  unmappable scalar (save refused), BOM-less UTF-16 (refused with hint), a UTF-8 file that
  `chardetng` would guess wrong if consulted (asserts step 3 short-circuits detection).
- `save`: the five-outcome matrix against a real temp dir through `codedon-core` (not a mock), including
  "no side effect on any refusal" (mtime/size unchanged) — the step-5 style.
- `merge`: `similar::merge` over base/ours/theirs triples incl. insert/delete/adjacent-edit/identical
  changes/conflict; a CJK + emoji triple; a 10k-line triple under the time budget; the coarse fallback
  on budget expiry.
- `tier`: boundary values (8 MiB ±1, 400k ±1 lines, 64 MiB ±1) and the refuse-before-write property.

---

## 4. CodeMirror 6 in the webview

### 4.1 Package set, composition and the pin that matters (E70)

The step-6 pins are confirmed. Three details this pass adds:

1. **Do not use `codemirror`'s `basicSetup`.** Step 7 configures every extension explicitly because
   the T2 degradation (§4.8) is a `Compartment` swap, and `basicSetup` hides which extensions are in
   play. `codemirror` 6.0.2 is therefore not a dependency.
2. **`@codemirror/view` 6.44.0–6.44.2 are recent fixes to the two riskiest features.**
   `[VERIFIED package CHANGELOG]` 6.44.0: "Fix a bug that caused the bidirectional text handling to
   resolve isolates with an automatic direction when they should be left-to-right but also contain
   right-to-left text"; "Don't get stuck in composing state when the browser fails to fire a
   compositionend event"; plus a Safari tooltip-positioning fix. 6.44.1 fixed touch-cancel handling and
   Chrome-Android selection drags; 6.44.2 removed an accidentally enabled log call. The IME and bidi
   gates are testing code that changed **days** before this record.
3. **`@codemirror/merge` 6.13.0 added `deletedChunkMaxLines`** ("Avoid huge deleted chunks from
   slowing down a unified merge view by limiting the amount of lines rendered"), the option G7-9's
   performance case needs.

The exact extension stack (one `createEditorExtensions(config)` function, and the T2 variant):

```
// base (always)
lineNumbers(), highlightActiveLineGutter(), history({minDepth: 100}),
drawSelection(), dropCursor(), rectangularSelection(), crosshairCursor(),
highlightSpecialChars(), EditorState.allowMultipleSelections.of(true),
EditorState.tabSize, EditorState.lineSeparator, EditorState.readOnly (facet), EditorView.editable,
EditorView.contentAttributes, EditorView.editorAttributes, EditorView.cspNonce,
keymap.of([...defaultKeymap, ...historyKeymap, ...searchKeymap, ...foldKeymap, ...completionKeymap]),
search({top: true}), highlightSelectionMatches(),
// language (Compartments so T2 can drop it)
languageCompartment.of(languageExtensionFor(path)),
foldCompartment.of([codeFolding(), foldGutter()]),
// engine-backed (Compartments so a dead engine degrades, not crashes)
lintCompartment.of([lintGutter()]),                 // diagnostics pushed by setDiagnostics
completionCompartment.of(autocompletion({override: [engineCompletionSource]})),
// product
dirtyTracker (ViewPlugin), saveShortcuts, announceBridge, diagnosticsBadge, tierStatus
```

### 4.2 Wiring the webview to the document layer

- **Open**: `document_open(workspace, path)` → `ArrayBuffer` + `DocumentMeta`. Decode UTF-8 with
  `TextDecoder('utf-8', {fatal: false})` (the engine already decoded *from* the file's encoding; the
  transport is UTF-8 by definition). Create the state with `EditorState.lineSeparator.of(dominantEol)`
  and `EditorState.readOnly.of(!meta.writable || meta.tier == T3)` + `EditorView.editable.of(...)`.
  Use a **new `EditorState`/`EditorView`** when switching files (the System Guide: a full reset avoids
  carrying undo history), not `setState` reuse across documents.
- **Dirty**: a `ViewPlugin` watching `update.docChanged` sets `dirty = true`; a save sets the new
  `base` and clears it. Dirty state is *not* derived by comparing text (never scan the buffer).
- **Debounced engine calls**: `updateListener` → 500 ms idle (S4's own debounce) → `draft_write`
  (text + meta). `didChange` to LSP is coalesced separately (§4.10). No keystroke-path engine call for
  anything else.
- **Save**: snapshot `state.sliceDoc(0, undefined)` (this uses `lineBreak`, so terminators are
  preserved), `TextEncoder.encode` → `Uint8Array`, `validate_utf16`, then `document_save`. The save
  path is the only place the full text is read; it is not on the keystroke path (E3's rule).
- **Conflict**: apply the §3.4 state machine; on `ok`, dispatch nothing except a status effect and
  `EditorView.announce("saved")`; on `conflict_external` + dirty, open the conflict dialog without
  touching the buffer.
- **Read-only tiers**: set both facets, plus a `changeFilter` that returns `false` for user-event
  transactions in a lossy buffer (programmatic effects like diagnostics still pass), and a status note.

### 4.3 What CM6 owns, and the one correction to the step-6 record

- **Multi-cursor**: `EditorSelection.create` + `drawSelection()` + `allowMultipleSelections`
  (the System Guide states `drawSelection` *or similar* is required for multiple selections to be
  visible). Commands `addCursorAbove/Below`, `selectLine`, `selectNextOccurrence` — **which lives in
  `@codemirror/search`, not `@codemirror/commands`** `[VERIFIED @codemirror/search 6.7.3 `d.ts`
  exports; the step-6 record §6.5 lists it under `commands`]`. G7-7's 1,000-caret test must assert one
  `history` group (one undo) — CM6 handles this for a single transaction, and `isolateHistory` is the
  tool if a composition/IME case splits it.
- **Undo**: `history()` from `@codemirror/commands`; undo grouping is by transaction/time heuristics.
  The IME gate ("one undo step per committed composition") is a property of CM6's composition
  transaction; if a browser splits it, `isolateHistory("full")` on the composition annotation is the
  fix. Assert, do not assume.
- **Search**: `@codemirror/search` panel is the in-file search; workspace search is the engine's
  (`/v1/search`, step 8) and results enter through the same position mapping as LSP. Announce result
  counts (`EditorView.announce`).
- **Folding / brackets / indentation**: `@codemirror/language` + the language package. No custom
  parser (E2).
- **Diff**: `@codemirror/merge` is a *renderer* here (§4.4).

### 4.4 Merge rendering, `scanLimit`, and the synchronous-diff trap (E66)

`@codemirror/merge`'s diff runs **on the main thread and synchronously**; `DiffConfig.override` is a
*synchronous* `(a: string, b: string) => Change[]` `[VERIFIED @codemirror/merge 6.13.0 `d.ts`]`, so it
**cannot** call the engine (an `await` cannot be smuggled in). The default `scanLimit` is 500 lines
(`"By default, the merge view sets scanLimit to 500"` `[VERIFIED same d.ts]`), and `timeout` is the
other escape hatch.

Policy:

1. **Engine hunks are rendered as decorations** for the primary review/conflict surfaces. A custom
   extension maps `MergeRegion[]`/`Hunk[]` (byte/line ranges) → `Decoration.mark`/`line` classes, and
   accept/reject dispatches a `ChangeSet` computed from the region. This works at any file size and
   never runs a diff in the webview.
2. **`unifiedMergeView({original, diffConfig: {scanLimit: 16_000, timeout: 50}, ...})`** is used only
   for interactive resolution of a *bounded* input (the engine says it is under, say, 20k lines and
   under 200 hunks); `deletedChunkMaxLines` is set (6.13.0) so a huge deleted block cannot stall the
   view. Beyond the bound, the UI opens the hunk panel instead — "review the hunks in the diff panel"
   is a stated fallback, not a frozen editor.
3. Two rendering modes as the step-6 record said: inline (`unifiedMergeView`) is the default for
   "changed on disk while you were editing" and agent-edit review; `MergeView` (two editors) is the
   explicit compare screen.
4. **Never** run `Chunk.build` on a 10 MB pair during typing: merge-view construction is user-initiated
   and its result is cached per (base, theirs, ours) digest triple.

### 4.5 IME: what CM6 does, what the webview does, what must be recorded (E70)

CM6 composes through the contenteditable's native `composition*` events; the browser/webview hosts the
OS IME (IMM32/TSF via WebView2, `NSTextInputClient` via WKWebView). The failure modes are platform and
CM6-version specific — the project's issue history is the evidence:

- CM6 has had a steady stream of IME defects: Chinese composition deleting preceding text (2026-03),
  composition at syntax-highlight boundaries garbling content (2025-12), composition inside brackets
  (2026-03), a `compositionstart` not firing (2024-06) `[PAIR github.com/codemirror/dev issues #1684,
  #1650, #1688, #1396/#1399 — titles/dates]`. All are closed, which is the point: **pin exactly and
  record the version in the gate evidence**, because an IME regression is a version event.
- `view` 6.44.0's "Don't get stuck in composing state when the browser fails to fire a compositionend
  event" is precisely the class of bug that would fail G7-5 silently.
- Our own keymap must not interpret `keydown` during composition; CM6 defers, and the gate asserts it
  (typing a shortcut-like key inside an active composition must not trigger the command).
- IME + multi-cursor: composition applies to the primary range; assert secondary carets are untouched
  and text is not duplicated.

**Test approach** (§6.3 has the harness detail): Chromium/WebView2 can be driven into a *real*
composition session through CDP `Input.imeSetComposition` / `imeCommitComposition` (experimental,
Chromium-only) `[PAIR chromium devtools protocol `browser_protocol.pdl`: "This method sets the current
candidate text for IME. Use imeCommitComposition to commit the final text. Use imeSetComposition with
empty string as text to cancel composition."]` — that exercises CM6's composition path end-to-end, but
it does **not** exercise the OS candidate window. WKWebView has no CDP and WebDriver cannot synthesize
IME composition, so the macOS IME gate is a **recorded manual session** on real hardware (event trace
written by a debug-only command + screen capture), which is exactly what the architecture's gate text
says ("recorded event trace / manual script").

### 4.6 Bidi

- `EditorView.bidiSpans(line)` returns the line's visual spans in the editor's text direction
  `[VERIFIED @codemirror/view `d.ts`]`; CM6 maps caret/selection between logical and visual internally.
- `EditorView.perLineTextDirection.of(true)` makes CM6 read each rendered line's direction separately
  `[VERIFIED same `d.ts`]` — required for mixed-direction files (an RTL line inside an LTR document);
  the default assumes one direction for the whole document. This is the concrete setting the step-6
  record described but did not name.
- Decorations that add `unicode-bidi: isolate` must be registered through
  `EditorView.bidiIsolatedRanges` + `MarkDecorationSpec.bidiIsolate` or CM6 computes the wrong order
  `[VERIFIED same `d.ts`]`. Step 7 has none by default; the rule exists so a later decoration (inline
  diff, search highlight) cannot break bidi silently.
- G7-6 is behavioural: mixed Arabic/Hebrew/English fixture; for logical column N, `coordsAtPos` lands
  inside the expected visual span computed from `bidiSpans`; selection paints both directions. The
  harness uses `bidiSpans` to compute expectations — product code does not.
- 6.44.0's isolate fix (§4.1) is why the pin is part of the bidi gate's evidence.

### 4.7 Accessibility: the editor surface

- The editing element is a real `contenteditable`, so the accessibility tree is the browser's normal
  editable-text tree, exposed by WebView2 (UIA) and WKWebView (NSAccessibility). That is the property
  Monaco's paged-text mode trades away and the reason CM6 was chosen.
- **`EditorView.announce`** (`StateEffect<string>` → a visually hidden `aria-live="polite"` element)
  must fire for: search next/previous + result count, go-to-line, diagnostic count change, conflict /
  merge hunk navigation, "file reloaded", "saved", and read-only refusal `[VERIFIED @codemirror/view
  `d.ts`]`. A missing announce is a G7-8 failure, not polish.
- **Names**: `EditorView.contentAttributes` (editable element) and `editorAttributes` (wrapper) set
  `aria-label`/`aria-describedby` (file path, dirty state, encoding, tier note). Do not override the
  `role=textbox` semantics CM6 establishes.
- **Keyboard trap**: `EditorView.setTabFocusMode()` lets Tab move focus instead of inserting — CM6
  exposes it for exactly "prevent trapping keyboard users in your editor"
  `[VERIFIED @codemirror/view `d.ts`]`. The app's own tab handling must never swallow Tab; a
  keyboard-only journey (open → find → replace → next diagnostic → go to line → fold → save → conflict
  dialog) is a G7-8 checklist item.
- **Contrast/target size** are the app's tokens (step-6 §5.6/§8), not CM6's; axe on the editor surface
  is asserted zero on the packaged build.

### 4.8 Performance patterns and the traps

What CM6 guarantees `[VERIFIED codemirror.net/docs/guide, "Viewport"]`: only the visible part plus a
margin is rendered; `viewport.from/to` is that range; `visibleRanges` excludes unwrapped-long-line and
folded content; coordinates for unrendered positions do not work. What still scales with file size:
the rope/`Text` memory, the line index, Lezer parsing, whole-document decorations, search indexing, and
the merge diff.

Rules step 7 must encode:

1. **Never `forceParsing` on the keystroke path.** `forceParsing(view, upto, timeout)` exists for
   scroll/idle catch-up; the reported failure mode is a real freeze — a user reports ~3 minutes on a
   3M-line document `[PAIR discuss.codemirror.net/t/5569]`. The editor's own guidance is that eager
   parsing of a huge document wastes CPU by design; parse around the viewport first, on idle.
2. **Bounded height is a layout requirement.** In dev the editor must live in a flex/grid container
   with a real height (or `max-height`); a CM6 editor growing to content height in a 1M-word document
   is the documented "gigantic text file" pathology (issue #703: crashes/slow pastes until
   `.cm-editor { max-height: 1200px }` was set; the specific regression was fixed, the sizing rule
   remains the design requirement) `[PAIR github.com/codemirror/dev/issues/703]`.
3. **T2 degradation is a `Compartment` swap**, not a rebuild: reconfigure language/fold/heavy
   decorations off, keep line numbers, search panel and history, show the status note. `EditorState`
   is reused so the viewport, selection and undo history survive.
4. **No whole-file scans on keystroke**: symbol lists, format-on-save, whole-file replace preview, dirty
   comparison — all engine calls with a pending state (E3).
5. **Bundle discipline**: the editor chunk is lazy (step-6 measured 1,012,855 B raw / 301,575 B gzip for
   CM6 + xterm together, so it must not be in the initial route), `language-data` loads grammars on
   demand, and `legacy-modes` must be imported per mode (`@codemirror/legacy-modes/mode/…`), never the
   barrel — 102 mode modules plus the helper in one chunk is the failure G7-12 tests for.
6. **CSP**: `EditorView.cspNonce` must carry the shell's nonce (step-6 §5.6/E47); a packaged-build CSP
   test with the editor mounted is G7-11.
7. **Parse stalls**: the "syntax highlighting disappears when scrolling fast on large documents"
   symptom is real and is handled by the scroll/idle parse catch-up, not by eager parsing
   `[PAIR discuss.codemirror.net/t/5569]`.

### 4.9 What CM6 gives for free, and what step 7 must still build

| capability | owner | note |
| --- | --- | --- |
| viewport rendering, IME, bidi, multi-cursor, undo, folding, brackets, indent | CM6 | product code only configures |
| search panel / replace / selection matches | CM6 (`@codemirror/search`) | workspace search is the engine's |
| diff/merge *view* | CM6 (`@codemirror/merge`) | diff *computation* is Rust |
| completion *UI* | CM6 (`@codemirror/autocomplete`) | sources are engine commands |
| diagnostics *UI* | CM6 (`@codemirror/lint`) | server `publishDiagnostics` is the engine's |
| save/conflict state machine, encoding/EOL, merge inputs, tiers, drafts | **step 7 (Rust + view-models)** | the actual subject of this document |
| tab model, dirty semantics, external-change badge, read-only refusal UX | **step 7 (view-models)** | framework-free TS, tested in Vitest |

### 4.10 LSP seam: transport, positions, adapters (E63, E64, E65)

**The decision:** the engine remains the LSP client (E5). The webview talks to the engine through the
**already-decided two-hop seam** — a typed Tauri command per request, and the step-5 SSE ring for
server-initiated pushes. No protocol framing enters TypeScript.

Transport options, evaluated against what exists:

| option | verdict | why |
| --- | --- | --- |
| **WebSocket** to the engine | rejected | the engine has no `ws`: axum is pinned with `http1,json,query,tokio,original-uri,matched-path,tracing` and no `ws` feature `[VERIFIED Cargo.toml]`; a WS route is a third transport, a second auth/CSRF path, and step-6 already rejected a loopback WS for terminal bytes (§3.4) |
| **SSE** for requests | impossible by shape | SSE is server→client only; it is exactly right for `publishDiagnostics`, wrong for request/response |
| **HTTP JSON-RPC POST** (generic) | rejected | a generic "post this LSP method" command is the escape hatch step-6 §10.4 forbids; the engine's route/error vocabulary must stay closed |
| **Tauri IPC carrying JSON-RPC** | rejected | that is `@codemirror/lsp-client`'s model and puts protocol state in the webview (E5); also no typed error mapping |
| **typed commands + SSE pushes** | **chosen** | `lsp_complete`, `lsp_hover`, `lsp_signature`, `lsp_rename_preview`, `lsp_apply_edit(plan_id)`, `lsp_format_preview`; diagnostics arrive as `lsp.diagnostics` SSE events (the event type is added by contract revision 4, §3.7; the real server pool arrives at step 8) and are applied with `setDiagnostics(state, diags)` |

**Position encoding (E63).** CM6 offsets are UTF-16 code units, and LSP's default `positionEncoding`
is UTF-16 — "Character offsets count UTF-16 code units. This is the default and must always be
supported by servers" `[VERIFIED docs.rs lsp-types 0.97 `PositionEncodingKind::UTF16`]`. So:

- **UI ↔ engine: UTF-16** `{line, character}` + the `LineIndex` on the Rust side (§3.2). The UI never
  converts to bytes and never counts UTF-8.
- **engine ↔ server:** advertise `general.positionEncodings: ["utf-16"]` (client capability, LSP 3.17,
  supported by `lsp-types` 0.97) and use the server's chosen `positionEncoding` from
  `InitializeResult.capabilities`; if a server insists on `utf-8`, the **engine** translates once
  (it has the bytes), not the UI. One translation point, tested with `--fake-lsp` in step 8.
- This is also why `@codemirror/lsp-client` would have been tempting — it does the UTF-16↔offset
  conversion for you (`LSPPlugin.toPosition/fromPosition`) — and why rejecting it costs one small
  adapter instead: `toEnginePosition(state, offset)` is `state.doc.lineAt(offset)` + two lengths.

**CM6 adapters to implement** (in `src/lib/editor/lsp/`, framework-free):

| CM6 hook | engine call | must-do |
| --- | --- | --- |
| `autocompletion({override: [engineCompletionSource]})` | `lsp_complete(document_id, position, trigger_char)` | coalesce per keystroke; abort the in-flight request on a new keystroke (`AbortController` → shell `lsp_cancel`); map the server's `textEdit`/`insertText` ranges into `Completion.from/to` via `CompletionResult.update`/`map`; set `validFor` from the request prefix; never re-request the whole list on every keystroke (`filter` stays client-side) |
| `linter` **not** used for server diagnostics | — | server diagnostics are pushed, so use `setDiagnostics` in a state field — `linter()` implies a *pull* source and would re-request on every doc change |
| `hoverTooltip` | `lsp_hover(document_id, position)` | render markdown in a React popover; **never** inject server HTML (`dangerouslySetInnerHTML` banned); 300 ms default hover time kept |
| signature help tooltip | `lsp_signature` | |
| rename / code action | `lsp_rename_preview` → `lsp_apply_edit(plan_id)` | apply happens in the engine under the edit-safety rules; the UI only shows a preview and calls the plan id (step 8's `base_sha256` enforcement) |
| references / go-to-definition | `lsp_references` / `lsp_definition` | results are `Position`s mapped by `LineIndex`; jumping to another file goes through the tab view-model |
| diagnostics | SSE `lsp.diagnostics` | `setDiagnostics(state, diags)`; severity → gutter/panel; count changes announced; stale diagnostics are cleared per document version |

**Latency budget.** Two hops: keystroke → engine → server → engine → shell → `invoke` resolve → CM6
paints. G7-10's measurable form (from the step-6 gate) is **p95 ≤120 ms with the step-7 `--fake-lsp`
double**, plus "in-flight aborts" and "no whole-file scan on the keystroke path" (profiler marker).
If it fails: a shell-side completion cache + prefix prefetch, **not** moving the client (E5 falsifier).

**Revisit conditions for `@codemirror/lsp-client`** (so the rejection is falsifiable): (a) the engine's
LSP pool is ever removed in favour of a single browser-side client (it will not be — E5); (b) the
product needs LSP features the package has and we would otherwise hand-roll *and* a browser transport
already exists (no — the engine token never enters JS); (c) step 8's fake-LSP adapter costs more than
~300 lines of CM6 glue (possible; still a wiring cost, not an architecture change).

---

## 5. Language coverage and syntax highlighting

### 5.1 Lezer first, legacy modes second, plain text always (E73)

- **Tier-1 (shipped, statically imported): 26 packages** (§2.1) covering JavaScript/TypeScript/JSX/TSX,
  Markdown, Python, Rust, JSON, HTML, CSS, C/C++, Java, Go, SQL, XML, PHP, YAML, Sass/SCSS, LESS,
  Liquid, WebAssembly text, Angular templates, Vue, Jinja, Lezer grammar. These give incremental
  parsing, folding, indentation, bracket matching and structure.
- **Long tail: `@codemirror/language-data` 6.5.2, 143 languages** `[MEASURED: 143 `name:` entries in
  the package's `dist/index.js`]` — the step-6 record says "~120"; the verified number is 143. It
  dynamic-imports per language (Lezer where available, `legacy-modes` otherwise).
- **`@codemirror/legacy-modes` 6.5.5: 102 StreamLanguage mode modules** `[MEASURED: 103 `.js` files
  under `mode/` per the unpkg file list, one of which is the shared `simple-mode` helper]`. Highlighting
  + bracket matching, **not** incremental structure.
  That is the accepted staged answer (E2's falsifier — a required language with neither a Lezer nor a
  reasonable tree-sitter grammar — does not fire for the shipped set).
- **Plain text is the fallback for everything else** and for T2 degradation: no language extension, no
  fold gutter, no decorations. Never "no highlighting" *and* no line numbers.

### 5.2 tree-sitter WASM vs Lezer vs Shiki (rejected, with numbers)

| option | editor fit | verdict |
| --- | --- | --- |
| Lezer (`@codemirror/lang-*`) | incremental, integrated with folding/indent/brackets, MIT | **chosen**: one parser, one AST, no extra runtime |
| tree-sitter via WASM (`web-tree-sitter` 0.27.2 MIT, `@vscode/tree-sitter-wasm` 0.3.1 MIT) | a second parser runtime for colour only; grammar pack + `.wasm` assets + init cost; CM6 already parses with Lezer | rejected; **kept for the index** (step 8, native `tree-sitter` 0.27.2) where symbols are the product |
| Shiki / `@shikijs/core` 4.6.0 (MIT) | TextMate grammars + no incremental parse; correct for static documents/agent transcripts | rejected for the editor; potentially useful for a markdown preview surface later |
| Rust highlighter (`rune-highlights`, vendored MIT) | the old renderer's engine; E2 rejects a second parse per keystroke across a process boundary | rejected |

### 5.3 Grammar churn is a recorded upgrade

Every `@codemirror/lang-*` and `@lezer/*` pin is exact and recorded in `THIRD_PARTY-WEB.md` at step 6;
an upgrade is a diff-visible change with a highlighting fixture per language (golden: N lines of that
language produce the expected token stream). This is the same policy as Rust deps, applied to grammars
— a grammar bump can change folding and indentation behaviour, not just colours.

---

## 6. Accessibility testing

### 6.1 Layers (what each layer can and cannot prove)

| layer | tool | proves | cannot prove |
| --- | --- | --- | --- |
| structural | Playwright `toMatchAriaSnapshot()` / `page.ariaSnapshot()` | roles, names, attributes, tree shape of the editor surface and the conflict dialog | that a screen reader can edit a line |
| automated | `@axe-core/playwright` 4.14.1 (dev-only, MPL-2.0 exception) | zero violations on the editor + dialogs in a real browser | AT usability |
| manual | NVDA 2026.x + Narrator on Windows 11; VoiceOver on macOS 15+ | the written edit script completes unaided | reproducible in CI |
| keyboard | Playwright keyboard-only journeys + the G7-8 checklist | every editor action reachable without a pointer | pointer-precision behaviours |

Playwright's aria snapshots are templates, not full serialisations: partial matching by omission,
`/children: contain|equal|deep-equal`, regex names, and separate `.aria.yml` files
`[PAIR playwright.dev/docs/aria-snapshots]`. Policy from step-6 §8.2 carries over: **snapshots are
reviewed, never blindly re-blessed**; a lost role/name is a regression, not a snapshot update.

### 6.2 The written edit script (G7-8), concrete

Each step asserts an `EditorView.announce` message where it changes context:

1. Open a 200-line file with CJK + emoji lines; confirm the editor is announced as a text box with the
   file name and dirty state.
2. Arrow to a known line, insert text, undo (one undo step), redo.
3. Ctrl-F, type a term, Enter/Shift-Enter through results — **announce**: "match 3 of 17".
4. Go to line 150 — **announce**: "line 150".
5. Jump to the next diagnostic — **announce**: "diagnostic 2 of 4, warning".
6. Trigger an external change → reload — **announce**: "file reloaded".
7. Trigger a save conflict → dialog is reachable, its buttons are named, Escape cancels without
   writing.
8. Tab moves focus out of the editor (tab-focus mode), Shift-Tab back in.

The script is stored under `docs/evidence/step7/a11y/` with AT version, OS build, build hash and the
recording; a failure names the step.

### 6.3 IME harness

- **WebView2/Chromium path (automated)**: Playwright launches the web UI (or the packaged app via
  WDIO), attaches a CDP session (`context.newCDPSession(page)`), and drives
  `Input.imeSetComposition` (set preedit, with `selectionStart`/`selectionEnd`/`replacement*`) and
  `Input.imeCommitComposition`; assert the committed text, the `composition*` event order recorded by a
  debug-only listener, one undo step, and untouched secondary carets. This is Chromium-only by
  construction.
- **WKWebView path (manual, recorded)**: a debug-only command writes a `composition` event log
  (start/update/end with data lengths) to a file while the tester composes Japanese/Chinese/Korean in
  the packaged macOS build; the log + screen capture + the candidate-window-at-caret check are the
  evidence. No automation is claimed.
- **Cross-OS language coverage**: Japanese (both IMEs), Chinese (Pinyin on Windows, Pinyin/Zhuyin on
  macOS), Korean (Hangul jamo composition) — the three composition models that break differently.
- **Deterministic unit-level complement**: dispatch synthetic `compositionstart/update/end` events in
  the Vitest browser test to assert our keymap defers and CM6 produces one transaction. This is a
  regression guard, **not** a substitute for the gate.

### 6.4 Bidi harness

Fixture file: interleaved Arabic, Hebrew and English lines plus a mixed line, with a test helper that
uses `view.bidiSpans(line)` to compute the visual span for a logical column, then asserts
`coordsAtPos(pos).left/right` lies inside it. Both directions, plus selection painting (`drawSelection`
rectangles) and cursor motion (`moveByChar` visual order) at the direction boundary.

---

## 7. Testing and the measurement harness

### 7.1 The split (E72)

| subject | environment | why |
| --- | --- | --- |
| `codedon-document` (Rust) | `cargo test` + `proptest` | pure functions, no fs |
| engine document routes | `tower::ServiceExt::oneshot` + real temp dirs + the real binary | step-5's pattern; fs behaviour is not mockable |
| TS view-models (tabs, dirty, conflict state machine, save queue, position adapters) | **Vitest node** | framework-free, no DOM |
| CM6 extensions (decorations, completion adapter, diagnostics field, announce bridge, bidi helpers) | **Vitest browser** (`@vitest/browser` 5.1.2 + `@vitest/browser-playwright`) | CM6 view code needs layout; jsdom has none |
| whole-editor journeys, a11y, perf, CSP, conflict dialogs | **Playwright 1.65.2** | real WebView-class engines, aria snapshots, axe |
| packaged app (macOS IME, first-paint, heap) | **WDIO 10 + `@wdio/tauri-service` 1.5.1** | the only automation in WKWebView |

**Why not jsdom for CM6 view code:** jsdom has no layout engine — `getBoundingClientRect`/
`getClientRects` return zeros — and CM6's viewport, measurement phase, `coordsAtPos` and scroll logic
are all geometry. CM6's own repository has no jsdom test harness: its issue tracker carries three
jsdom/Jest/server-rendering/plugin-testing threads (`#49`, `#51`, `#994`) and none establishes a
supported jsdom path `[PAIR github.com/codemirror/dev issues #49, #51, #994]`. `@codemirror/state`
(transactions, changes, selection, position mapping) runs in node and *is* tested there. This is a
correction to any plan that says "test the editor in jsdom".

### 7.2 Fixtures (shared, one corpus)

`fixtures/editor/` — each with an expected `DocumentMeta` and sha256:

| fixture | what it pins |
| --- | --- |
| `ascii-1k.txt`, `ascii-50k.txt` (50k lines) | T1 baseline, first paint, keystroke p95 |
| `cjk-50k.txt` | UTF-16 width vs byte width, IME cursor placement |
| `emoji-bmp-astral.txt` | surrogate pairs: refusal, mapping, save identity |
| `crlf-10k.txt`, `mixed-eol.txt`, `cr-only.txt` | EOL run-map + byte-identical save |
| `utf16le-bom.txt`, `utf16be-bom.txt` | hand-written encoder + BOM re-emit |
| `cp1252.txt`, `shiftjis.txt` | legacy lossless writable (save in its own encoding) |
| `invalid-utf8.bin` | lossy → read-only |
| `bomless-utf16.bin` | refused with hint |
| `large-10mb.txt` (10 MB), `large-70mb.txt` | T2 open/degrade/save, T3 window |
| `bidi-mixed.txt` | bidi span assertions |
| `conflict-base.txt` / `conflict-disk.txt` / `conflict-ours.txt` | merge triples, resolvable + conflicting |

### 7.3 Vitest/Playwright determinism

Same rule as G7-14: the suites run 20 consecutive times with zero flakes. Flake sources to design out:
animations (reduced motion), focus timing (`EditorView.focus()` vs a rAF), `ResizeObserver` races
(measure with `requestMeasure` + a settled promise), and font loading (self-hosted, preloaded, no
network).

### 7.4 Performance harness (E71) — how a 16 ms p95 is actually measured

The budget (G7-3): first paint ≤300 ms for 50k lines; **p95 keystroke→paint ≤16 ms**; scroll ≥55 fps.
The instruments:

- **In-app marks.** A `ViewPlugin` (debug build only) records `performance.mark` on
  `update.docChanged` (input transaction) and a `requestAnimationFrame` callback after the measure/write
  cycle, then a second rAF to bracket the paint; the delta is the sample. Samples are exported as JSON
  via a test-only command. This is the primary instrument because it measures *this* editor's path,
  not a generic browser metric.
- **Long tasks**: `PerformanceObserver` for `longtask` (Chrome/WebView2) and a fallback rAF-gap
  detector; **no long animation frame (LoAF) dependency** — LoAF is experimental and not Baseline
  `[VERIFIED MDN]`, so it cannot be the cross-OS instrument.
- **Why not the Event Timing API as the source of truth**: `duration` is "rounded to the nearest 8ms"
  and entries are only buffered at ≥104 ms (`durationThreshold` does not change buffering)
  `[VERIFIED MDN PerformanceEventTiming]`. An 8 ms quantum cannot resolve a 16 ms budget, and the
  104 ms buffer hides exactly the samples the gate cares about. Event Timing is kept as a **secondary,
  corruption-proof cross-check on WebView2 only** (it measures real user-input latency including
  browser scheduling, which our rAF marks cannot see).
- **Scroll**: rAF-timed drops over a scripted wheel/`scrollTop` sweep; p95 frame time and dropped-frame
  count.
- **Open/first paint**: navigation → first contentful paint (`PerformancePaintTiming`) → editor
  `requestMeasure` completion; the packaged build, cold cache, on the mid-tier reference machine.
- **Heap**: WKWebView/WebView2 memory via WDIO (macOS `task_info`, Windows process counters), recorded
  before/after open, after save, and across 100 open/close cycles (G7-13).
- **No measurement claim is inherited from another machine.** Every number in the step-7 evidence file
  names the host, build hash, fixture and percentile method.

---

## 8. The step-7 gate (the measurable form)

The architecture's step-7 gate (§14) is the baseline; this is its measurable form. It **keeps every
one of the step-6 record's §12 G7-1…G7-14 and adds three (G7-15…G7-17); where that text was less
specific, the stricter form here wins** — most visibly, G7-4/G7-15 now assert byte-identity for mixed
EOL, UTF-16 and legacy encodings, which the original one-line gate could not express. All on
Windows 11 and macOS 15+, packaged build, recorded under `docs/evidence/step7/` with numbers.

| # | gate | threshold / evidence | changed by this record |
| --- | --- | --- | --- |
| G7-1 | Position mapping (Rust) | `proptest` round-trips over the §7.2 corpus: `Position{line,utf16_col} ↔ ByteOffset ↔ CharIndex`; a surrogate-pair split is **refused**, not clamped; `EolMap` serialisation is byte-identical; `LineIndex` incremental == full rebuild | **extended**: EOL map + lone-surrogate refusal are new sub-cases |
| G7-2 | Save/conflict matrix | `ok`, `conflict_external` (clean → auto-reload + announce; dirty → Merge / Reload(discard) / Overwrite(explicit)), `conflict_base` (re-read), `file_not_found` (recreate explicit), three-way merge regions; **no auto-overwrite of an externally changed file; no silent reload of a dirty buffer; no silent re-encode of a lossy/legacy buffer**; each path has a test and a receipt-style log line | **extended**: lossy/legacy read-only rule (E58) and `invalid_utf16` refusal |
| G7-3 | 50k-line document | first paint ≤300 ms; p95 keystroke→paint ≤16 ms (in-app rAF marks, §7.4); scroll ≥55 fps; mid-tier reference machine, packaged | measurement *method* fixed (Event Timing is unusable, E71) |
| G7-4 | 10 MB file | opens ≤1.5 s; no layout stall >100 ms; T2 note visible; **save round-trip byte-identical for UTF-8, UTF-16 and mixed-EOL fixtures** (sha256 of file before/after); heap recorded; **refused before writing** if over the tier cap (never truncated) | **extended**: byte-identity is asserted for mixed EOL and UTF-16, which the old text could not do |
| G7-5 | IME | Japanese + Chinese + Korean on both OSes: candidate window at the caret, marked text, commit/cancel, one undo step, secondary carets untouched. WebView2: CDP `imeSetComposition` trace + assertions; WKWebView: recorded manual session (event log + capture) | **method fixed** (CDP for Chromium; macOS is manual-recorded, not Playwright) |
| G7-6 | Bidi | mixed Arabic/Hebrew/English fixture: caret at logical column N lands in the expected visual span (computed from `bidiSpans`), selection paints both directions, `perLineTextDirection` on | **extended**: the facet is named |
| G7-7 | Multi-cursor | 1,000 carets, one edit, one undo, no dropped frames; box selection on shared lines, CRLF and CJK | unchanged (note `selectNextOccurrence` is in `@codemirror/search`) |
| G7-8 | Screen-reader editing + keyboard-only | NVDA + VoiceOver complete the §6.2 script unaided on a real build; `announce` fires for each listed transition; aria snapshot + axe zero; every action reachable via keyboard; Tab is not trapped | **extended**: the script is enumerated; announce list is explicit |
| G7-9 | Diff/merge | Rust hunk/region rendering; a 10k-line/200-hunk diff renders without a long task >100 ms; `scanLimit` set explicitly; `deletedChunkMaxLines` set; conflict resolution applies exactly the chosen regions; merge budget expiry falls back to coarse regions, never a hang | **extended**: the synchronous `override` trap and the coarse fallback |
| G7-10 | Completion through two hops (stub LSP) | p95 ≤120 ms keystroke→list painted with `--fake-lsp`; in-flight request aborts on a new keystroke; no whole-file scan on the keystroke path (profiler marker); positions are UTF-16 and a CJK/emoji completion inserts at the right offset | **extended**: UTF-16 position correctness |
| G7-11 | CSP with the editor mounted | packaged build: zero CSP violations, `cspNonce` applied, none after theme change / language switch / merge view open | unchanged |
| G7-12 | Bundle discipline | initial route excludes editor chunk; language packs dynamic; **no `legacy-modes` barrel import** (102 mode modules + helper); `language-data` reported as a lazy chunk | unchanged |
| G7-13 | Editor memory | 50k-line and T2 (10 MB): heap recorded; T2 under the agreed budget vs the 350 MB idle-RSS target; no leak over 100 open/close cycles; **raw-body save/open** (not JSON arrays) verified by payload type | **extended**: raw-transfer assertion |
| G7-14 | Determinism | 20 consecutive runs, zero flakes | unchanged |
| **G7-15** | **Encoding round-trip** | for every §7.2 encoding fixture: open → save without edits is **byte-identical** (sha256), the legacy save re-decode check passes, lossy fixtures are read-only and produce **no** write, BOM is re-emitted, UTF-16 LE/BE round-trips | **new** (E58/E59) |
| **G7-16** | **Draft recovery** | kill the app mid-edit; relaunch: recovery restores text **and** encoding/EOL and the post-recovery save is byte-identical to pre-kill disk bytes + typed text; a torn record is discarded whole, not partially restored | **new** (E74) |
| **G7-17** | **Tier refusal** | 70 MB file: T3 window opens read-only; "open as T2" is explicit/warned; a save over the cap is refused **before** any temp file is created (mtime/size unchanged); no code path truncates | **new** (E61) |

**What this gate deliberately does not prove:** real LSP behaviour (step 8; step 7 proves the adapter
with a fake), the T3 viewer's full search/perf behaviour (later), terminal behaviour (step 9), the full
ten screen-reader journeys (G-6 spans shell + editor + terminal; step 7 owns the editor journeys), or
packaging/signing (step 12).

---

## 9. Risks (each with a falsifier)

| # | risk | P | impact | mitigation | falsifier |
| --- | --- | --- | --- | --- | --- |
| R7-1 | **External change / save race loses work** (watcher latency, rescan without digest, engine restart) | medium | critical (data loss) | digest-or-stat detection before save; `base_digest` compared under the engine's write lock; five-outcome matrix; drafts on edit-idle; **no auto-overwrite, no silent reload**; G7-2/G7-16 | a test that an externally changed file is overwritten without the dialog; a save that succeeds with a stale base |
| R7-2 | **Encoding round-trip corrupts a file** (lossy decode, unmappable encode, UTF-16 hand-encoder bug, BOM lost) | medium | critical (data loss) | `writable` rule + re-decode-after-encode check + refuse-not-replace + bytes sha256 in G7-4/G7-15; UTF-16 fixtures both endians | any fixture whose post-save sha256 differs; a legacy file whose save contains `&#…;` |
| R7-3 | **The 1 MiB/4 MiB caps stay and "large files" is a lie** (contract revision postponed) | medium | high (product promise) | contract revision 4 in step 7 (§3.7); G7-17 fails if the route still refuses; raise caps only with the streamed read + raw-body write shape | a 10 MB open returning `truncated: true`; a 10 MB save returning `file_too_large` |
| R7-4 | **IME regression in a pinned CM6 version** (composition stuck, text garbled at decoration boundaries) | medium | high (IDE quality) | exact pin, recorded CHANGELOG evidence, G7-5 on real hardware both OSes, debug composition log | an IME composition that duplicates or drops text; a stuck candidate state |
| R7-5 | **Bidi selection/caret bug** in mixed files or with decorations that break line order | medium | high (correctness) | `perLineTextDirection`, `bidiIsolatedRanges` discipline, G7-6 written before the feature, `bidiSpans`-computed expectations | a caret landing outside the expected visual span; selection rectangles reversed |
| R7-6 | **The 10 MB tier is a memory event/leak** (webview heap grows, tabs leak) | medium | high (crashes) | T2 `Compartment` degradation, one editor per tab destroyed on close, heap recorded, 100-cycle test, T3 viewer above 64 MiB | heap growth after close; an OOM in the 10 MB fixture; `EditorView.destroy` not called |
| R7-7 | **Merge is slow or wrong** (`scanLimit` default, synchronous main-thread diff, budget-less `similar`) | medium | high (freeze) | engine-computed regions + decoration rendering; merge view only on bounded inputs with explicit `scanLimit`/`timeout`/`deletedChunkMaxLines`; merge budget → coarse fallback | a merge view over a 50k-line file freezing the UI; a resolution applying hunks the user did not accept |
| R7-8 | **Merged-but-unverified UTF-16 position mapping** (the bug the old editor had) | medium | high (LSP lands in the wrong place) | one `LineIndex`, one UTF-16 boundary, shared fixtures in Rust and TS, G7-10's CJK completion case, `--fake-lsp` in step 8 | a completion/rename inserting at an offset that differs between Rust and TS tests |
| R7-9 | **jsdom-based editor tests pass while the real viewport is broken** | high | medium (false confidence) | view tests only in Vitest browser/Playwright; jsdom restricted to view-models by lint config; G7-3/G7-6/G7-7 run in a real engine | a bug reproduces only in a real browser; a view test asserting geometry in jsdom |
| R7-10 | **The perf number is measured with the wrong instrument** (Event Timing quantization, cold cache, dev build) | high | medium (gate theatre) | in-app rAF marks + long-task assertion, packaged build, recorded host/percentile method, secondary Event Timing cross-check | a p95 that changes by >2× when the instrument changes; a gate number reported from a dev build |
| R7-11 | **CSP or nonce breaks the packaged editor** while dev looks fine | medium | high (unusable) | `cspNonce` + G7-11 packaged CSP test (step-6 E47) | console CSP violations in release only |
| R7-12 | **Draft journal is a false-recovery or a privacy leak** | low | high (trust) | v2 header with encoding/EOL, whole-record discard on CRC mismatch, clean-shutdown marker respected, drafts per-user and excluded from support bundles (S4) | a recovery prompt after a clean shutdown; typed text in a log/support bundle |

---

## 10. What changed since the step-6 record and the architecture (E57–E74)

**E57 — CM6 positions are UTF-16 code units with line breaks counted as one, and `lineSeparator` is a
single string; mixed-EOL files need an EOL run-map in `codedon-document`.** Verified from the System
Guide and `@codemirror/state`'s own docs; G7-4's byte-identity is otherwise false for mixed-EOL files.

**E58 — `encoding_rs` replaces malformed bytes (decode) and unmappable characters (encode); lossy or
legacy buffers must be read-only unless explicitly converted, and every save re-decodes to verify.**
This is a data-integrity rule, not a UX preference; it is why `DocumentMeta.writable` exists.

**E59 — `encoding_rs` has no UTF-16 encoder** (UTF-16's output encoding is UTF-8), so UTF-16 save is
hand-written with `encode_utf16` + BOM re-emit; BOM-less UTF-16 is refused with a hint rather than
guessed.

**E60 — `chardetng` is 1.0.0 with a changed API** (`new(Iso2022JpDetection)`,
`guess(tld, Utf8Detection)`), Apache-2.0 OR MIT; `chardet` is LGPL-3.0 (forbidden) and
`content_inspector` is unmaintained (2018). §4.2's `chardetng 0.1` pin is stale.

**E61 — The step-5 route caps (write 1 MiB, read 1 MiB/4 MiB) make T1/T2 unreachable; step 7 needs
contract revision 4 with a streamed read, a raw-body write, encoding/EOL metadata and a merge route,
and "refuse before writing" replaces every truncation path.** `DefaultBodyLimit` is raised per route,
axum-native; the engine computes the full-file digest while reading.

**E62 — `similar` 3.2.1 has a three-way merge (`similar::merge::TextMerge`, `MergeRegion`,
`MergeResolution`, `ConflictStyle`), so E1.2's plan holds on 3.x — but its licence is Apache-2.0 only
(§4.2 says dual) and it is in no manifest (§4.2 says workspace dependency). `diffy` is the named
fallback, not a dependency.**

**E63 — The UI↔engine LSP boundary is UTF-16 positions**, because CM6 offsets already are UTF-16 code
units and LSP's default encoding is UTF-16; the engine translates once if a server negotiates utf-8.
`lsp-types` 0.97 has `PositionEncodingKind` for the capability.

**E64 — LSP requests travel as typed Tauri commands; diagnostics ride the step-5 SSE ring.** No
WebSocket (the engine's axum pin has no `ws`), no generic JSON-RPC tunnel (step-6 §10.4), no SSE
request path (server→client only).

**E65 — `@codemirror/lsp-client` 6.3.1 is official and healthy but wrong here**: it assumes a
file-loading `Workspace`, lacks code actions/inlay hints/semantic tokens/document symbols, bundles
`marked`, and puts the LSP client on the webview side of the fs gate. Revisit conditions named in
§4.10.

**E66 — `@codemirror/merge`'s diff is synchronous on the main thread and `diffConfig.override` cannot
await**, so engine hunks are rendered as decorations and the merge view is bounded with explicit
`scanLimit`/`timeout`/`deletedChunkMaxLines` (6.13.0).

**E67 — `EditorState.readOnly` ≠ `EditorView.editable`**; read-only tiers and lossy buffers need both
plus a `changeFilter`, and save uses `state.sliceDoc` (line-separator-aware) rather than
`doc.toString()`.

**E68 — The viewport is the performance contract and also a limit**: `coordsAtPos` is undefined outside
it, `visibleRanges` excludes unwrapped long lines, `forceParsing` on huge documents is a documented
freeze, and a CM6 editor without a bounded height is the "gigantic text file" pathology (#703).

**E69 — A11y instruments are `announce`, `contentAttributes`/`editorAttributes`, `setTabFocusMode`,
`perLineTextDirection`, and `drawSelection` for multi-range**; and `selectNextOccurrence` is in
`@codemirror/search`, not `@codemirror/commands` (correcting step-6 §6.5).

**E70 — IME/bidi behaviour is version-sensitive**: `view` 6.44.0 fixed a bidi isolate bug and a
stuck-composition bug days ago; Chromium can be driven into a real composition via CDP
`Input.imeSetComposition`, WKWebView cannot — the macOS IME gate is a recorded manual session.

**E71 — The Event Timing API cannot measure a 16 ms p95** (8 ms quantization, 104 ms buffering) and
LoAF is non-Baseline; the harness is in-app rAF marks + long-task assertion, Event Timing only as a
WebView2 cross-check.

**E72 — CM6 view code is not testable in jsdom** (no layout); the split is Vitest node for logic,
Vitest browser (`@vitest/browser` 5.1.2 + playwright provider) for extensions, Playwright for
journeys/a11y/perf, WDIO for the packaged app.

**E73 — Language coverage is larger than recorded**: `@codemirror/language-data` 6.5.2 lists **143**
languages and `@codemirror/legacy-modes` 6.5.5 ships **102** StreamLanguage mode modules (103 `.js` files
under `mode/`), where the step-6 record says "~120"; there is no `@codemirror/lang-typescript`
(TypeScript lives inside `lang-javascript`). `tree-sitter`/WASM and Shiki stay out of the editor.

**E74 — The crash-draft format (S4) must grow an `encoding`/`bom`/`eol_map` field** (v2 header), or a
recovered CRLF/legacy buffer is saved with the wrong bytes — the recovery path itself would break
G7-4.

---

## 11. Proposed edits to the governing documents (proposed, **not applied**)

`../rebuild-core-architecture.md`:

- **§4.1 E1.2 (save/conflict):** add the five-outcome matrix and the explicit rule "a lossy-decoded or
  unmappable-encoding buffer is read-only until an explicit conversion; every save re-decodes and
  compares before accepting" (E58/E59); name `similar::merge`'s structured regions as the merge output
  (E62).
- **§4.1 E1.3 (position mapping):** add that CM6 offsets count UTF-16 units with line breaks counting
  one, that line terminators live in an `EolMap`, and that lone surrogates are refused at save (E57).
- **§4.1 E4 (large files):** replace the tier note with the explicit contract dependency: revision 4's
  streamed read + raw-body write are *prerequisites* for T1/T2, and every over-cap path refuses before
  writing (E61).
- **§4.2 (dependencies):** `similar` is `3.2.1`, **Apache-2.0 only**, and is *added* by step 7 (not
  present); `chardetng` is `1.0.0`; add `memchr`/`proptest`; add `encoding_rs`'s SPDX exactly
  (`(Apache-2.0 OR MIT) AND BSD-3-Clause`, all allow-listed).
- **§4.3:** add ADR **E8 "lossy/legacy buffers are read-only"** with the falsifier "a save changes a
  byte the user did not edit"; and ADR **E9 "tiers are gated by the contract caps"**.
- **§8.7 S4 (drafts):** add the v2 header fields `encoding`, `bom`, `eol_map` (E74) — the JSON header is
  already extensible, so this is additive; the payload/caps stay.
- **§14 step 7:** replace the gate line with §8's G7-1…G7-17 (or reference this document's §8); add
  "contract revision 4" to the step's deliverables and note the raw-body/`DefaultBodyLimit` change.

`../rebuild-ui-foundation.md`:

- **§4 (editor):** name the CM6 mechanisms the gates depend on — `perLineTextDirection`,
  `setTabFocusMode`, `EditorView.announce`, `cspNonce`, `Compartment` degradation, `scanLimit` — and the
  a11y script ownership (step 7 owns the editor journeys).
- **§8 (gates):** point G-4/G-5 at G7-5/G7-6's *method* (CDP for Chromium IME; recorded manual for
  WKWebView; `bidiSpans`-computed expectations), so the gate cannot be "passed" by a Playwright WebKit
  proxy.

`step-6-ui-stack.md` is a historical record; the corrections live here (E57–E74, in particular E60's
`chardetng` pin, E62's `similar` licence/manifest facts, E69's `selectNextOccurrence` attribution and
E73's language counts) rather than being edited into it.

---

## 12. Sources

Registry and package facts (fetched **2026-12-02**):

- npm registry `https://registry.npmjs.org/<pkg>` (`/latest` + full packument) for every CM6/Lezer
  package, `vitest`, `@vitest/browser`, `@vitest/browser-playwright`, `@playwright/test`, `axe-core`,
  `@axe-core/playwright`, `jsdom`, `@replit/codemirror-vim`, `monaco-editor`, `web-tree-sitter`,
  `@vscode/tree-sitter-wasm`, `shiki`/`@shikijs/core`: versions, SPDX, publish dates, version counts,
  weekly downloads.
- `https://unpkg.com/@codemirror/legacy-modes@6.5.5/mode/?meta` — 103 `.js` files under `mode/`
  (102 mode modules + the `simple-mode` helper), counted from the file list.
- Package tarballs read directly: `@codemirror/{view,state,merge,lsp-client,language-data}` `dist/*.d.ts`
  + `CHANGELOG.md`, and `@codemirror/language-data` `dist/index.js` (143 `LanguageDescription`s).
- crates.io `/api/v1/crates/<name>` for `encoding_rs`, `chardetng`, `chardet`, `similar`, `diffy`,
  `imara-diff`, `memchr`, `sha2`, `atomic-write-file`, `tree-sitter`, `proptest`, `insta`, `memmap2`,
  `encoding_rs_io`, `content_inspector`, `ropey`, `unicode-bidi`, plus MSRV/edition/features.
- docs.rs: `encoding_rs::Encoding` (`for_bom`, `decode`, `encode`, `output_encoding`,
  `utf8_valid_up_to`), `chardetng::EncodingDetector`, `similar` + `similar::merge`, `lsp_types::
  PositionEncodingKind`, `tauri::ipc::InvokeBody`.

Primary documentation:

- CodeMirror System Guide — document offsets (UTF-16 units, line break = 1), viewport, visible ranges,
  update cycle: <https://codemirror.net/docs/guide/>
- CodeMirror reference — `EditorState.lineSeparator`, `readOnly`, `allowMultipleSelections`,
  `EditorView.{announce,cspNonce,contentAttributes,editorAttributes,perLineTextDirection,setTabFocusMode,
  bidiSpans}`, `forceParsing`, merge `DiffConfig`/`scanLimit`/`unifiedMergeView`:
  <https://codemirror.net/docs/ref/>
- MDN `PerformanceEventTiming` (8 ms rounding, 104 ms buffering) and
  `PerformanceLongAnimationFrameTiming` (experimental, not Baseline).
- Playwright aria snapshots (templates, `/children`, `.aria.yml`): <https://playwright.dev/docs/aria-snapshots>
- Chromium DevTools protocol, `Input.imeSetComposition`/`imeCommitComposition` (experimental), via
  `third_party/blink/public/devtools_protocol/browser_protocol.pdl`.
- Tauri v2 "Calling Rust from the frontend" (raw request body / `InvokeBody::Raw`).

Third-party evidence:

- `github.com/codemirror/dev/issues/703` — gigantic-text-file sizing pathology (and the `max-height`
  workaround; the specific regression was fixed by Marijn in the same thread).
- `github.com/codemirror/dev/issues/{1684,1650,1688,1396,1399}` — IME defect history (titles/dates).
- `github.com/codemirror/dev/issues/{49,51,994}` — no jsdom/server-rendering harness upstream.
- `discuss.codemirror.net/t/syntax-highlighting-disappears-if-large-documents-are-scrolled-fast/5569` —
  idle/scroll parsing behaviour; `forceParsing` freeze reports.
- `michalwolinski/tauri-vs-electron-ipc-memory` (cited by step 6) — raw-vs-JSON IPC cost used in §3.4.

Repository files read:

- `crates/core/src/boundary.rs` (`FsCaps`, `write`, `read`, `write_lock`, `DigestConflict`),
  `crates/core/src/error.rs` (the closed error mapping), `crates/engine/src/http/files.rs`,
  `crates/api/src/error.rs` (`ErrorCode`, `details`), `contract/v1` (`Routes.json`,
  `ErrorCodeVocabulary.json`, `FileReadResponse.json`, `FileWriteRequest.json`, `Hunk.json`,
  `FileDiff.json`), `Cargo.toml`, `deny.toml`, `rust-toolchain.toml`.

---

## 13. Unverified and open items (each names the step that discharges it)

| # | item | why it is open | discharged by |
| --- | --- | --- | --- |
| 1 | CM6 first paint / keystroke p95 / 10 MB heap in a real WebView2 and WKWebView | no browser harness in this session; numbers are specifications | step 7, G7-3/G7-4/G7-13 |
| 2 | OS IME behaviour on WKWebView (candidate window position, composition across wraps) | no macOS machine; only the CM6/chromium side is evidenced | step 7, G7-5 (recorded manual session) |
| 3 | `similar::merge` behaviour on CJK/emoji and pathological inputs, and the right budget number | not measured; only the API is verified | step 7, G7-9 |
| 4 | `@vitest/browser` 5.1.2 + `@vitest/browser-playwright` configuration inside a Tauri dev server | package exists (verified), setup untried | step 6/7 test scaffolding |
| 5 | `chardetng` 1.0 accuracy on CP1252/Shift-JIS source corpora, and whether `Utf8Detection::Allow` is the right choice after step 3's UTF-8 check | not measured | step 7, G7-15 fixtures |
| 6 | Whether a real LSP server negotiates utf-16 or insists on utf-8, and the cost of the engine translating | step 7 uses `--fake-lsp`; real servers arrive at step 8 | step 8 |
| 7 | Exact `DefaultBodyLimit`/raw-body interaction for a 64 MiB save through the axum router and shell proxy | designed, not built | step 7, G7-17 |
| 8 | Whether CM6's composition transaction is already one undo step in every webview, or `isolateHistory` is needed | depends on browser behaviour | step 7, G7-5 |
| 9 | Heap cost of a 10 MB UTF-8 → UTF-16 JS string plus rope in WebView2 vs WKWebView | not measured | step 7, G7-13 |
| 10 | Whether `EolMap`'s worst case (alternating endings) needs the 1 MiB run-cap, or the tier cap suffices | design assumption | step 7, G7-1/G7-17 |
| 11 | NVDA/Narrator/VoiceOver versions and their CM6 behaviour | no AT in this session | step 7, G7-8 (recorded) |
| 12 | Playwright WebKit vs real WKWebView divergence for CM6 (fonts, geometry, IME) | known to differ (step-6 §8.4) | step 7 WDIO half of G7-3 |
