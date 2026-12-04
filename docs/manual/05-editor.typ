#import "lib.typ": *

#heading[Editing and documents]

The editor is CodeMirror 6 inside a Tauri webview. The engine owns the file; the webview owns the
live buffer. A save is a request with a base digest, not a blind write. This chapter explains the
document lifecycle, the editing surface and the safety decisions.

#heading(level: 2)[Opening a document]

Open from Explorer, quick open, search, Problems, outline, SCM, blame, history or the library Record.
Each path calls the same document-open command. The engine:

1. canonicalises and confines the path inside the trusted workspace;
2. detects binary/large-file/encoding tier;
3. reads the bytes and computes a digest;
4. returns text, encoding/BOM/EOL metadata, a tier and the base digest.

Files above the large-file threshold open in a read-only viewer tier; files above the T2/T3 tier do
not get a live language service. The status bar names the language and encoding/EOL. The editor
never invents an encoding: an undecodable file is refused with a hint instead of being mangled.

#shot("../evidence/parity/ide-explorer.png", [Explorer and editor: file tree with language chips, a document open, and the coding chrome.])

#heading(level: 2)[Editing surface]

- Syntax highlighting, bracket matching, multiple cursors, rectangular selection, undo/redo.
- IME composition is supported; the composition lifecycle is covered by a browser test.
- Folding, indent guides, matching-bracket highlight, active-line highlight.
- Command palette actions that are editor-scoped run against the focused editor; chord contexts are
  part of the keymap.
- Search within the document and workspace search are distinct surfaces; `Mod+F` stays local.

#heading(level: 2)[Tabs and panes]

Each pane owns a tab strip. Tabs can be:

- closed (`Ctrl+F4`, `Mod+Alt+W`), closed to the right/all, pinned, saved;
- copied by path, revealed in Explorer, split right/down;
- switched by click, `Ctrl+PageUp/PageDown`, or the MRU switcher (`Ctrl+Tab`).

A split creates a second pane with its own tab strip and active document. The split layout is
persisted; a tab cannot be active in both panes at the same time. Closing the last tab in a pane
collapses the split.

#shot("../evidence/parity/ide-split.png", [A split editor with two panes and separate tab strips.])

#shot("../evidence/parity/ide-tab-menu.png", [The tab context menu: close family, save, pin, copy path, reveal and split.])

#heading(level: 2)[Breadcrumbs, outline and minimap]

- *Breadcrumbs* show the enclosing symbol path, derived from the language service or the syntax
  engine. Click a segment to navigate.
- *Outline* lists document symbols; clicking one moves the cursor. It uses LSP
  `documentSymbol` when available and falls back to tree-sitter.
- *Minimap* is a canvas overview on the right. It is on by default for T1 documents, supports
  click-to-line and drag-to-select, and disables itself with a stated reason for very large documents
  or read-only tiers. Toggle with `Mod+Alt+N`.

#shot("../evidence/gaps-minimap/ide-minimap.png", [The minimap and its viewport overlay. The overview is deliberately monochrome in this version.])

#heading(level: 2)[Save, encoding and EOL]

A save carries the document id, path, base SHA-256, encoding/EOL decision and the text bytes. The
engine re-checks the base digest under the write lock. If the disk changed:

- a *conflict dialog* appears; Cancel writes nothing;
- *Merge* returns structured regions; applying one edits the buffer, then you save again;
- an accepted save writes atomically with a temp file + rename and records the new digest.

The encoding path preserves the original BOM/encoding where possible. EOL is a run map, not a global
toggle: mixed-EOL files keep their runs unless you explicitly normalize. A file whose encoding cannot
be represented in its original form is refused with the reason rather than silently converted.

#heading(level: 2)[Large files and tiers]

The document model has explicit tiers:

| Tier | Typical behaviour |
| --- | --- |
| T1 | normal editable document; language service + minimap |
| T2 | large file/viewer; editing limited; no minimap; LSP features restricted |
| T3 | very large/binary-ish; viewer only, explicit reason |

The tier is derived from byte size/line count, not guessed from the extension. The status bar and the
document note tell you which tier you are in.

#heading(level: 2)[Find, replace and selection]

- In-document find/replace is CodeMirror's; workspace replace is the Search activity.
- Replace-in-files is a dry-run by default; applying shows the plan and writes atomically with
  per-file base digests. A file that changed since the preview is refused, not overwritten.
- The editor reports the current selection to the status bar (`Ln, Col`), and Problems/debug can
  reveal a position.

#heading(level: 2)[Language-aware editing]

When a language server is available (Chapter 11), the editor adds:

- completion, hover, signature help and diagnostics;
- definition/references, document symbols and workspace symbols;
- format, code actions at the selection, rename with preview/apply;
- inlay hints, semantic tokens and code lenses.

Every edit returned by a server goes through the edit-preview/apply gate: it has a base digest, is
checked for stale state and is refused if it escapes the root or touches VCS/secret paths.

#heading(level: 2)[Performance]

The editor has a 50k-line performance gate: open time, keystroke-to-paint p95 and scroll frame rate
are measured in Playwright and printed in the test log. The minimap does not rebuild on every
keystroke; document changes are debounced and scroll overlay frames use cached geometry. Extensions
that would add a second render loop are intentionally not included.

#heading(level: 2)[Editor troubleshooting]

#table(
  columns: (1.3fr, 2.8fr),
  stroke: 0.5pt + luma(205),
  inset: 5pt,
  table.header([Symptom], [Action]),
  [File opens read-only], [Check the document tier and the workspace trust state; a T2/T3 file is a viewer by design.],
  [Save conflict repeats], [Inspect the external writer; Cancel, merge the regions, and save only after the buffer matches your intent.],
  [Encoding looks wrong], [Use the encoding indicator; the file may be outside the supported encodings. Do not force-save a decode you do not trust.],
  [Minimap absent], [The document is T2/T3 or above the minimap caps; the reason is in the editor note/settings.],
  [No completion/hover], [A language server is not installed/enabled for the language; check Settings → Language servers and Problems.],
  [Keystrokes lag], [Check the 50k perf gate result, open only the needed panes, and disable the minimap for the file; report with the measured numbers.],
  [Split layout reset], [Layout is webview-persisted; a reset of the mutable root removes it. Recreate the split.],
)
