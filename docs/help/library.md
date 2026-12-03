# Library

The Library is codedon's curated scrap catalogue: **322 records** in the shipping catalogue, read in
place from a configured library root. It is a consumer feature — only the engine links the library
crate — so the UI and the MCP server both reach it over `/v1/library` routes.

## Configuring it

The Library activity asks for a folder the first time. Configuration is explicit: until a root is
selected, every route answers `library_not_configured` and the UI shows the pick-a-folder empty
state instead of an empty table. `GET /v1/library/status` reports the root, the catalog digest (a
SHA-256 over the allow-listed generated files), the entry counts and the last verify result.

## Finding a record

- **Search** — ranked by the crate's own ranker, with facets for kind, category and recorded build
  status. The counts on the facets are real (computed from the filtered set).
- **Record** — summary, licence expression, closure (what it needs), payload files, usage snippets,
  build status, evidence files and the caveats. Claims and the friction/limitation notes are shown
  beside the record, never hidden behind a tab.
- **File/Context/Evidence** — read one payload file, get a paste-ready context pack (API, call
  sites, risks, copy commands), or fetch the evidence batch behind a record's claims.
- **Extras** — the seven presentation indexes (wiki, workflows, corpora, tools, dependencies, app
  docs, languages) and the native repository scraper's indexes.

## Putting it in a project

- **Copy** puts a record's payload into the workspace (`vendor/<id>` by default) after checking the
  licence. The response names the files, bytes and licence decision; a non-permitted licence is a
  typed refusal.
- **Scaffold** creates a project from library picks as a durable job; **Vend** copies the picks into
  an existing project. Both return a job id, so the UI polls the real log.
- **Licence bundle** writes the attribution files for the picks (`LICENCES.zip`).

## Verification and reports

`POST /v1/library/verify` re-hashes the payload and licence evidence files and reports every
problem; the cache is shown in status. `GET /v1/library/report` renders the catalogue report from
the embedded Typst engine (deterministic, pinned timestamp and fonts); the `.pdf`, `.html` and `.md`
forms are served from the same report.

## Limits

The library root is read-only for codedon. The catalogue digest and the copy/vend paths are the
evidence boundary; a drifted file refuses a copy unless the drift is acknowledged by a re-verify.
