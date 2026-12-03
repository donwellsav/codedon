# Phase B5 evidence — tasks, tools, convert, recipes, the Tools activity and the dock

*2026-12-02. Phase B5 of [`PARITY.md`](PARITY.md), against head `52d039d` + this landing (the B5
research record is [`research/phase-b5-tools.md`](research/phase-b5-tools.md)). Governing decisions:
[`rebuild-core-architecture.md`](rebuild-core-architecture.md) §2.4, §3, §4.1 E2, §8, §10, §12, §14;
[`DECISIONS.md`](DECISIONS.md) 1–4; the B1/B2/B3/B4 records.*

**Status in one sentence.** B5 is **complete**: the engine half (task detection, the tool registry,
the MCP client host, the fmtmcp sidecar, convert, the security scan, recipe evidence jobs, the Rust
scaffolder/vend, contract revision 12) landed at `52d039d`; this landing adds the **webview half**
(the Tools activity, the shared bottom dock with Tasks/Tools/Output tabs, the task picker/run/log
tail, the tool cards with consent, the convert sheet, the recipes view, the security-scan table, 12
new shell commands in the allowlist/capability/bindings triple), **SQLite migration 0003** (which
replaces `<data>/b5/state.json`), the **engine route matrix tests**, the **real-sidecar convert
proof**, the **perf numbers** and the **`tools/fmt` CI/deny gate**. What B5 still does not prove is
listed in §10 — honestly, item by item.

---

## 0. Result table

