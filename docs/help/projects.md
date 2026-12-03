# Projects

Projects turn library picks into a built artifact in a workspace. The whole loop is durable: create
is a job, rebuild is a job, and the result is stored on the project row with its SHA-256.

## Creating a project

The **Projects** activity asks for a trusted, registered workspace, a project name and one or more
library picks. The engine validates the name and the picks, writes the project definition and starts
the `project_scaffold` job. The row is visible immediately; its status moves `idle → building →
ready` (or `failed`) as the job settles.

## The project row

- **Spec** — the stored definition (`name`, root workspace, picks, options). Edit it and the engine
  re-validates; a rebuild uses the stored spec, so the row is the truth.
- **Artifacts** — the files the build wrote, each with its stored SHA-256. The download route
  returns the artifact bytes; a second read re-hashes and refuses on drift.
- **Bundle** — a deterministic ZIP of the project's artifacts and the licence files.
- **Licence bundle** — attribution files for the picks, written next to the artifact.
- **Test status** — the UI derives it from the engine's check records for the project directory; a
  test run is an ordinary check job, so it has the same log, cancel and retry as every check.

Rebuild and update are explicit actions; the old "update" and "rebuild" behaviours are separate
routes so the UI never has to guess which one ran.

## Clones

A clone is an argv-only `git clone` child under the engine data directory, chained into a project
when the clone succeeds. Pull and checkout are explicit verbs; the clone list shows the last
operation and its result. No credential helper is invoked by the engine: a private remote is the
user's git configuration, not codedon's.

## Scrapbooks

A scrapbook is a named collection of records with a native catalogue. Rows can be added, imported
from a `codedon-scrapbook/1` document, or removed. A scrapbook renders
`report.md` and a deterministic `bundle.zip`; the PDF form is served by the engine's native report
renderer when it is available and reports its unavailability honestly otherwise. Import never
executes anything from the scrapbook; it only reads the documented JSON shape.

## What is not a project

A workspace opened just for editing is not a project; projects carry a stored definition and build
jobs. Deleting a project removes its row and artifacts, never the workspace.
