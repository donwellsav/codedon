# SCM gap phase — per-line staging and the Info/Outline inspector

Status: **landed uncommitted** (2026-12-03, based on head `4897ce3`). This fills the two gaps the
B8.1 SCM evidence recorded in its §7: there was **no line-level staging**, and the old capture's
**Inspector `Info`/`Outline`** pane was not reproduced. It is an **app feature**; no release claim.

The two halves share one contract revision because both are additive `/v1/git` wire (schema
revision **27**). Everything below is served by the engine's argv-only `codedon-core::git` (no
libgit2, no shell); the shell proxies the typed routes; the UI never builds a patch.

## 1. What the old capture showed

The reference SCM panel was a three-column window: the **SOURCE CONTROL rail**, the **diff tab**
with two gutters, and a right **Inspector** with two tabs at the top — **`Info`** and
**`Outline`**. B8.1 rebuilt the rail and the diff (unified + merge view) and the per-hunk
Stage/Unstage/Discard matrix, but not the inspector and not per-line decisions. The gap phase adds
both, with the Info tab re-scoped to the **selected changed file** (the old pane's workspace facts
are already covered by Home/Help):

| Inspector tab | Content |
| --- | --- |
| **Info** | path, status, language, size, total `+a −r`, encoding, binary yes/no, and the **staged/unstaged split** (`unchanged` or `+a −r` per side) |
| **Outline** | the file's document symbols; a click opens the file at that line |

## 2. Wire contract (schema revision 27)

Three additive routes (261 → 264 templates) and ten new types. No existing route, type, error code
or event type changes; the shell's `git.changed` event now also carries `line_stage` /
`line_unstage` / `line_discard` operations.

| route | request | response |
| --- | --- | --- |
| `POST /v1/git/lines` | `GitLineDecisionRequest { workspace, path, staged, base_sha256, decision, selection: [GitLineSelectionView { hunk_id, lines }] }` | `GitLineDecisionResponse { workspace, path, decision, applied, target, staged, lines }` |
| `GET /v1/git/info` | `GitInfoQuery { workspace, path }` | `GitFileInfoResponse { workspace, path, status, language?, size, binary, encoding, staged: GitSideInfoView, unstaged: GitSideInfoView }` |
| `GET /v1/git/outline` | `GitOutlineQuery { workspace, path }` | `GitOutlineResponse { workspace, path, symbols: [GitOutlineSymbolView { name, kind, container?, line, level }], source, truncated }` |

`GitFileEncodingView` is `utf8 | utf16le | utf16be | binary | unknown | absent`. `decision` is
the existing `GitHunkDecisionView` (`stage | unstage | discard`) and `target` the existing
`GitDecisionTargetView`; no decision vocabulary is duplicated.

Refusals reuse the closed error vocabulary (no new codes were added):

| condition | error code | HTTP |
| --- | --- | --- |
| `base_sha256` no longer matches that side's patch | `git_stale` | 409 |
| unknown hunk id (the id is content-derived) | `git_hunk_conflict` | 409 |
| a context line, an out-of-range index, a wrong-side decision, a duplicate hunk/line, a no-trailing-newline partial selection | `git_invalid_hunk` | 400 |
| a binary patch | `binary_file` | 415 |
| a patch cut at the 512 KiB cap | `git_patch_too_large` | 413 |
| secret-shaped / VCS-metadata path (checked before git runs) | `file_secret_refused` / `git_protected_path` | 403 / 400 |
| `GET /v1/git/info` on a file with no change on either side | `file_not_found` | 404 |

Caps: `LINE_HUNKS_MAX = 200` hunk entries and `LINE_SELECTION_MAX = 4,096` lines per request.
Mutations need the workspace's **trust**, exactly like the existing hunk decisions.

## 3. The patch algebra (`codedon-core::git::decide_lines`)

The request names lines by **index into the hunk the listing returned** plus the content-derived
hunk id, so a stale listing is a typed conflict rather than a silently applied wrong line. The
engine rebuilds a minimal patch from that listing:

1. **Selected changed lines keep their sign** (`+`/`-`).
2. **Unselected changes become what the target side already holds** (the `git add -p` transform):

   | target | unselected `+` | unselected `-` |
   | --- | --- | --- |
   | forward (`stage`, target = index/old side) | left out (not in the target) | becomes context (still in the target) |
   | reverse (`unstage`, `discard`; target = new side) | becomes context (still in the target) | left out (not in the target) |

   That is why surrounding unselected changes survive: they are never part of the patch's delta.
3. **Hunk headers are recomputed**, not copied. The known side's start is the target file's
   coordinate; the other side is mapped through the running delta with the unified-diff
   insertion-point rule (`p = start` for a non-empty side, `start + 1` for the zero-line side).
   `,1` is omitted exactly as git does, and multiple selected hunks stay in one self-consistent
   patch.
