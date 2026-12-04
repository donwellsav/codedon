#import "lib.typ": *

#heading[Jobs, workflows, checks and changes]

These four surfaces are how codedon turns long-running work into observable, recoverable state. They
share the engine's durable job runner and its SQLite records.

#shot("../evidence/parity/ide-panel-output.png", [The bottom Output dock. Long-running work reports through jobs and the output/console surfaces rather than blocking the UI.])

#heading(level: 2)[Jobs]

A job is a durable record with a kind, phases, log, cancel/retry state and a result. Jobs include
builds, clones, checks, workflows, adapter installs, remote Git operations, LSP runnables and stages.

Lifecycle:

```text
queued → running → succeeded | failed | cancelled | interrupted
```

- *cancel* requests cooperative tree-kill; a job that cannot be canceled immediately says so.
- *retry* is a new run with the stored argv/kind; the original record remains.
- *interrupted* is set by startup recovery, never by a graceful cancel.
- Logs are capped (500 KB) with a truncation marker; the route serves bounded tails and a bounded
  cached reader so polling does not re-read the whole file.
- A job list is workspace-scoped; an unknown id is a typed 404.

The Jobs activity shows phase, elapsed time, log tail and actions. Long jobs have a progress log,
not a fake percentage.

#heading(level: 2)[Checks]

A check is a durable job that runs a project verification command and stores a structured
`check-result/1`:

- `cargo check`, `cargo test`, or a project test run;
- optional workspace-relative cwd (confined);
- parsed rustc/libtest diagnostics with counts;
- a 30-second result cache; `refresh` bypasses it;
- status pass/fail/unverified with the real command and exit code.

Checks feed Problems, the project Test action and workflow `check` steps. A check that did not run is
never reported as passing.

#heading(level: 2)[Workflows]

A workflow is a JSON DAG (`workflow/2`) with steps and `needs` edges. Executors:

| Executor | Use |
| --- | --- |
| `command` | argv-only process, durable job, captured log/exit |
| `tool` | a declared tool invocation through the tool runner |
| `check` | the check job/result above |
| `route` | a closed route allowlist (`receipt.seal`, `library.verify`, …) |
| `notify` | a deterministic rendered notification/document |
| `gate` | durable human decision with TTL/deny reason |

Workflows validate duplicate ids, cycles, missing `needs`, shell-looking argv, unsafe paths,
timeouts and template references. A run is a durable job; every step transition is written before its
SSE frame. Gates persist across restart; an expired/denied gate fails the run. Resume continues only
safe steps. A successful run writes a `workflow-receipt/1` and can seal it as a B2 receipt.

`receipt.seal` gives the run an owned receipt context: a pre-minted id is written before the store
write, so a crash/resume reuses it. If no explicit evidence is supplied, the run's executed
command/tool/check/route/notify steps are auto-collected as evidence (T2/T3, see Chapter 14); skipped
or failed steps refuse the seal. `library.verify` verifies the configured catalog/entry set and fails
the step on any problem.

#heading(level: 2)[Changes: the staged workspace]

#diagram("diagrams/apply-journal.svg", [Apply phases and recovery. The journal is the durable record of intent; recovery classifies targets by hash.])

The Changes surface is a sandboxed staging area:

1. *Create* a stage from the workspace (a bounded copy, respecting ignore rules and symlink policy).
2. *Edit/inspect* the staged copy; diff rows show path/status and hunks.
3. *Apply* selected files to the real root with all-or-nothing semantics: validate every path and
   base digest, write temps, replace/delete, and roll back on failure.
4. *Discard* removes the stage without touching the root.

Apply writes a journal (`apply-journal/1`) with stage id, plan digest, per-row pre/post hashes, temp
names and a phase before the first side effect. On startup/next open, the engine reconciles:

- target matches post-image → settled;
- target matches pre-image/absence with every pending body present → roll forward;
- otherwise, verified backups → roll back;
- otherwise → leave the stage `stale` with a journal and a report. It never guesses.

A second concurrent apply is refused. A crashed apply is reported with audit/log lines, and the root
is left uniform or explicitly unresolved.

#heading(level: 2)[Tools and tasks]

Tools are a catalog of available local capabilities (format conversion, recipes, library tools, REA,
etc.). A tool declares its input schema and availability. Running a tool goes through the engine's
tool route with consent where required; unavailable tools state the missing dependency. Tasks are
detected project commands and are run as durable jobs, not as a hidden `cmd.exe`.

#heading(level: 2)[Problems]

Problems merges check and language-server diagnostics. It is the operational view for both: source,
severity, code, path:line and message. Click a row to open the editor at the position; the same data
paints the editor gutter. A filter that hides every row is shown as a filter state, not as "no
problems".

#heading(level: 2)[Work troubleshooting]

#table(
  columns: (1.3fr, 2.8fr),
  stroke: 0.5pt + luma(205),
  inset: 5pt,
  table.header([Symptom], [Action]),
  [Job log empty/garbled], [The job may still be queued or the log was truncated; check phase and the log meta.],
  [Workflow stuck on a gate], [A durable gate is waiting for a decision; open the run and decide, or let its TTL expire (it fails, not succeeds).],
  [Workflow step skipped], [A closed route/executor may lack context; the step result names the reason.],
  [Apply says stale], [The root or stage changed; reconcile/re-create the stage. Do not force a write.],
  [Crash during apply], [Restart the engine; startup reconcile reports recovered/unresolved. Check the stage note/log.],
  [Check says unverified], [The command did not run (missing toolchain/config); the check status is not a pass.],
  [Test action refuses], [The project has no Cargo test command or the cwd is invalid; read the typed refusal.],
)
