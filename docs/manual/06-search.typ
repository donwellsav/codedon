#import "lib.typ": *

#heading[Finding and changing code]

Search is a first-class activity, not a filter on the file tree. It has four modes, each with a
different cost and guarantee.

#shot("../evidence/parity/ide-search.png", [Search activity: mode tabs, query, include/exclude filters and ranked results.])

#heading(level: 2)[Modes]

| Mode | Backend | Good for | Limits |
| --- | --- | --- | --- |
| Content | FTS5 code index | identifiers, phrases, frequent terms | token semantics; regex is not FTS |
| Regex | bounded real-file scan | patterns the FTS tokenizer cannot express | budgeted; reports `truncated` |
| Symbols | index symbol tables | functions, types, methods by name | symbols only, not arbitrary text |
| Files | path index | quick path lookup | path text only |

#heading(level: 2)[Content search]

- Terms are tokenised by the FTS5 index; use quotes for a phrase.
- Include/exclude globs filter the file set; case sensitivity applies to the match/snippet.
- Context lines are separate from the snippet; the UTF-16 columns remain exact.
- Results are ranked; opening a result moves the editor to the exact line/column.
- The sidebar shows a session p95 so a slow query is visible rather than hidden.

The index is contentless for the source table: the engine stores a contentless FTS row and re-reads
the file for snippets. It is incremental and rebuildable. If the index is missing/stale, the UI
reports it; the regex fallback is available when you need immediate results.

#heading(level: 2)[Regex search]

Regex runs against real file bytes within a fixed budget (files, total bytes and result caps). It is
a scan, not an indexed query; the result set is in path order and reports `truncated` when the budget
is exhausted. It is the right tool for a one-off pattern and the wrong tool for a 100k-file sweep.

#heading(level: 2)[Replace]

There are two replace surfaces:

1. *In the current file*: the editor's replace, normal undo semantics.
2. *Across the workspace* (Search → Replace): a dry-run plan first, then apply. Each planned file
   carries a base digest; a file that changed after the preview is refused. The write is atomic per
   file and reports skipped/refused files with reasons (secret, VCS, binary, too large, conflict).

You can restrict replacement with the include/exclude filters and literal/regex mode. The UI never
reports "replaced N files" unless the writes succeeded; a partial apply is listed as such.

#heading(level: 2)[Symbols and files]

- Symbols use the tree-sitter/LSP symbol index; click opens the definition.
- Files use the path index/quick-open ranking; the same ranking is used by the editor quick open.
- The palette (`Mod+K`) combines commands, files and symbols; Search is the detailed surface when you
  need filters/context/replace.

#heading(level: 2)[Search operations and troubleshooting]

#table(
  columns: (1.3fr, 2.8fr),
  stroke: 0.5pt + luma(205),
  inset: 5pt,
  table.header([Symptom], [Action]),
  [No results but the text exists], [The index may be stale or the file excluded by ignore rules. Try Regex mode or rebuild the index.],
  [Regex is truncated], [Narrow the workspace/globs or accept the budget; the scan stops rather than pretending completeness.],
  [Replace refuses a file], [Read the per-file reason (changed/stale, secret, binary, too large). Fix or exclude it; do not force.],
  [Search is slow], [Check the p95 in the sidebar; content search is indexed, regex is a scan. Narrow include globs.],
  [Cannot search an untrusted workspace], [Read/search is allowed for display, but mutations are refused until trusted.],
)