4. **End-of-file markers** are carried only to the side(s) whose last line they belong to. A
   *context* line cannot be the last line of both sides and be followed by more lines, so
   selecting part of a hunk at a file **without a trailing newline** is refused
   (`git_invalid_hunk`, with the "select the removed line too" wording) instead of letting git
   concatenate the bytes. Selecting the whole replacement works and preserves the missing newline.
5. **File creation/deletion preambles are rewritten only when a partial selection needs it**: a
   partial unstage of a new file (or partial stage of a whole-file deletion) rewrites
   `new file mode`/`--- /dev/null` to a normal `diff --git` + `--- a/<path>` + `+++ b/<path>`
   modification, deriving the `a/` side from git's own `+++` line so quoting survives. A partial
   **discard** of a wholly deleted file is refused (the work-tree file is gone; use the hunk
   action), and is recorded as a limit below.
6. **Application is argv-only**: `git apply --whitespace=nowarn` with `--cached` for stage,
   `-R --cached` for unstage and `-R` for discard, through the same bounded runner as every other
   git call.

**CRLF fix:** `parse_patch` used `str::lines()`, which strips a trailing `\r`, so a re-applied
hunk would have written LF into a CRLF file. It now splits on LF only and keeps the CR as part of
the line text; the core CRLF regression test pins the exact bytes the index receives.

`GitRepo::file_info` reads the work-tree file's size and a bounded 8 KiB prefix: a UTF-16 BOM wins,
then git's binary verdict or a NUL byte, then UTF-8 validity (an incomplete multi-byte scalar at
the sniff boundary still counts as UTF-8), else `unknown`. `read_text` is the outline's input and
refuses binary/non-UTF-8 content.

## 4. Engine and shell wiring

- `crates/engine/src/http/git.rs`: `info`, `outline`, `decide_lines` handlers (blocking work on
  `spawn_blocking`, trust check on the mutation, `git.changed` publish), mounted in
  `crates/engine/src/http/mod.rs`.
- `crates/engine/src/http/git.rs` also asserts every git route is in the contract table.
- `apps/codedon/src-tauri`: `git_info`, `git_outline`, `git_line_decision` proxies (the mutation
  holds the supervisor lease), the allowlist, the capability grants and the generated
  `commands.json` / TypeScript bindings.

The Outline route uses `codedon_index::parser::SyntaxEngine` (the same tree-sitter query packs the
code index uses). The UI asks the **language server first** (`lsp_request` `documentSymbol`), and
calls `git_outline` only when the server cannot answer — the tab names which answered
(`language server` / `tree-sitter fallback`), so the engine's fallback is never passed off as a
server result.

## 5. UI (`components/scm/ScmView.tsx` + `lib/scm/model.ts`)

- **Per-line selection** in the diff's hunk lines: every added/removed line has a named React Aria
  checkbox (`Select added line 3: …`); context lines have none. `Space` toggles the focused line,
  **Shift+click** selects a contiguous range from the last keyboard/mouse anchor, and each hunk's
  **Select hunk lines / Clear hunk lines** button covers the whole hunk.
- **Selected-line action bar** above the hunk list: `N selected` plus **Stage selected**,
  **Unstage selected**, **Discard selected** and **Clear selection**. The buttons are enabled from
  the selected row's side/action table (a stage-side selection cannot be "stage"d again, etc.), the
  engine re-checks everything, and a stale/conflict refusal refreshes the listing and says so.
- **The hunk matrix remains**: S/U/D + ↑↓ still act on the focused hunk; the line keys never fire
  while typing in the commit box, and `Escape` clears a non-empty line selection.
- **Destructive confirmation**: discarding the selected lines opens a modal `Dialog`
  (`Discard N selected lines?`) and sends **no** command before the confirm button; the per-hunk
  discard dialog is unchanged.
- **Inspector** (third pane, `region "File inspector"`): React Aria `Tabs` (`File inspector tabs`)
  with **Info** and **Outline**. Info is a `<dl>` of the engine's `git_info` facts; it refetches on
  a file change and after every decision. Outline loads when its tab is selected: LSP
  `documentSymbol` → `outlineFrom`, else `git_outline`; rows are indented by level, each is a
  button labelled `name · kind [in container] · line N`, and a press calls
  `controller.openFileAt(workspace, path, line, 0)` so the editor opens at the symbol's line.
  Changing the selected file clears the old selection and outline (no stale hunk ids).
- Pure rules (keys, ranges, grouping into the wire selection, side/action table, Info rows,
  outline projection, confirmations) live in `lib/scm/model.ts` and are unit-tested.

Layout: `.cd-scm` is now a three-column grid (`rail | diff | inspector`); the inspector scrolls
independently and the diff keeps its unified/merge toggle and review/attribution chip.

## 6. Deliberate limits (stated, not hidden)

- **One file + one side per line decision.** The action bar refuses a selection spanning rows
  ("select lines from one file and side at a time"); a request names one `path`/`staged` pair.
  Selecting across files is not in this phase.