| gate | result |
| --- | --- |
| **G-B5-1 task detection** | `codedon-jobs::tasks` (new module): Cargo workspace/members/bins, Node npm/pnpm/yarn/bun by lockfile, Python pytest/uv/pyproject scripts, Make targets, `just` via a bounded `--dump --dump-format json` probe, `.codedon/tasks.json`; caps 48/30/24/depth 3; kind order; warnings; 30 s cache. **25 unit tests**, including a child-process purity test proving cargo/npm/pytest/make are never spawned. |
| **G-B5-2 task run** | `POST /v1/tasks/run` resolves the id through a fresh detection, appends the client's **argument values** (each one argv entry), re-validates with `codedon_jobs::process::validate_argv`, confines the cwd, and submits `JobSpec::task` — **no second spawn path**. The engine matrix test asserts a real `custom:probe` run is a `task` job; the UI test asserts `; rm -rf /` reaches the command layer as **four argument values**. |
| **G-B5-3 jobs integration** | every B5 run is a B3 job: task, `tool_floorplan`, `tool_rust_build`, `tool_rust_analyze`, `tool_rea_install/launch/stop`, `tool_rea_connect/tools/call`, `recipe`, scaffold/vend native jobs. `GET /v1/jobs`, log paging, cancel and retry are unchanged; the B5 test waits for the task job in `/v1/jobs`. |
| **G-B5-4 tool detection** | `codedon-engine::b5` detection matrix for Floorplan / Rust Anything / REA / fmtmcp: status `ready\|needs_build\|needs_install\|installed\|unavailable\|missing`, source `env\|installed\|configured\|missing`, honest `version: null`, `last_run` and consent **read from migration 0003**, 30 s cache with `refresh`. `--version` probes are bounded (2 s), never a hot-path spawn. |
| **G-B5-7 REA lifecycle (partial)** | install is a consent-gated npm job; launch spawns the MCP server through the jobs process guard at `127.0.0.1:7799`; stop kills only a process the engine launched; connect/tools use the real MCP client. **Owed:** the `call` action is still `invalid_request`, and the lifecycle was not run against a real REA install (the npm install is a ~325 MB network action this host did not perform). |
| **G-B5-8 MCP host** | `crates/mcp-host` (16th workspace crate): stdio over the jobs guard, streamable HTTP over a first-party hyper loopback backend (no reqwest/TLS), the fmtmcp five-tool client and the REA read-only prefix allowlist. ~10 tests, including the real fmtmcp sidecar and an axum loopback server. **New in this landing:** the real-sidecar `fmt_convert` call was found to be broken (see §7) and fixed. |
| **G-B5-9 convert** | `POST /v1/convert` + `GET /v1/convert/capabilities`; typed request, filename rule, 5 MiB decoded cap, targets `md\|txt\|html`, dropped-content report, one fresh fmtmcp sidecar per conversion over MCP. **New:** an end-to-end route test drives the **real** fmtmcp binary (`tools/fmt/target/{release,debug}`) — markdown bytes in, HTML out, `server_version 2.0.0`, audit line — and skips honestly when the sidecar is not built. |
| **G-B5-14 security scan** | `codedon-core::secrets` (shared `ignore` matcher, per-line classifier, filename classes, binary/too-large/unreadable skips, 1,000-finding cap) + `GET\|POST /v1/security/scan`. The engine matrix test plants an AWS-key-shaped line and asserts the response **never contains it**; the UI test asserts the grouped table carries only rule/kind/line/path. |
| **G-B5-13 recipes** | `GET /v1/recipes`, `GET /v1/recipes/{id}`, `POST /v1/recipes/{id}/run`: catalog from `<library root>/recipes/*`, run copies the crate into `<data>/recipes/<id>/<job>/`, `cargo run --quiet` **with `--offline` unless `allow_network`**, 600 s cap, `recipe-evidence/1` document with artifact SHA-256s, `confirm:"call"` required. The run's **newest** evidence row and audit line are migration 0003 rows. |
| **G-B5-11/12 scaffolder/vend** | Rust port in `codedon-library::scaffold`: format-preserving `toml_edit` manifest rewrite, `include_str!` templates with a strict token substitution table (unknown token = typed failure), `Stage` (create beside the target, apply/discard atomically), licence gate before any write, old result envelope; 9 unit tests + engine-native `scaffold`/`vend` jobs (now with `scaffold.run`/`vend.run` audit lines). |
| **G-B5-15 contract** | **revision 12**: 156 routes (was 141), 400 goldens (was 362), 37 event types, 177 error codes, 37 new TypeScript types; `schema_digest=fnv1a128:b53456b7a2ebabbc1245dbebd59230d9`. |
| **G-B5-16..18 UI** | **LANDED in this landing.** Tools activity (Tasks/Tools/Convert/Recipes/Security scan as React Aria tabs), the shared bottom dock (Tasks/Tools/Output/Debug via the new `Dock` + `DOCK_TABS` descriptor primitive, reusable by B6), the task picker/run/log tail, the tool cards (detect/source/version/consent/revoke/last-run/action), the convert sheet (5 MiB + dropped report), the recipes view, the scan table. 12 new shell commands across handler/allowlist/`capabilities/main.json`/`commands.json`/`commands.ts`. **6 Playwright tests × Chromium + WebKit = 12 passed**, zero axe violations, keyboard-only paths. **Vitest +16 view-model tests (238 total).** |
| **G-B5-19 boundaries** | argv-only everywhere; client paths never reach a child (`root` is a workspace id); tool/recipe/scaffold writes land in the data dir or a stage; non-loopback MCP refused before a socket; the REA write allowlist is a test; the scan masks. The UI's `parseTaskArgs` splits typed lines into argv values with no shell, no expansion. |
| **G-B5-20 hygiene** | see §8: fmt/clippy/test/deny/DAG/third-party/UI all run. `cargo test --workspace --locked` — **75 suites ok, 1,167 tests, 0 failed** (one retry at `--jobs 2` after the host's paging file refused a parallel link; an OS resource limit, not a test failure). Clippy `-D warnings` clean; `cargo deny check` ok; DAG 16 crates; THIRD_PARTY ok; Vitest 238; Playwright B5 12. |
| **G-B5-21 performance** | **MEASURED** in `crates/engine/tests/b5.rs` against a real `codedond` over loopback (debug build): **cold `GET /v1/tasks` 5.5 ms, cold `GET /v1/tools` 102.6 ms (version probes), warm tasks 3.93 ms, warm tools 3.07 ms** (n=10). Budget asserted < 250 ms warm. |
| **G-B5-22 exit/edge** | empty project → empty task list + warnings (test); no tool installed → `missing`/`needs_install` cards with hints (matrix); unknown workspace → 404 typed code; no sidecar → convert `tool_missing`; no library root → recipes list says so; no grant → `tool_consent_required` (422) then `confirmation_required` (409). |
| **G-B5-5/6 real tools** | **detection only, measured here:** the routes run on this host and the matrix test reads the real environment (Node 26 and the Rust toolchain are present; Floorplan, Rust Anything and REA binaries are not installed/configured, so their cards are honestly `missing`). The **real fmtmcp sidecar** was exercised end to end (§7). |
| **migration 0003** | `crates/storage/migrations/0003_b5_tools.sql`: `tool_consents`, `tool_installs`, `tool_runs` (12 per tool), `task_runs` (200 per root), `recipe_runs`, plus an `audit_log(kind, at)` index. Typed Tier-0 writes and bounded typed reads; a previous-version fixture upgrade test seeds v2 rows and asserts they survive; `<data>/b5/state.json` is no longer written (the engine test asserts the directory is absent). |

Measured counts (this landing):

```text
workspace crates        16
contract revision       12
routes                  156
goldens                 400
event types             37
error codes             177
schema migration        3 (0001, 0002, 0003)
cargo test --workspace  75 suites ok / 1,167 tests
clippy -D warnings      clean
deny                    advisories/bans/licenses/sources ok
DAG                     every edge points down
fmtmcp sidecar          fmt/build/test/deny/THIRD_PARTY gates run in their own CI job
Vitest                  238 passed (24 files; +16 B5 view-model tests)
Playwright B5           12 passed (6 tests × chromium + webkit), 0 axe violations
warm /v1/tasks          3.93 ms (n=10, real daemon, debug build)
warm /v1/tools          3.07 ms (n=10)
```

---

## 1. Task runner (unchanged engine half, now UI-visible)

Detection sources, caps, kind order, warnings and the 30 s cache are as recorded in the previous
B5 record. The parity points this landing adds UI evidence for:

- **argv only.** The picker's argument line is split locally by `parseTaskArgs` (double quotes,
  backslash escapes, no expansion, no shell); the Playwright capture types `; rm -rf /` and asserts
  the command layer received `[ ";", "rm", "-rf", "/" ]` — never one shell string.
