# Phase B5 evidence — tasks, tools, convert, recipes (partial: engine + contracts landed, UI owed)

*2026-12-02. Phase B5 of [`PARITY.md`](PARITY.md), against head `97400e1` + the B5 research record
([`research/phase-b5-tools.md`](research/phase-b5-tools.md)). Governing decisions:
[`rebuild-core-architecture.md`](rebuild-core-architecture.md) §2.4, §3, §4.1 E2, §8, §10, §12, §14;
[`DECISIONS.md`](DECISIONS.md) 1–4; the B1/B2/B3/B4 records.*

**Status in one sentence.** The **Rust/engine half of B5 lands complete and measured** — task
detection, the tool registry, the MCP client host, the fmtmcp sidecar, convert, the security scan,
recipe evidence jobs, the Rust scaffolder/vend, contract revision 12 and the engine routes — and the
**webview half (Tools activity, Tasks/Tools/Output dock, Playwright captures) is explicitly owed**:
it was cut late in the phase rather than half-built, and every hook it needs (typed bindings,
routes, events) is in place. §7 lists the debt precisely.

---

## 0. Result table

| gate | result |
| --- | --- |
| **G-B5-1 task detection** | `codedon-jobs::tasks` (new module): Cargo workspace/members/bins, Node npm/pnpm/yarn/bun by lockfile, Python pytest/uv/pyproject scripts, Make targets, `just` via a bounded `--dump --dump-format json` probe, `.codedon/tasks.json`; caps 48/30/24/depth 3; kind order; warnings; 30 s cache. **25 unit tests**, including a child-process purity test proving cargo/npm/pytest/make are never spawned (fake binaries on the child's PATH write a marker; the marker is absent). |
| **G-B5-2 task run** | `POST /v1/tasks/run` resolves the id through a fresh detection, appends the client's **argument values** (each one argv entry — `; rm -rf /` is one entry), re-validates with `codedon_jobs::process::validate_argv`, confines the cwd, and submits `JobSpec::task` (30 min, 500 KB log, tree kill, retry rules) — **no second spawn path**. |
| **G-B5-3 jobs integration** | every B5 run is a B3 job: task, `tool_floorplan`, `tool_rust_build`, `tool_rust_analyze`, `tool_rea_install`, `tool_rea_launch`, `tool_rea_stop`, `recipe`, scaffold/vend native jobs. `GET /v1/jobs`, log paging, cancel and retry are unchanged. |
| **G-B5-4 tool detection** | `codedon-engine::b5` detection matrix for Floorplan / Rust Anything / REA / fmtmcp: status `ready\|needs_build\|needs_install\|installed\|unavailable\|missing`, source `env\|installed\|configured\|missing`, honest `version: null`, `last_run` and consent loaded from the data-dir state; 30 s cache with `refresh`. `--version` probes are bounded (2 s) and never a hot-path spawn. |
| **G-B5-7 REA lifecycle (partial)** | install is a consent-gated npm job (`npm install --prefix <data>/tools/rea --save-exact rea-agents@6.9.0`); launch spawns the MCP server through the **jobs process guard** at `127.0.0.1:7799` and stores the guard; stop kills only a process the engine launched; connect/tools use the real MCP client. **Owed:** the `call` action (its argument shape is not modelled yet — it answers `invalid_request`) and REA against a real install. |
| **G-B5-8 MCP host** | new `crates/mcp-host` (16th workspace crate): **stdio** via `rmcp` `transport-async-rw` over `codedon-jobs`' argv/env/tree guard (`process::spawn_piped`), **streamable HTTP** via `rmcp`'s backend-agnostic client transport and a **first-party hyper loopback backend** (no reqwest, no TLS, non-loopback refused before any socket). Tests: fake stdio server (handshake/list/call/error-result/large-result cap/child-death/restart) + **the real fmtmcp sidecar** (five `fmt_*` tools, negotiated identity) + axum loopback server (bearer header, list/call, non-loopback refusal, closed port). ~10 tests. |
| **G-B5-9 convert (partial)** | `POST /v1/convert` + `GET /v1/convert/capabilities`; the request is typed, the filename rule is enforced, 5 MiB decoded cap, targets `md\|txt\|html`, the dropped-content report is projected, and a **fresh `fmtmcp` sidecar per conversion** is driven over MCP with the conversion's own temp dir as both roots (never the user's tree). **Owed:** the full 264-check hostile-input suite port and an end-to-end route test with a real docx. |
| **G-B5-14 security scan** | `codedon-core::secrets` (content scan over the shared `ignore` matcher, per-line `secret::classify_content`, filename classes, binary/too-large/unreadable skips, 1,000-finding cap) + `GET\|POST /v1/security/scan`. Findings are `{path,kind,line,rule}`; a test proves the matched text never appears in the response JSON. |
| **G-B5-13 recipes** | `GET /v1/recipes`, `GET /v1/recipes/{id}`, `POST /v1/recipes/{id}/run`: the catalog is read from `<library root>/recipes/*`, the run copies the crate into `<data>/recipes/<id>/<job>/`, runs `cargo run --quiet` **with `--offline` unless `allow_network`**, caps at 600 s, and writes a `recipe-evidence/1` document with artifact SHA-256s (Cargo.lock + the job log). Consent (`confirm:"call"`) is required; no `receipt/2` is fabricated. |
| **G-B5-11/12 scaffolder/vend** | Rust port in `codedon-library::scaffold` (format-preserving `toml_edit` manifest rewrite: dev-deps stripped, `workspace = true` hoisted, path deps rewritten to the closure, `[lints]`/`[patch]`/`[workspace]` removed), `include_str!` templates with a strict token substitution table (unknown token = typed failure), a [`Stage`] that writes beside the target and applies/discards atomically, licence gate before any write (reusing `copy_entry`'s re-hash + SPDX decision), and the old result envelope (`ok,dest,zip,check,crates,parts,ci,picked,offline`). 9 unit tests + engine-native `scaffold`/`vend` jobs. |
| **G-B5-15 contract** | **revision 12**: 156 routes (was 141), 400 goldens (was 362), 37 event types (35 + `tool.status`/`tool.consent` in a new `tool` family), 177 error codes (+25 B5 codes), 37 new TypeScript types generated; `schema_digest=fnv1a128:b53456b7a2ebabbc1245dbebd59230d9`. CHANGELOG has the two-"convert"s sentence. |
| **G-B5-19 boundaries** | argv-only everywhere (the one `.cmd` shim is the job guard's); client paths never reach a child (`root` is a workspace id); tool/recipe/scaffold writes land in the data dir or a stage; non-loopback MCP refused before a socket; the REA write allowlist is a test; the scan masks. |
| **G-B5-20 hygiene** | `cargo fmt --all --check` ok; `cargo clippy --workspace --all-targets --locked -- -D warnings` ok; `cargo test --workspace --locked` **74 suites ok, 0 failed**; `cargo deny check` advisories/bans/licenses/sources ok; `python tools/check_dag.py` **16 crates, every edge points down**; `python tools/gen_third_party.py --write` + `--check` ok; `pnpm typecheck`, `pnpm lint`, `pnpm fmt:check`, `pnpm test` (222 tests) ok; `tools/fmt` (the sidecar workspace) builds offline in 47.75 s. |
| **G-B5-22 exit/edge** | empty project → empty task list + warnings (test); no tool installed → `missing` cards with the install hint (matrix); the B5 routes answer typed refusals (the engine's revision test asserts `/v1/tools`, `/v1/tools/floorplan`, `/v1/recipes` are mounted and `/v1/tasks` without a root is a 400). |
| **G-B5-16..18, G-B5-17 UI** | **NOT LANDED.** No Tools activity, no Tasks/Tools/Output dock, no shell commands, no Playwright captures, no Vitest view models. See §7 item 1. |
| **G-B5-5/6 real tools** | **NOT RUN.** No `node`/`cargo`-driven Floorplan or Rust Anything run on this host; the detection matrix and the argv construction are unit-level. |
| **Performance (G-B5-21)** | **NOT MEASURED.** The warm `GET /v1/tasks`/`GET /v1/tools` budgets are owed with the UI work. |

Measured counts:

```text
workspace crates        16  (+ crates/mcp-host)
contract revision       12
goldens                 400 (was 362)
routes                  156 (was 141)
event types             37 (35 + tool.status + tool.consent; families 11)
error codes             177 (+25 B5 codes)
TS types generated      37 new
cargo test --workspace  74 suites ok / 0 failed
clippy -D warnings      clean
deny                    advisories/bans/licenses/sources ok
DAG                     16 crates, every edge down
tools/fmt build         ok offline, 47.75 s (fmtmcp 2.0.0, its own Cargo.lock)
```

---

## 1. Task runner (`crates/jobs/src/tasks.rs`)

| source | files | tasks |
| --- | --- | --- |
| Cargo | `Cargo.toml` (`[package]`, `[[bin]]`, `[workspace].members` with one-level globs) | `cargo:check/build/test/clippy`, `cargo:{check,test}:<pkg>` per member, `cargo:run:<pkg>:<bin>` |
| Node | `package.json` + lockfile (`pnpm-lock.yaml`, `yarn.lock`, `bun.lockb`/`bun.lock`) | `node:<script>` with the runner selected by the lockfile |
| Python | `pyproject.toml`, `pytest.ini`, `tox.ini`, `setup.cfg`, `requirements.txt`, `uv.lock`, `tests/` | `python:pytest`, `python:uv-pytest`, `python:<script>` (module target) |
| Make | `Makefile`/`makefile`/`GNUmakefile` target scan | `make:<target>` (pattern rules/assignments/recipes skipped; `.PHONY` included) |
| just | **only** `just --dump --dump-format json` (3 s / 512 KiB / 200 recipes) | `just:<recipe>`, `needs_args` from parameters, `[private]` hidden |
| custom | `.codedon/tasks.json` (validated subset) | `custom:<id>` |

The purity test runs detection in a **child process** whose `PATH` starts with fake
`cargo/npm/pnpm/yarn/bun/pytest/make/python` scripts that append to a marker file; the marker is
absent afterwards. That is the gate: detection reads manifests and never executes a build tool.

Execution is `Detector::resolve` → validated argv + confined cwd → `JobService::submit`, so a task
appears in `/v1/jobs` like every other B3 job.

## 2. Tool registry and the MCP host

- `crates/mcp-host` — `stdio` (rmcp `transport-async-rw` over the jobs guard), `http` (rmcp
  streamable-HTTP client + first-party hyper loopback backend), `fmt` (the sidecar's five tools and
  the filename/root rules), `rea` (the read-only prefix allowlist + `confirm:"call"` policy),
  `spawn` (child through `codedon_jobs::process`).
- `crates/jobs/src/process.rs` gained `spawn_piped` (stdin **piped** for protocol children, the one
  second spawn shape; same allowlist, same tree guard).
- `crates/engine/src/b5.rs` — detection cards, consent, action runs as jobs, convert, scan, recipe
  catalog/evidence, REA lifecycle, persistence under `<data>/b5/state.json` (atomic temp→rename),
  and the two new events (`tool.status`, `tool.consent`).
- `tools/fmt/` — the **fmtmcp 2.0.0 sidecar workspace** (its own `Cargo.lock` and vendored craft-*
  crates, copied from the proven old build, `target/` ignored). It builds offline and is driven over
  MCP; it was not linked into `codedond`.

## 3. Scaffolder/vend

`codedon-library::scaffold::{rewrite_member_manifest, root_manifest, render, Stage, vend, scaffold,
assemble_vend_files, assemble_scaffold_files}`. `toml_edit` keeps the upstream formatting for the
parts this port does not own; the templates (`app/Cargo.toml`, `app/src/main.rs`, `AGENTS.md`,
`README.md`, `.gitignore`, `ci.yml`) are `include_str!` assets rendered by a substitution table that
**fails closed on an unknown token** — no template engine. Every write goes through `Stage`
(create beside the target, then apply/discard; a dropped stage removes itself), and the licence
decision is taken **before** the first write, per pick and per closure member.

## 4. Contract revision 12

15 routes: tasks/list+run; tools/list+get+run+consent; convert capabilities+post; security scan
get+post; recipes list+get+run; library scaffold + vend. Two events in a new `tool` family. 25 error
codes. The B5 types derive `ts-rs` directly (they are plain `codedon-api` types), so the generated
TypeScript needs no projection layer; `JobView` fields carry an explicit
`import("./JobView").JobView` type reference.

**Fixture determinism note (a real trap found by this phase).** `agent-client-protocol` enables
`serde_json/preserve_order`, which is unified into a `--workspace` build but not into a `-p
codedon-api` build. Any golden containing a `serde_json::Value` map therefore serialises in
insertion order under one command and alphabetically under the other. All B5 fixtures use
**alphabetically inserted keys** and were blessed under `cargo test --workspace --test contract`,
which is the CI command. A future Value-bearing fixture must do the same.

## 5. Commands actually run (the numbers above)

```text
cargo fmt --all --check                                          ok
cargo clippy --workspace --all-targets --locked -- -D warnings   ok
cargo test --workspace --locked                                  74 suites ok, 0 failed
cargo test --workspace --locked --test contract                  8 passed, 1 ignored
cargo test -p codedon-jobs --locked                              59 passed
cargo test -p codedon-library --locked                           47 passed (9 new scaffold)
cargo test -p codedon-mcp-host --locked                          6 unit + 4 http + 6 stdio (real fmtmcp)
cargo deny check                                                 advisories/bans/licenses/sources ok
python tools/check_dag.py                                        16 crates, every edge down
python tools/gen_third_party.py --write / --check                rows regenerated; check passed
pnpm typecheck / lint / fmt:check / test                          ok / ok / ok / 222 passed
cargo build -p fmtmcp (tools/fmt, offline)                        ok, 47.75 s
```

## 6. Files (the B5 slice)

- new crate: `crates/mcp-host/{Cargo.toml, src/lib.rs, src/spawn.rs, src/stdio.rs, src/http.rs,
  src/fmt.rs, src/rea.rs, src/bin/codedon-fake-mcp.rs, tests/{stdio.rs, http.rs}}`.
- `crates/jobs/src/tasks.rs` (+ `process::spawn_piped`), `crates/jobs/Cargo.toml`.
- `crates/core/src/secrets.rs`.
- `crates/library/src/scaffold.rs` + `scaffold/templates/*`, `crates/library/src/error.rs`.
- `crates/engine/src/{b5.rs, http/b5.rs, http/mod.rs, serve.rs, lib.rs, tests/core.rs}`.
- contract: `crates/api/src/{b5.rs, routes.rs, error.rs, lib.rs, contract.rs, bindings.rs}`,
  `crates/api/tests/support/fixtures.rs`, `contract/v1/{VERSION, CHANGELOG.md, schema.json,
  golden/*}`; `crates/model/src/{event.rs, lib.rs}`.
- workspace: `Cargo.toml` (member + pins), `Cargo.lock`, `tools/check_dag.py`, `THIRD_PARTY.md`.
- sidecar: `tools/fmt/**` (its own workspace, `target/` ignored).
- UI: `apps/codedon/src/lib/api/generated/*.ts` (37 new types only).

## 7. Honest limits — what B5 still owes (in order)

1. **The entire webview surface (G-B5-16/17/18).** Not started: the `Tools` activity, the bottom
   dock with Tasks/Tools/Output tabs, the task picker/run view/log, the tool cards with consent,
   the convert sheet, the recipes view, the scan table, and the Playwright aria/axe/keyboard
   captures in both webviews. The shell needs ~8 new Tauri commands (`tasks_list`, `task_run`,
   `tools_list`, `tool_run`, `tool_consent`, `convert`, `security_scan`, `recipes_list`,
   `recipe_run`) plus the allowlist/capability/bindings triple; the engine routes and generated TS
   types already exist. **Nothing renders the B5 surface today.**
2. **Persistence is `b5/state.json`, not migration `0003`.** The research specified `tools_state`
   and recipe-run tables; this landing keeps consent/last-run/recipe state in one atomically
   replaced JSON file under the data dir. It survives restarts and is honest, but it is not the
   SQLite migration and there are **no `audit_log` rows** yet (`tool.run`, `tool.consent`,
   `security.scan`, `task.run`, `recipe.run` are owed with the migration).
3. **No engine route test matrix.** Only the revision/mount smoke assertions exist
   (`crates/engine/tests/core.rs`); tasks/run, tool consent/run, convert and recipes have no
   `codedond` integration test, so their 4xx/5xx projections are untested end-to-end.
4. **Convert is not end-to-end proven.** The sidecar builds and the host drives it; no docx bytes
   went through `POST /v1/convert`, and the ported 264-check negative suite is not in this repo's
   gate yet.
5. **REA `call` is not wired** (the action answers `invalid_request`); `connect`/`tools` are. The
   rea-agents install was not performed on this host, so the lifecycle is unmeasured against the
   real package.
6. **Floorplan and Rust Anything were not run** — no node skill checkout / rust-anything build on
   the measuring host. The argv construction and detection matrix are unit-tested only.
7. **The 12 real recipes were not run** (no library root configured in this session); the catalog
   and evidence path are implemented and the fixture-level tests cover the pieces.
8. **`tools/fmt` is not in CI or `cargo deny`**, and its `THIRD_PARTY` rows are not generated by
   the root script — the sidecar workspace needs its own gate job.
9. **The `just` JSON shape and the REA `--version`/node engine range** are unverified against a
   real `just`/`npm` (both are reported as `just_unsupported`/`needs_install` rather than crashing).

## 8. B6 start (settings/search/quick-open)

- **Reuse the shell's existing plumbing**: B6 adds a Settings destination, settings search, the
  keymap editor and quick-open ranking — all pure view-model + shell work, so it does not collide
  with B5's owed webview work *except* the shared bottom dock, which B5 did not build (see §7.1).
  If B6 needs the dock, it should build the tab-descriptor primitive once (research §10.2) and B5's
  Tasks/Tools tabs mount into it.
- **Settings schema**: the B5 consent grants (`<data>/b5/state.json`) are the first setting the
  Settings view should surface (a revoke control); if migration `0003` lands first, settings read
  `tools_state` instead — do not add a third store.
- **Search**: the index and `/v1/search/*` routes already exist; B6 is ranking + UI, and the B5
  `GET /v1/tasks`/`GET /v1/tools` naming is the precedent for new read routes.
- **Contract**: B5 is revision 12; B6 starts at 13 with the golden/bless/CHANGELOG loop already
  exercised three times (10→11→12). The `preserve_order` fixture trap (§4) is the one to remember.