- **Partial discard of a wholly deleted file** is refused with the hunk-action wording: the
  work-tree file (the reverse patch's target) no longer exists. Full-file discard and every
  modification/new-file case work; a stage of a partial deletion writes a normal modification
  patch.
- **No three-way conflict editor**: an unmerged row is still listed and takes whole-file actions
  only.
- No multi-cursor/rectangular selection, no diff-between-commits; the per-line selection applies to
  the listed hunk lines only.
- The old capture's inspector **workspace** facts (engine URL, repo root, tray/clone/scrapbook
  counts) are not reproduced as a file Info tab; the Info tab is per-file as specified.
- Real WebView2/WKWebView (WDIO) and screen-reader runs remain `[NOT RUN]` — Chromium/WebKit
  Playwright are the proxies, as recorded for the rest of the UI.

## 7. Evidence (this worktree)

| gate | result |
| --- | --- |
| `cargo test -p codedon-core --lib git::` | **26 passed** — the 17 B8.1 tests plus: mixed add/remove/modify line staging with the unselected change surviving, adjacent range stage→unstage, discard-only-one-line in a mixed hunk, CRLF byte preservation, no-trailing-newline (whole replacement stages; partial is refused), stale/binary/context-path refusals, Info sides/size/encoding (UTF-8, UTF-16 BOMs, invalid UTF-8, binary, absent), UTF-8 sniff-boundary handling, outline input binary/8 MiB refusals |
| `cargo test -p codedond --test git` | **14 passed** — the 11 B8.1 tests plus: selected lines stage/unstage/discard over the wire (mixed hunk, unselected line-70 hunk survives, `git_stale`/`git_invalid_hunk`/`binary_file`/`file_secret_refused`/`git_protected_path` refusals, Info/Outline for README + Rust + binary, clean-file 404) |
| `cargo test -p codedon-api --test contract` | **8 passed / 1 ignored** — 593 golden cases, revision 27, digest `fnv1a128:569d1c20f3cd831c101ad8b681276724`; `Routes` 264 templates |
| `pnpm test` (Vitest) | **514 passed** — `lib/scm/__tests__/model.test.ts` adds 5 tests (line keys/ranges/whole-hunk, wire grouping + cross-row refusal, side/action mapping + confirmation wording, Info rows, outline projection), plus the command-client registry entries for the three commands |
| `pnpm typecheck` / `pnpm lint` / `pnpm fmt:check` / `pnpm build` | pass |
| `pnpm test:browser` (CM6 view code, Chromium + WebKit) | **see final report** — no editor view changed; run as the CI gate |
| `pnpm exec playwright test gaps.scm-lines.spec.ts` (chromium + webkit) | **4 passed / 4** — asserts the recorded `git_line_decision` bodies (`selection: [{hunk_id, lines}]`), the shift range, the discard dialog's no-command-before-confirm, Space/Escape, Info fields, LSP-sourced Outline (`src/lib.rs`) and tree-sitter-fallback Outline (README.md) with a symbol click calling `document_open`, axe 0 in both projects |
| `pnpm exec playwright test scm.spec.ts` (chromium + webkit) | **8 passed** (one WebKit retry, the recorded browser-proxy flake) — the B8.1 keyboard matrix, commit gate, branch switch and discard dialog still pass, and the capture now includes the inspector |
| captures | `docs/evidence/b8.1/ide-scm-{chromium,webkit}.png` refreshed with the inspector visible; `docs/evidence/parity/ide-scm.{png,aria.txt}` refreshed |
| shell (`apps/codedon/src-tauri`) | `cargo fmt --check` and `cargo clippy --all-targets --features custom-protocol,fake-engine,crash-monitor -- -D warnings` pass; `cargo test --features …` see final report; `pnpm bindings:export` regenerated the three commands and ten TS types. **`pnpm bindings:check` cannot pass while this work is uncommitted** by design: it regenerates and then fails on any non-empty `git diff`, so it gates a *clean committed* generated set. Idempotence was verified by re-exporting into an unchanged tree (second run produces the same bytes); the committed set is the one in `git status`. |
| Rust workspace | `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`, `cargo deny check`, `tools/check_dag.py`, `tools/gen_third_party.py --check`, `tools/check-licence-gate.ps1`, `tools/check_versions.py` — see the final report for this tree's results |

## 8. Contract bless record

- `contract/v1/VERSION`: `schema_revision=27`,
  `schema_digest=fnv1a128:569d1c20f3cd831c101ad8b681276724`; `crates/api/src/contract.rs`
  `SCHEMA_REVISION = 27`.
- `contract/v1/CHANGELOG.md` `## schema_revision 27` section describes the three routes, the ten
  types and the route/golden counts.
- Ten new goldens (`GitInfoQuery`, `GitFileInfoResponse`, `GitSideInfoView`,
  `GitFileEncodingView`, `GitLineSelectionView`, `GitLineDecisionRequest`,
  `GitLineDecisionResponse`, `GitOutlineQuery`, `GitOutlineSymbolView`, `GitOutlineResponse`) and
  the consequence changes (`Routes`, and the `ContractInfo`/health envelope revision field).
  Re-blessing twice was required: the second pass records the revised `ContractInfo` golden.