- **a run is a job.** `POST /v1/tasks/run` answers 202 with the durable `JobView` and the task plan;
  the dock's Output tab and the Tasks panel tail the same `GET /v1/jobs/{id}/log`.
- **the picker says why it is disabled.** `taskActionState` returns the reason ("open or register a
  workspace first", "pick a task first") and the UI renders it next to the disabled button.

## 2. Tool registry, consent and the MCP host

Unchanged engine surface, plus:

- **Consent is now a Tier-0 row** (`tool_consents`) and an audit line, not a JSON map: grant/revoke
  commits before the response and survives a restart. The engine matrix test grants, restarts the
  daemon on the same data directory, and asserts `consent_granted` is still true; it then revokes and
  reads the row and the `tool.consent` audit kinds from SQLite.
- **A mutating action needs two things**: the grant and `confirm:"call"`. The matrix test asserts
  422 `tool_consent_required` before the grant and 409 `confirmation_required` after it without the
  token; the Playwright capture asserts the UI sends `confirm:"call"` only after the click on the
  granted card.
- **The card is data**: status/source/version/path/detection/notes/docs/actions all come from
  `/v1/tools`; a version detection could not prove renders as `unverified`, and every disabled
  action shows the engine's hint.

## 3. Convert, scan and recipes (with real evidence)

- **The real sidecar found a real bug.** `FmtSidecar::convert` passed a `target` argument, which
  fmtmcp 2.0.0 refuses ("unknown argument `target`; its arguments are: out, path") — the target is
  the output file's extension. With no real sidecar staged, the unit path never noticed; the new
  end-to-end test did. The fix derives target from the `out` extension (and validates it); the route
  now returns a real converted document. This is exactly why V3 forbids mocked channels.
- Convert caps are enforced **before** sidecar work: the matrix test asserts a path-shaped filename
  → 422, a `pdf` target → 422, 5 MiB + 1 decoded bytes → 413, and a valid request without a sidecar
  → 404 `tool_missing`.
- The scan test plants an AWS-key-shaped value and asserts the response JSON does not contain it;
  the UI tables show rule/kind/line/path only.
- Recipes answer their honest empty state when no library root is configured, and a run refuses
  without the confirmation token (409) and then reports `recipe_not_found` (404).

## 4. The webview half

### Shared bottom dock (build once, B6 reuses)

`src/lib/model/dock.ts` is the primitive: `DockTabDescriptor` (id, label, panelLabel, shortcut, hint),
`DOCK_TABS` (tasks · tools · output · debug), and pure `toggleDock/openDock/activateDock/closeDock/
dockAnnouncement` rules. `src/components/dock/Dock.tsx` is the only renderer: React Aria `Tabs` with
real tab/tabpanel semantics, a labelled close button, and a panel body only for the active tab (a
closed dock adds nothing to the accessibility tree). B4's Debug panel and B5's three tabs mount into
it; B6 adds a tab by appending a descriptor.

### Tools activity

`ToolsView` is a React Aria `Tabs` over five surfaces, each a pure view-model + component pair:

| surface | what it shows | what it never does |
| --- | --- | --- |
| Tasks | detection groups, filter, argv preview, argument line, run, bounded log tail, warnings | compose a shell string / run anything itself |
| Tools | four cards: status word + source, licence, version (or "unverified"), path, detection facts, notes, docs, action buttons with reasons, consent grant/revoke, last-run rows | invent a status/version, enable an unconsented mutating action |
| Convert | the sidecar's target list, file picker, 5 MiB/filename validation, dropped-content table, result facts | claim a conversion the sidecar did not answer |
| Recipes | catalog, README, provenance, last evidence run, network flag, confirmation checkbox | fabricate a receipt |
| Security scan | summary sentence, findings-by-rule table, path:line rows, skipped rows | display or store matched text (the engine never sends it) |

12 shell commands (`tasks_list`, `task_run`, `tools_list`, `tool_get`, `tool_run`, `tool_consent`,
`convert_capabilities`, `convert`, `security_scan`, `recipes_list`, `recipe_get`, `recipe_run`) are
thin typed proxies; each is in `COMMAND_ALLOWLIST`, `capabilities/main.json`, the
`generate_handler!` registry, the bindings `command_metadata!` list and `commands.ts`. The bindings
drift gate regenerated `commands.json`.

**A B4 defect found while wiring the dock:** the 16 `dap_*` handlers were allowlisted and
binding-generated in B4 but **missing from `generate_handler!`** — a runtime "command not found"
that the metadata-based drift test could not see. B5 adds them to the registry (one line of
evidence: the dock and the Activity bar now register the same command set they advertise).

## 5. Migration 0003

`crates/storage/migrations/0003_b5_tools.sql` is additive and forward-only. It holds:

- `tool_consents(tool PK, granted, granted_at, updated_at)` — Tier-0,
- `tool_installs(tool PK, version, install_dir, url, pid, launched_at, updated_at)` — the REA
  install/server record,
- `tool_runs(id, tool, action, job_id, root_label, started_at, finished_at, exit_code, ok,
  created_at)` — the newest 12 per tool are kept, `UNIQUE(tool, job_id)`,
- `task_runs(id, root_label, task_id, job_id, created_at)` — newest 200 per root,
- `recipe_runs(id, recipe, job_id, exit_code, duration_ms, ran_at, allow_network, evidence_path,
  created_at)` — `UNIQUE(recipe, job_id)`,
- an `audit_log(kind, at)` index for the consent/run history (the rows themselves are the existing
  `audit_log`; the kinds written are `tool.run`, `tool.build`, `tool.install`, `tool.launch`,
  `tool.stop`, `tool.rea_call`, `tool.convert`, `task.run`, `scaffold.run`, `vend.run`,
  `recipe.run`, `security.scan`).

Typed Tier-0 writes (`Write::UpsertToolConsent/ToolInstall/ToolRun/TaskRun/RecipeRun`) and bounded
typed readers (`ReadOnly::tool_consents/tool_run(s)/tool_install/task_runs/recipe_runs`) live in
`codedon-storage`; the engine loads the small in-memory card/recipe view once at start and updates it
as rows are written. **`<data>/b5/state.json` is gone** — the engine test asserts the `b5/` directory
is absent after a run, and a grant survives a daemon restart.

Tests: `the_previous_version_fixture_upgrades_to_the_b5_tables_and_keeps_its_rows` (builds a v2
database with seeded settings/job rows, upgrades, asserts rows survive and all five tables exist and
start empty), `the_b5_migration_keeps_the_public_vocabulary_constrained` (CHECKs + UNIQUE), and
`the_b5_rows_round_trip_through_the_writer_and_the_typed_readers` (grant→revoke, install, run,
task-run, recipe-run through the real writer thread).

## 6. Commands actually run

```text
cargo fmt --all --check                                              ok
cargo clippy --workspace --all-targets --locked -- -D warnings       ok
cargo test --workspace --locked --jobs 2                             75 suites ok, 1,167 tests
cargo test -p codedond --test b5 -- --nocapture                      6 passed
cargo test -p codedon-storage --locked                               green (migration 0003 tests)
cargo deny check                                                     advisories/bans/licenses/sources ok
python tools/check_dag.py                                            16 crates, every edge down
python tools/gen_third_party.py --check                              ok
pnpm typecheck / lint / fmt:check                                    ok / ok / ok
pnpm test                                                            238 passed
npx playwright test e2e/b5.spec.ts                                   12 passed (chromium + webkit)
pnpm bindings:export                                                 commands.json regenerated (+72 lines)
cargo test --features custom-protocol (src-tauri shell)             ok (bindings/allowlist/capability consistency)
cargo fmt -p fmtmcp --check (tools/fmt)                              ok
cargo build --release --locked (tools/fmt)                           ok
cargo test -p fmtmcp --locked (tools/fmt)                            3 passed
cargo deny --manifest-path tools/fmt/Cargo.toml \
  --config tools/fmt/deny.toml check                                 advisories ok, bans ok, licenses ok, sources ok
python tools/gen_fmt_third_party.py --check                          ok
```

## 7. Files (this landing's slice)

- storage: `crates/storage/migrations/0003_b5_tools.sql`, `src/{migrations,db,write,lib}.rs`.
- engine: `crates/engine/src/b5.rs` (migration-0003 persistence, audits, async consent),
  `src/http/mod.rs` + `src/http/b5.rs` (writer wiring, async handler), `crates/mcp-host/src/fmt.rs`
  (the real `fmt_convert` argument shape), `crates/engine/tests/b5.rs` (route matrix, real sidecar,
  perf).
- shell: `apps/codedon/src-tauri/src/commands/{b5.rs,mod.rs,allowlist.rs}`,
  `capabilities/main.json`, `tests/bindings.rs` (+ the 16 DAP registrations).
- web: `src/lib/api/commands.ts`, `src/lib/api/generated/commands.json`,
  `src/lib/model/{dock,b5}.ts` + `__tests__/b5.test.ts`, `src/components/dock/Dock.tsx`,
  `src/components/b5/{ToolsView,TasksPanel,ToolsPanel,ConvertPanel,RecipesPanel,ScanPanel}.tsx`,
  `src/components/b5/b5.css`, `src/components/{AppShell,ActivityBar}.tsx`, `src/components/shell.css`,
  `src/lib/model/shellReducer.ts`.
- e2e: `e2e/b5Fixtures.ts`, `e2e/bridge.ts`, `e2e/b5.spec.ts`.
- gates/tools: `.github/workflows/ci.yml` (B5 steps + the `fmt-sidecar` job), `tools/fmt/deny.toml`,
  `tools/fmt/THIRD_PARTY.md`, `tools/gen_fmt_third_party.py`.

## 8. Honest limits — what B5 still does not prove

1. **The 12 real recipes were not executed.** The catalog/evidence path is implemented and
   exercised against the empty/refusal states; this host has no configured library root and running
   twelve cargo builds against the read-only `../scraplibrary` checkout was not attempted. The run
   path is the same `cargo run --offline` job the recipe crate's own README uses.
2. **Floorplan, Rust Anything and REA are detection-only here.** Their binaries/packages are not
   installed on this host, so their cards are `missing`/`needs_install`/`needs_build`; no tool map,
   analyze plan or MCP call ran. The detection matrix, argv construction and consent gating are
   tested; a real run needs the tool installed.
3. **`rea.call` is still `invalid_request`** (the action's argument shape is not modelled), and the
   REA install/launch lifecycle was not run against the real npm package (~325 MB, network).
4. **The 264-check fmtmcp negative suite is not ported** into this repo's gate. The real sidecar is
   exercised for the capability handshake and one real conversion (markdown→HTML); the sidecar
   workspace's own tests/build/fmt/deny/THIRD_PARTY gates now run in CI, but its hostile-input
   suite remains upstream's.
5. **The Playwright captures drive the production bundle against the typed command bridge**, not a
   real `codedond` (the repo's V3 rule: the bridge speaks the real wire shape; the engine half is
   separately exercised by the `codedond` matrix tests). The real-app launch smoke remains step 12.
6. **`just`'s JSON shape and the REA `--version`/engine range** are unverified against a real `just`
   (absent here); both fail closed (`just_unsupported`, `needs_install`), never crash.
7. **Perf is a debug build on this host.** Cold `GET /v1/tools` includes real `--version` probes
   (node/cargo/npm, 102.6 ms); a release build is not measured. The number is a budget regression
   guard, not a product promise.
8. **`cargo test --workspace` needed one retry at `--jobs 2`** on this host: the first run hit
   Windows' "paging file is too small" while linking many test binaries in parallel (an OS resource
   limit, not a test failure). CI runners have more headroom and run the same command.

## 9. B6 start (settings/search/quick-open)

- **Reuse the new dock primitive.** `src/lib/model/dock.ts` + `components/dock/Dock.tsx` are the
  shared tab-descriptor primitive B5 built so B6 does not invent a second panel. Add a B6 descriptor
  to `DOCK_TABS` and a panel body; the persisted geometry/active tab belongs in B6's settings model.
- **Settings reads migration 0003**, not a third store: the consent grants are `tool_consents` rows
  and the consent/run history is the `audit_log` kinds listed in §5. A Settings "Tools & consent"
  section should render that read-only history plus the existing revoke action (`tool_consent`).
- **Contract**: B5 is revision 12; B6 starts at 13 with the golden/bless/CHANGELOG loop already
  exercised three times (10→11→12). The `serde_json/preserve_order` fixture trap
  (B5 record §4) still applies to any new fixture containing a `Value` map.
- **Search**: `/v1/search/*` and the index already exist; B6 is ranking + UI. The
  `GET /v1/tasks`/`GET /v1/tools` query shapes are the precedent for new read routes.
- **B4 caveat**: the DAP handler registration was completed in this landing (16 commands), so B6
  can rely on the documented command surface without a runtime surprise.
