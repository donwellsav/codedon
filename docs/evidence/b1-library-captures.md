# B1 capture parity — `ide-library` and `ide-record`

*2026-12-02. Phase B1. This note is the mapping between the two old captures
(`scraplibrary/docs/img/ide-library.png`, `ide-record.png`) and the assertions the rebuild runs.
It exists because the old capture set is the no-cut list, and a capture "ported" means its
**surface and honesty rules** are asserted, not that its pixels are copied.*

## What the old captures show

- **`ide-library`**: a sidebar with one search box and three facet groups (Kind, Status, Category,
  each value with a count); a result count (`1–24 of 322` style); a dense table with title/summary,
  id, licence, build (dot + word + check date), size; a sort control and pager; a compare tray for
  2–3 picks showing licence, build, size, closure, evidence and category; a detail pane or a
  record route for the selected row.
- **`ide-record`**: title, summary, tags; an identity table (id, kind, category, language, files,
  lines, tests, licence, build, entry, source); an action bar (open example, copy context pack,
  use in project, star); a provenance card (source repo@commit, licence, licence evidence, payload
  manifest, verified state); inspectable Details / Evidence / Context; honest labels: a recorded
  build is not a re-verified build.

## What the rebuild asserts (18 Playwright tests × 2 browser engines)

| old capture element | test assertion | file |
| --- | --- | --- |
| sidebar facet groups + counts | Kind / Status / Category headings; `parsers 1` toggle; `aria-pressed` round trip | `e2e/library.spec.ts` |
| result count | `1–2 of 322` and the `322 entries · 204 crates` status line | same |
| table columns and rows | Entry, Id, Licence, Build, Size headers; `craft-aaf`, `MIT OR Apache-2.0`, `pass`, `20 files · 5,879 lines`; aria snapshot of the header row | same |
| sort + pager + filters | sort cycles relevance→title; facet filter; engine calls carry `sort`/`category` | same |
| compare tray | two picks, six row headers, 3-max text | same |
| keyboard loop | `/` focuses search, arrow moves the row cursor, Enter opens the record; Escape clears | same |
| empty/unconfigured | honest empty state text, no table | same |
| record identity | 11 identity labels, `craft-libs@2c81ed850319` | same |
| record actions | open example / copy context / evidence / star enabled; **use-in-project disabled** with the phase B1b reason | same |
| provenance card | payload manifest SHA-256; "not re-checked by this app" | same |
| evidence tab | risk band wording ("evidence, not a verdict"), limitation text, licence evidence file | same |
| context tab | context-pack Markdown; copy calls `clipboard_write_text` | same |
| example file | payload route content and line count | same |
| a11y | zero axe violations on the library and the record at wcag2a/2aa/21a/21aa | same |

## What is *not* claimed

- **Not pixel parity.** The old app was GPUI/desktop; the rebuild is a Tauri web UI. The captures
  are asserted as accessibility trees and behaviour, exactly as steps 6–10 did for their surfaces.
- **Not a real-webview capture.** Chromium is the WebView2 proxy and WebKit the WKWebView proxy,
  driven by Playwright against the production Vite build. The WDIO/real-webview matrix is a
  release-phase (B7) item; the 35-capture no-cut gate stays open until it runs.
- **Not the `ide-library` pixel set for other library sub-surfaces.** Projects/tools/scaffold
  views are owned by B1b/B5 (see the no-cut ledger in
  [`../scaffold-phase-b1-evidence.md`](../scaffold-phase-b1-evidence.md) §9).
