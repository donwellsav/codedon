# Search

Search has four distinct jobs, and the shell keeps them separate on purpose: **quick open**, **file
names**, **code content** and **symbols**. Each one has a different source and a different honesty
boundary.

## Quick open

`Ctrl+P` opens quick open. It asks the engine for path candidates (`GET /v1/search/paths`), ranks
them in the webview (the engine returns candidates only), and opens the chosen file in the editor.
Type `>` to switch to the command palette.

## The Search activity

The Search activity has three tabs:

- **Content** — full-text search over the workspace's code index (`POST /v1/search/content`). It is
  SQLite FTS5 for terms, phrases, include filters and case-on-snippet; each hit carries a bounded
  snippet and the engine reports when the result was truncated.
- **Files** — the same path-candidate feed as quick open, with an open action.
- **Symbols** — `GET /v1/search/symbols` over the tree-sitter symbol index (definitions and
  references extracted per language).

Regex search is a documented **bounded scan**, not an index: the engine walks up to 2 000 files /
32 MiB and reports `truncated: true` rather than pretending it saw everything. `exclude_glob` and
`context_lines` are additive options on content and path search.

## Replace

Replace-in-files is explicit (`POST /v1/files/replace`): a preview request returns the matches and
the files that would change, and only a second request with `confirm` writes. A file that changed
since the read is refused (`file_conflict`) and no file is written.

## The index

`GET /v1/index/status` reports the per-workspace index lifecycle, counters and analyzer identity;
`POST /v1/index/rebuild` is idempotent. The index is built in the background and cannot block the
editor. A search before the first build answers `index_not_ready`; the UI says so and offers the
rebuild.

## Search vs. file find

`GET /v1/files/find` is a bounded directory walk (for Explorer-style filtering) and does not use the
index. Use Search for code content and symbols; use find for a path list.
