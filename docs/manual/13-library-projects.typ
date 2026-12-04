#import "lib.typ": *

#heading[Library, projects, repositories and scrapbooks]

The Library is a read-only consumer of a generated "scrap library" — a catalogue of reusable source
parts with licences, evidence and payloads. Projects use that material to scaffold or vendor code.
Repositories and scrapbooks bring outside code into the same model.

#heading(level: 2)[Configuring the library]

The library root is never guessed. Configure it with:

- the folder picker in the Library surface; or
- the `CODEDON_LIBRARY_ROOT` environment variable for the engine process.

The engine validates the root's generated files (`catalog.json` and friends), computes a digest over
exactly what it reads and refuses a malformed/unrecognised root. Library access is read-only: copy,
scaffold and vendor write to a project/workspace, never to the library root.

#heading(level: 2)[Library surfaces]

#shot("../evidence/parity/ide-library.png", [Library: catalogue, facets and ranked results.])

The Library activity provides:

- *catalogue search/facets/rank*: the old sub-string + IDF ranker and facets are preserved;
- *record detail* with identity, licence evidence, provenance, context pack and snippets;
- *extras indexes* (wiki, workflows, corpora, tools, dependencies, app-docs, languages) as
  read-only tables; an index the root does not carry is unavailable with the missing file named;
- *context packs* with bounded size and provenance;
- *reports*: deterministic Markdown, HTML and PDF (same typed model, byte-identical for a given
  record);
- *licence bundles* and provenance verification;
- *use in project* (scaffold/vendor) and *copy* with licence gating.

#shot("../evidence/b8.7/ide-record.png", [Record detail: identity, tabs, evidence and the project actions.])

#shot("../evidence/b8.12/ide-record-snippets.png", [Record Snippets: real call sites from the catalogue/usage data, with copy per snippet.])

#heading(level: 2)[Search and context]

Library search is over the generated catalogue, not a live crawl. A context pack is a deterministic,
byte-bounded prompt pack for one record: source paths, snippets, licence and provenance. Copying a
record or its payload is gridded by the recorded licence; `NOASSERTION` is refused with the note
instead of copied silently.

#heading(level: 2)[Projects]

#shot("../evidence/b8.7/ide-projects.png", [Projects: project detail with Status/Artifacts, build/check/test actions, clones and scrapbooks.])

A project is a durable record with a spec, build artifacts, status and a native licence bundle:

- *Build/Rebuild* runs a durable build job and stores artifact SHA-256 plus the licence bundle;
- *Update* changes the spec/picks; *Test* runs the cargo test check in the project cwd and links
  to Jobs/Problems;
- *Delete* deletes the record/artifacts, not your source folder;
- *Licence bundle* exports the attribution/licence closure.

A project can be created from a library pick (scaffold), a vendor-into-folder flow, or a sample
workspace registration. Project records are JSON/SQLite-backed and validated; a build is one job per
project at a time.

#heading(level: 2)[Repositories and the native repo scraper]

#shot("../evidence/b8.12/ide-library-repos.png", [Repositories: native catalogue/index of an owned clone or registered directory.])

The Scrapbooks/Repositories surface manages native repository scrapbooks:

- *add* clones a Git URL shallowly with depth/branch/name, confined under the data root;
- *scan* detects Rust workspaces/packages (members/globs/deps/lines/tests), JS/TS packages,
  Python modules, docs, licences and CI files; it writes `scan.json` and copies nothing;
- *extract* applies a licence policy (`permissive`, `index-only`, `all`), budget/exclusion rules,
  writes per-candidate `SCRAP.md`, hashes, catalogue/inventory/llms/ATTRIBUTION/report, and can run
  `cargo check` with honest pass/fail/unverified;
- *refresh* fast-forwards only, refuses divergence, supports dry-run via `git archive`, updates only
  changed candidates and re-pins/CHANGES;
- *search* uses a per-book SQLite FTS5 index (incremental; corrupt index quarantined and rebuildable);
- *context* produces a byte-bounded pack; *report* produces Markdown/PDF.

A watcher on the clone's Git refs records `update_available`; auto-refresh is opt-in and runs one
refresh job when the clone advances. No watcher means no polling storm.

#heading(level: 2)[Scrapbooks]

#shot("../evidence/gaps-scrapbook-project/ide-scrapbook-report.png", [A scrapbook report with real catalogue entries and a download for Markdown/PDF.])

A scrapbook is a native catalogue of selected files/entries with size/SHA-256/language/licence. It
can be created from a workspace or an import, report Markdown/PDF, bundle deterministically (STORE
zip) and be imported by another codedon. The PDF is generated from the same typed model as the
Markdown (no browser/print intermediate).

#heading(level: 2)[Library/project troubleshooting]

#table(
  columns: (1.3fr, 2.8fr),
  stroke: 0.5pt + luma(205),
  inset: 5pt,
  table.header([Symptom], [Action]),
  [Library not configured], [Choose a root or set `CODEDON_LIBRARY_ROOT`; the UI shows the exact unconfigured state.],
  [Record copy refused], [Licence evidence is missing/NOASSERTION or the destination is untrusted; read the refusal.],
  [Scaffold/build failed], [Open the job log; the project record/artifact is only recorded on success.],
  [Repo scan finds no candidates], [The clone/licence/project files are not detected; check scan.json and the repo layout.],
  [Refresh refuses], [The clone diverged; reconcile manually (fast-forward only). A dry-run writes nothing.],
  [Index corrupt], [The per-book index is quarantined/recreated; run Refresh index/reindex.],
  [Report PDF differs], [Use the engine report route; the PDF and Markdown come from the same model and the PDF is deterministic for the record.],
)
