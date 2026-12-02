# Phase B5 stack research — tools, task runner, recipes and the Tools/Tasks surfaces

*Research record. Written 2026-12-02. Scope: **Phase B5** of [`../PARITY.md`](../PARITY.md) — the old
product's `tools` surface, its task runner and its recipe/scaffold/convert/security tooling; the old
engine's tool, task, convert and security routes; and the library's template/example crates. Governing
decisions are [`../rebuild-core-architecture.md`](../rebuild-core-architecture.md) §2.4 (jobs as
bounded argv children), §3 (crate layout and DAG), §4.1 (E2 tasks are engine work), §8 (workspace
trust, secret policy), §10 (V1–V8 verification), §12 (licences/third-party) and §14 (phases);
[`../DECISIONS.md`](../DECISIONS.md) 1–4; the B1/B2/B3 records; and the old product's own contract
([`../../scraplibrary/docs/tools-integrations.md`](../../scraplibrary/docs/tools-integrations.md),
[`../../scraplibrary/docs/workflows.md`](../../scraplibrary/docs/workflows.md),
[`../../scraplibrary/docs/scaffolder.md`](../../scraplibrary/docs/scaffolder.md),
[`../../scraplibrary/docs/mcp-server.md`](../../scraplibrary/docs/mcp-server.md)). PARITY's no-cut gate
applies: the old `tools`
capture, the task runner and the tool integrations must be ported and asserted, not approximated.*

**This document changes no application code and no governing document.** It is a decision input:
recommendation, exact pins, verified facts, risks, B5 gates, and a numbered list of proposed edits to
PARITY / architecture / contract (proposed, **not applied**).

Evidence tags are the architecture document's own: `[VERIFIED]` = checked against published metadata,
a source file or a spec, and the check is named; `[MEASURED]` = a number produced by a command on this
machine and quoted with the command; `[PAIR]` = read from a source document or code path, cited;
`[INFERENCE]` = engineering judgement from the evidence; `[PLANNED]` = decided but not yet true of
code; `[UNVERIFIED]` = assumed and must be discharged at the B5 gate named.

**Reference convention.** An unqualified `§n.m` is `docs/rebuild-core-architecture.md`. "Old repo"
means `D:\ai projects\storytold\scraplibrary` (read-only; it is the working product until parity).
"Its older research snapshot" means `D:\ai projects\storytold\_research\codedon` (read-only; useful
because it still has the earlier `tooling/workflows/*.json` and the same `tools/` tree). "New repo" is
`D:\ai projects\storytold\codedon` at scaffold steps 1–10 + B1 + B2 + B3 (working tree, uncommitted
B3). New-repo paths are cited as `crates/…`, `apps/codedon/…`, `contract/…`, `tools/…`.

---

## 0. The stack in one page

| layer | chosen | version (2026-12-02) | licence | why in one line |
| --- | --- | --- | --- | --- |
| **tasks: detection** | new **`codedon-tasks`** module in `codedon-jobs` (plans + argv), reading manifests only; the one exception is `just --dump --dump-format json` behind a bounded, cached probe | no new crate | MIT OR Apache-2.0 (ours) | detection is a pure-ish read of the project, and the runner that will execute it already owns argv/cwd/env/caps (§4) |
| **tasks: execution** | the existing B3 job runner (`JobSpec::task`, kind `task`, `TASK_TIMEOUT_S` 30 min, 500 KB log, tree kill, cancel/retry) — **no second spawn path** | B3 pins unchanged | MIT OR Apache-2.0 | a task *is* a job; a second runner is the defect B3 exists to prevent |
| **tasks: custom** | `.codedon/tasks.json` (old contract, validated subset), plus per-task `args…` parsed by the **UI** and sent as argv | — | — | the old product's `needs_args` row is the parity source; `; rm -rf /` is one argument, never a command |
| **tool integrations** | **detected, never bundled**: Floorplan (Node skill), Rust Anything (Cargo CLI), REA (npm package + MCP HTTP). A new engine-side tool registry with status/source/version/licence/actions/last-run, and every run a durable job | Floorplan 0.11.0; Rust Anything 5.0.1; REA 6.9.0 | MIT / MIT OR Apache-2.0 / MIT | 5.7 MiB of copied upstream plus a 325 MiB npm install is a vendoring and refresh burden the rebuild does not need; the old bundle stays the reference (§5) |
| **format tools** | **`fmtmcp` 2.0.0 as a sidecar binary** built from its own workspace under `tools/fmt/`, driven by the engine over **MCP stdio**; not linked into `codedond` | `fmtmcp` **2.0.0** (its own `Cargo.lock`), vendored craft-* crate set | MIT OR Apache-2.0 | a parser panic/OOM must not take the daemon; it is already an MCP 2.0 server with roots and five tools; the UI route and agents then use *one* protocol (§5.5) |
| **MCP host (client)** | `rmcp` **client** features in a new `codedon-mcp-host` module: `client` + `transport-async-rw` (stdio over **our** spawn guard) + `transport-streamable-http-client` over a first-party `hyper` backend (loopback, **no TLS, no reqwest**) | `rmcp =3.12.0` (pinned; **3.12.1** published 2026-12-02 18:54Z) | Apache-2.0 | one SDK for terminal/format/REA; the two client features the step-10 record deliberately withheld are exactly B5's (§6.2) |
| **scaffolder** | Rust port in **`codedon-library`** (`scaffold` + `vend`), run as a **job** (`kind: scaffold`), argv-only `cargo check`, format-preserving manifest rewrite with **`toml_edit`**; templates are **compile-time assets with explicit substitution** — no template engine | `toml_edit =0.25.21+spec-1.1.0`, `toml =1.2.3+spec-1.1.0` | MIT OR Apache-2.0 | templates are code the repository reviews, not a runtime language; a Jinja dialect buys nothing here (§7) |
| **recipes** | the 12 library round-trip crates executed as a **`recipe` job** producing `recipe-evidence/1` (argv, caps, artifact SHA-256s); **offline-first**, network only with a recorded consent flag; workflow/2 remains the orchestration layer above it | `cargo` (detected) | MIT OR Apache-2.0 (recipes) | the old `scraplib recipes --run` loop is the parity source and it was always an evidence run, never orchestration (§8) |
| **security scan** | first-party content scan in `codedon-core` reusing the existing secret classifier's rules; `GET|POST /v1/security/scan {root}`; findings carry `path`/`kind`/`line`, **never** matched text | no new crate (`regex =1.13.2` is already in the graph) | MIT OR Apache-2.0 | old parity is "credential-shaped findings, never the text"; gitleaks/detect-secrets are extra binaries with their own trust story (§7.6) |
| **tool protocol** | **MCP 2026-07-28 + legacy 2025-11-25** where the tool speaks MCP; a documented **CLI JSON envelope** where it does not; a Rust library API only where it is *ours* (fmtmcp crates, scaffolder) | MCP spec **2026-07-28** (current) | — | the tool surface is a contract; a tool that cannot be honoured is not listed |
| **permissions/trust** | three tiers: **detect** (automatic), **read-only action** (automatic, audited), **mutating/network action** (explicit per-tool consent grant, audited). Agents reach only the read-only tier through the engine's MCP surface in v1 | — | — | the old product's asymmetry (REA calls confirmation-gated, allowlist read-only by default) is right and is kept (§6.4) |
| **UI** | a **Tools** activity destination (main area, like Library/Receipts) + a **bottom dock** with `Tasks`, `Tools`, `Output`; task picker, run view, tool cards, convert sheet, recipes list, scan view | React 19.3.1 + RAC 1.22.1 (pinned); **no new UI dependency** | MIT / Apache-2.0 | every widget is an existing RAC primitive; the dock is the shared prerequisite B3 (Jobs/Problems) also needs (§10) |
| **tests** | fake tool programs (node/cargo/npm/just/fmtmcp) on a temp `PATH`, a fake MCP server for REA, the real fmtmcp sidecar for convert, and Playwright `tools`/`tasks`/`task-run`/`convert`/`recipes` captures (Chromium + WebKit) | Vitest 5.1.2, Playwright 1.65.2, axe 4.14.1 (pinned) | MIT / Apache-2.0 / MPL-2.0 dev-only | the repo's V3 rule: the fake speaks the real wire; mocked channels prove nothing about argv, roots or tree-kill |
| **contract** | **next free schema revision** (11 if B5 lands before B4, else 12): task, tool, convert, recipe and security routes + types, 5–7 event types, ~15 error codes, bindings regen | contract rev 10 today | — | the closed vocabularies are fail-closed; a revision is the mechanism (§9) |

**The three findings that change decisions rather than confirm them** (expanded in §5.5, §6.2, §10.1):

1. **`fmtmcp` must not be linked into `codedond`, and the reason is not only "hostile input".** The old
   engine separated it for an *edition/MSRV* reason (engine 2021/1.85 vs fmtmcp 2024/1.95) that no
   longer applies — the new engine is edition 2024/MSRV 1.98, so linking is now *possible*. It is still
   wrong: the vendored format closure is ~30 crates and one patched dependency (`hayro-syntax`), it
   carries its own advisory surface, and a `format!`-arbitrary parser running inside the long-lived
   daemon turns any parser bug into "codedon died" (the daemon is the product promise; §2.4 / B3's
   crash rule). The sidecar keeps the blast radius in a child **and** keeps `Cargo.lock`/`cargo deny`
   for the format tree separable, exactly like `vendor/terminald`. What changes is the *interface*:
   the sidecar is driven over **MCP**, not the old bespoke NDJSON, so `fmt_*` has one implementation
   for the UI route and for agents.
2. **The tool integrations are detected, not bundled — including Floorplan and Rust Anything, which the
   old repo shipped.** Bundling was justified there because those tools were *also* the library's
   neighbours and the copy made a fresh clone self-sufficient. In the rebuild it inverts three rules:
   §12's vendoring rule (a vendored crate keeps upstream tests and provenance and is *shipped
   behaviour*), the sidecar/refresh discipline (a 57-file JS skill and a 111-file Cargo crate that
   upstream moves independently become drift), and the parity gate's own language (the old app stays
   the product; its bundles remain the working copies). Detection accepts a pinned-but-external tool
   and reports `missing` honestly.
3. **The bottom dock does not exist yet, and B5 is the phase that needs it most.** The current shell is
   `ActivityBar + Sidebar + main + StatusBar` (`apps/codedon/src/components/AppShell.tsx:105-183`);
   `TerminalPanel.tsx` exists but is mounted nowhere. B3 owes Jobs/Problems, B4 plans a Debug tab, and
   B5 needs Tasks/Tools/Output. Shipping three independent panel inventions is the B3/B4/B5 collision
   risk (§10.2). B5 should build the dock primitive (`Dock`, `DockTab`, persisted geometry, keyboard
   traversal) *once* and let B3/B4 mount tabs into it; if B3 lands first, B5 reuses its dock and does
   not build a second.

---

## 1. Method

1. Read the governing documents first: PARITY's `tools` row and the no-cut gate; §2.4, §3.1–§3.4, §4.1
   E2, §8, §10 V1–V8, §12, §14; DECISIONS 1–4; the B1 no-cut ledger (which names the B5-owned rows),
   the B2/B3 records (which name the job runner and workflow seams B5 must use), and the B4 record's
   revision-sequencing finding (`phase-b4-debugger.md` §6.0`.
2. Read the **old product**, read-only, for the contract B5 must reproduce: `docs/tools-integrations.md`
   (the three tools, detection precedence, 15 routes, caps, security), `docs/workflows.md` (workflow/1
   and its four definitions), `docs/scaffolder.md` (the HTTP GUI + CLI contract), `docs/mcp-server.md`
   (the dual-era protocol, 21 Python tools, roots/consent, security), `docs/fmtmcp-hardening.md` (the
   264-check negative suite), `docs/repo-scrapper.md`; the old engine `engine/src/{tasks,tools,tool_runs,
   tool_mcp,convert,security,workflows,catalog,repos,mcp}.rs` (route table, constants, redaction and
   audit lines); the old desktop sections `docs/gpui.md` §Task runner / §Tools / §Workflows; and the
   bundled-tool records `tools/bundled/{README.md,*/,VENDORED.md}`, `tools/fmtmcp/{Cargo.toml,
   VENDORING.md,src/main.rs}`, `recipes/README.md`, `catalog/{tools,workflows,dependencies,corpora}.md`,
   `tools/bundled/README.md`, `THIRD_PARTY.md`.
3. Read the **new repo's actual code** where B5 must extend or reuse it: `crates/jobs/src/{runner,process,
   check,log,redact,workflow}.rs` (the runner API, argv/env caps, tree guard, `CheckPlan`, workflow/2
   validator and `ROUTE_ALLOWLIST`); `crates/engine/src/http/{mod,documents,library}.rs` and
   `crates/engine/src/documents.rs` (the `/v1/documents/convert` name collision); `crates/mcp/src/
   server.rs` (`TOOL_NAMES`, `UNDECLARED`, digest); `crates/library/src/{copy,licence_bundle,catalog,
   model}.rs`; `crates/api/src/{jobs,library,documents,error,routes}.rs`; `contract/v1/{VERSION,
   CHANGELOG.md,Routes.json}`; `apps/codedon/src/components/{AppShell,ActivityBar,Sidebar,TerminalPanel}.tsx`,
   `src/lib/model/{palette,shellReducer}.ts`, `e2e/*.spec.ts`; `tools/{stage-sidecars.ps1,gen_third_party.py,
   check_dag.py,check-licence-gate.ps1}`; `deny.toml`; `THIRD_PARTY.md`; `vendor/terminald`.
4. Fetched the primary sources on 2026-12-02 and read the parts that decide behaviour: the
   MCP **2026-07-28** specification announcement and the Rust SDK's feature list; crates.io metadata for
   `rmcp` 3.12.1/3.12.0, `toml` 1.2.3, `toml_edit` 0.25.21, `cargo_metadata` 0.23.1, `minijinja` 3.1.0,
   `handlebars` 6.4.4, `tera` 2.4.0, `askama` 0.16.1, `ripsecrets` 0.1.11; the `just` 1.59.0 manual and
   changelog (`--dump --dump-format json`, the format's stabilisation, and the `--json` synonym);
   `docs.rs` for `rmcp::transport::streamable_http_client` (the `StreamableHttpClient` backend trait).
5. **No tool was installed or run in this pass and nothing was measured on macOS.** The old repo's
   numbers (Floorplan scan, the bundled Rust Anything build, REA install/launch, the 264-check fmtmcp
   negative suite) are cited as `[PAIR]` old evidence, not re-measured. Every claim that depends on a
   real tool on a real OS is `[UNVERIFIED]` and names its B5 gate.
6. Checked the B1/B2/B3 records and the B4 record against the working tree for contradictions that
   would change B5's shape; the material ones are §5.5 (fmtmcp linkability), §6.2 (the withheld `rmcp`
   client features), §9.1 (B3 route mounting), and §10.2 (the missing dock).

---

## 2. Version table (registries fetched 2026-12-02)

### 2.1 Chosen

| purpose | crate / artefact | pinned version | licence | MSRV | note |
| --- | --- | --- | --- | --- | --- |
| MCP both directions (server exists; **client added**) | `rmcp` | **`=3.12.0`** (already pinned in `Cargo.toml`); 3.12.1 exists | Apache-2.0 | 1.88 | B5 enables exactly the client features listed in §6.2; no reqwest, no `auth` |
| TOML parse (task detection, manifests) | `toml` | **`=1.2.3+spec-1.1.0`** | MIT OR Apache-2.0 | 1.85 | new direct pin; `toml 0.8.23` is in the lock only transitively (typst) — pin `1.2.3` for new code, do not touch the transitive one |
| TOML rewrite (scaffold/vend manifests) | `toml_edit` | **`=0.25.21+spec-1.1.0`** | MIT OR Apache-2.0 | 1.85 | format-preserving; already in the lock transitively, now a declared dependency |
| secret pattern scan | `regex` | **`=1.13.2`** (already in the graph via `ignore`/`globset`) | MIT OR Apache-2.0 | 1.65 | declared direct; no graph growth |
| artifact hashing (recipe evidence) | `sha2` `=0.11.3`, `hex` `=0.4.3` | already pinned | MIT OR Apache-2.0 | — | reuse; do not add a digest crate |
| MCP server (unchanged) | `rmcp` + `codedon-mcp` | `=3.12.0` | Apache-2.0 | 1.88 | the 32-tool surface grows; digest re-blessed (§9.2) |
| `just` (detected, never linked) | `just` binary | **1.59.0** (2026-10-15) | **CC0-1.0** | 1.89 (its own) | detected on `PATH`; linked only if we ever need `--dump` parsing in-process (we do not) |
| `cargo` / `rustc` (detected) | toolchain | `1.99.0` build pin (`rust-toolchain.toml`), MSRV 1.98 | MIT OR Apache-2.0 | — | task plans run the *user's* cargo |
| Node family (detected) | `node`, `npm`, `pnpm`, `bun` | user's | MIT / Artistic-2.0 / MIT | — | detection reads `package.json`; `pnpm-lock.yaml` selects pnpm (old rule) |
| Python family (detected) | `python`, `pytest`, `uv` | user's | PSF-2.0 / MIT / MIT | — | detection reads `pyproject.toml`/`pytest.ini`/`tox.ini`/`setup.cfg` |
| Make family (detected) | `make`, `mingw32-make`, `nmake` | user's | GPL (the *user's* binary, never linked or shipped) | — | `make` is executed, never redistributed — no licence obligation for us |
| fmtmcp sidecar | `tools/fmt/` workspace | **2.0.0** (its own `Cargo.lock`) | MIT OR Apache-2.0 | 1.95 | vendored craft-* formats (same proven tree the old repo built) |
| Floorplan / Rust Anything / REA | external tools | **0.11.0** / **5.0.1** / **6.9.0** (pins recorded, not copied) | MIT / MIT OR Apache-2.0 / MIT | — | detection accepts a configured path or a PATH install; a pin is metadata, not a bundle |

### 2.2 Evaluated and rejected, or explicitly deferred

| candidate | version | licence | verdict | reason |
| --- | --- | --- | --- | --- |
| `cargo_metadata` | 0.23.1 | MIT | **rejected** | it exists to run `cargo metadata`; task detection must not execute cargo (old rule, kept). The manifests are TOML we can read; the one thing metadata adds (generated workspace members) is the old product's documented detection limit, not a bug to fix by spawning cargo in a hot route |
| `minijinja` | 3.1.0 | Apache-2.0 | **rejected for v1** | dynamic templates are a second language and an injection surface (template-controlled paths, includes) for a scaffolder whose output shape is fixed and reviewed. Keep it as the named fallback if user-authored scaffold templates ever become a product |
| `handlebars` | 6.4.4 | MIT | **rejected for v1** | same reason; also `ScriptHelper` pulls `rhai` if enabled, which is exactly the "no external code execution" line |
| `tera` | 2.4.0 | MIT | **rejected for v1** | same reason |
| `askama` | 0.16.1 | MIT OR Apache-2.0 | **rejected for v1** | compile-time and much closer to what we want, but the scaffold outputs are a handful of small files with conditionals; `include_str!` + a first-party substitution table is smaller, testable, and keeps template *data* in the library crate where the licence/attribution rules live |
| `ripsecrets` | 0.1.11 (2025-05) | MIT | **rejected** | a binary with a 720-line library and its own pattern set; we need the *rules* the existing classifier already encodes and the old engine's masking contract, not another scanner's opinion. It also has no release in 18 months |
| gitleaks / detect-secrets / trufflehog | n/a | MIT / Apache-2.0 / AGPL | **rejected as bundles; may be *detected*** (deferred) | a third-party secret scanner is a separate binary with separate rules and a separate trust story; the parity requirement is the old engine's masked finding shape, not a rule-set upgrade |
| go-task / Taskfile | [UNVERIFIED: 3.x line] | MIT | **deferred** | `task --list --json` exists but its shape moves; a Taskfile parser is a second YAML dialect. Named as B5b if users ask; v1 covers just via its own JSON |
| `cargo-nextest` | detected only | MIT OR Apache-2.0 | **deferred** | not a *task source* (a runner of cargo tests); a future task kind can name it explicitly |
| linking the fmtmcp crate set into `codedond` | — | MIT OR Apache-2.0 | **rejected** | §0 finding 1: advisory surface, build time, daemon blast radius; the sidecar keeps the seam |
| bundling Floorplan / Rust Anything / REA | — | as above | **rejected** | §0 finding 2: 5.7 MiB of drifting upstream + 325 MiB install |
| `process-wrap` (via `rmcp`'s child-process transport) | 5.x | MIT | **rejected** | B3 measured it: +128 ms per spawn and a second tree-kill path. `rmcp`'s `transport-async-rw` lets our own `win32job`/`rustix` guard own the child |

### 2.3 What is *not* a version question

- **Task detection is not dependency-driven.** Cargo/Node/Python/Make/just files are read directly; the
  only external program a detection route may run is `just --dump` (and `just --version`), bounded and
  cached. Everything else is file parsing.
- **The tool registry's "version" is the tool's own `--version` / manifest**, never a pin shipped by us:
  detection reports `version: null` when it cannot prove one, and the card says `unverified`.
- **"Recipes" are repository data, not a package.** The 12 recipe crates are versioned by the library
  checkout they live in (pinned commits in each `vendor/SCRAP-*.md`), not by a registry.
- **The convert sidecar is versioned with the repository** (its own `Cargo.lock` + `VERSIONS`/`THIRD_PARTY`
  rows), because it is *our* build of upstream sources; a toolchain bump is an explicit, gated act.
- **`just`'s JSON shape is a compatibility surface.** We pin what we read (`--dump-format json` has
  existed since 2022 and was "stabilised" upstream; current 1.59.0 also accepts `--json`) and treat an
  unknown shape as `just_unsupported`, not as a crash.

---

## 3. What exists today, and what B5 has to change

### 3.1 Baseline (honest)

- **New repo.** 14 crates, contract **rev 10 / 125 route templates**, 313+ goldens. B3 landed
  `codedon-jobs` (durable job state machine, governor, log cap/redaction, process guard, cargo checks,
  workflow/2) but **not** the engine route mounting or the Jobs/Problems/Workflows/Changes UI
  (`docs/scaffold-phase-b3-evidence.md` §8). The engine mounts routes through
  `crates/engine/src/http/mod.rs` up to library/receipts/mcp/terminal; `/v1/jobs`, `/v1/checks`,
  `/v1/workflows` and `/v1/stages` are **contract routes with no handler yet**.
- **MCP** (`crates/mcp/src/server.rs`): 32 tools / 7 resources / 7 templates, digest-pinned;
  `UNDECLARED` explicitly refuses `fmt_*` ("compiled format proxies … phase B5 owns them"), `repo_*`
  ("its own phase"), `library_scaffold / library_job_* / library_vend` ("the scaffold/vend jobs need the
  step-5b job runner … phase B1b/B5 owns them") and `tasks/*` (the MCP tasks *extension*, not the task
  runner). The tool surface is therefore already the ledger of B5's debt.
- **Library** (`crates/library`): search/records/report/context/copy/licence-bundle/verify; **no** `vend`
  and **no** workspace scaffolding. `copy.rs` is licence-gated and hash-verified — the scaffolder
  reuses that gate.
- **Document** (`crates/document`): text encoding/EOL/merge/positions. **`/v1/documents/convert` is an
  encoding conversion** ("save as UTF-8"), not a format conversion — the old `/api/convert`
  (docx/md/html → md/txt/html through fmtmcp) has **no home yet** and the name is taken (§9.1).
- **UI** (`apps/codedon/src`): activities Explorer, Search, Agents, Library, Receipts, About; the
  palette has 7 intents; `TerminalPanel` is unmounted; **no dock, no Tools, no Tasks**.
- **Jobs runner** (`crates/jobs/src`): `JobSpec::task`/`with_kind`, argv caps (64 entries, 4,096 chars),
  env allowlist (24 names, never `CODEDON_*`), tree guard (Windows Job Object / Unix process group),
  `TASK_TIMEOUT_S` 30 min, `CHECK_TIMEOUT_S` 10 min, log cap 500 KB / tail 300 lines / 256 KB,
  redaction rules, admission classes (`check|task|git` interactive), cancel/retry/recovery. `check.rs`
  says in its own module docs: *"the plan type is generic (`CheckPlan`) so B5 can add npm/pytest/make
  plans without touching the runner."*
- **Workflow/2** (`crates/jobs/src/workflow.rs`): step kinds `command | tool | route | notify | check |
  gate`; argv ≤ 64; no shell (a `sh`/`bash`/`-c` argv is refused); `ROUTE_ALLOWLIST` = `workspace.reindex`,
  `git.status`, `receipt.seal`, `library.verify`; renderers `plan|port|scratchpad|summary|scrap-project`;
  caps 64 steps, 16 inputs, 32 outputs, 256 artifacts, 1,800 s/step, 2 h/run. **The "tool" step is an
  argv with a detect probe — it is not an MCP tool call yet.**

### 3.2 The old product's inventory — the four things B5 carries (and exactly what each is)

| thing | where it lives | what it *is* | licence | bundled? | surface |
| --- | --- | --- | --- | --- | --- |
| **Floorplan** | `tools/bundled/floorplan/` | a **Node skill**: `SKILL.md` + `scripts/{scan,build,describe}.mjs`, no npm deps; maps a codebase to `scan.json`/`graph.json`/`index.html` | **MIT** (upstream `haydenschmitty/floorplan` @ `94f81b463b7617e06d873ac71323ce71644c8399`, 0.11.0, copied 2026-11-28, 2.83 MiB / 57 files) | **copied source** (old) | CLI scripts (`node …/scan.mjs <root> --json`) |
| **Rust Anything** | `tools/bundled/rust-anything/` | a **Rust crate + CLI**: `analyze`/`map` (token-free plan) and `bridge`/`record`/`diff`/`gate`/`go` (the port loop, agent-only); ships its own MCP manifests upstream | **MIT OR Apache-2.0** (upstream `erkamyaman/rust-anything` @ `a1e9509…`, 5.0.1, copied 2026-11-28, 2.89 MiB / 111 files, rust-version 1.97) | **copied source** (old); old codedon never ran its MCP server | CLI (`cargo build --release --locked` then `analyze <root> --json`) |
| **REA** | `tools/bundled/rea/` = **pin only** | a **Node/npm package** that is an MCP server (Ghidra/JADX/JEB/Hopper/Frida bridges ~325 MB installed) | **MIT** (upstream `morluto/rea`, npm `rea-agents`, 6.9.0 exact; engines `^22.23.4 \|\| ^24.22.1 \|\| >=26.12.1`) | **installed on demand** into the tenant workspace (old) | **MCP** streamable HTTP `POST /mcp`; launched `node …/scripts/rea.mjs mcp --http --host 127.0.0.1 --port 7799` |
| **fmtmcp** | `tools/fmtmcp/` | **our** MCP 2.0 server: five tools `fmt_detect`, `fmt_inspect`, `fmt_extract_text`, `fmt_convert`, `fmt_capabilities`, over stdio; `--read-root`/`--write-root`; 256 MiB file cap, 1 MiB request line; panic caught at the tool boundary; **264-check hostile-input suite** | **MIT OR Apache-2.0** (our code + vendored craft-* format crates incl. a patched `hayro-syntax`) | **built in-repo** (old: its own workspace, edition 2024/MSRV 1.95) | **MCP** stdio JSON-RPC, dual-era |

And the library-side tooling that B5 completes:

| thing | old location | what it is | licence | surface |
| --- | --- | --- | --- | --- |
| **scaffolder** | `tools/scraplib.py` (`copy`/`vend`/`scaffold`), `tools/scaffold_server.py` (local GUI), `tools/scaffold_mcp.py` (agent surface) | workspace assembly from 1–24 picks: `Cargo.toml` rewrite, `crates/<pkg>/`, `app/`, `scraps/`, `AGENTS.md`, `README.md`, `.gitignore`, optional CI; `--check` runs `cargo check -p app`; `--zip` | library MIT; payloads per record (MIT OR Apache-2.0, `NOASSERTION` refused) | CLI (`SCRAPLIB_RESULT {ok,dest,zip,check,crates,parts,ci,picked,offline}`), local HTTP jobs API, 9 catalog/scaffold MCP tools (`search_scraps`, `scrap_detail`, `code_context`, `list_bundles`, `plan_project`, `scaffold_project`, `job_status`, `job_cancel`, `format_capabilities`) plus the `fmt_*` proxies and the `repo_*` surface |
| **vend** | `scraplib.py vend <id> <dest> --check` | one crate **plus its sibling closure** as a standalone workspace; dev-dependencies stripped; `SCRAP-VENDORED.md` provenance | as above | CLI + MCP (`library_vend`, refused in the new app pending B1b/B5) |
| **convert** | old engine `/api/convert` (GET capabilities, POST `{filename,target,content_base64}`) | docx/md/html → md/txt/html through the fmtmcp binary over NDJSON; 5 MiB input, 120 s, filename rule | — | engine route (old UI convert sheet) |
| **security scan** | old engine `/api/security/scan` (GET/POST `{repo}`) | walk one clone/scrapbook for credential-shaped content; findings `{path,kind,line?}`; **matched text never returned, logged or stored**; audit `security.scan` | — | engine route |
| **repo scraper** | `tools/reposcrap.py` (190 KB, stdlib), `engine/src/repos.rs`, `docs/repo-scrapper.md` | index/search/context over scraped repo payloads; read-only except an explicit `repo_refresh {dry_run:false}` (network) | MIT OR Apache-2.0 | CLI + 4 MCP tools + `repo-file://` resource |
| **catalog extras** | `tools/make_extras.py`, `catalog/*.json|md` | generated views: `wiki`, `workflows`, `corpora`, `tools` (309 engine tools in 17 toolsets), `dependencies`, `app-docs`, `languages` | MIT OR Apache-2.0 | library UI "extras" views (old) / not surfaced in the new app |
| **recipes** | `recipes/<name>/{Cargo.toml,src,vendor,README.md}` (12 crates) | compile-verified programs, one per vendored scrap, that **run and exit 0**; each vendors its crate + closure and mirrors `[workspace.package/dependencies/lints]` | MIT OR Apache-2.0 | CLI (`scraplib recipes [--run]`; 600 s per recipe; temp `CARGO_TARGET_DIR`); `claims` row |
| **workflow definitions** | `tooling/workflows/*.json` (4) + `engine/src/workflows.rs` | `workflow/1` DAG of `tool`/`route`/`command`/`notify` steps with a hashed `workflow-receipt/1` | MIT OR Apache-2.0 | 5 engine routes; desktop Workflows surface |

### 3.3 Defects and gaps in the shipped path (each becomes a B5 gate)

1. **The detection/execution seam is split across two engines in the old product** (Python
   `tools/studio.py` and Rust `engine/src/tool_runs.rs` duplicate detection and tool runs). The rebuild
   has one engine; B5 must not reintroduce a second implementation. → G-B5-4.
2. **The old `/api/convert` route is not a document model** — it shells to fmtmcp per call with a
   filename rule and a base64 body. A hostile file is bounded by fmtmcp (good), but the route's input
   validation lived in two places (Python `Studio.convert` and Rust `convert.rs`). In the new repo the
   route must own a typed request and the sidecar owns parsing. → G-B5-9.
3. **`--read-root`/`--write-root` are the only consent expression on the format side.** The old UI's
   convert sheet wrote through the sidecar's write root; in the new app the write root must be the
   *workspace* (trusted) and the engine must not hand a data-dir path that escapes it. → G-B5-9.
4. **`just` was never a task source in the old product** (Cargo/Node/Python/Make/`.codedon/tasks.json`
   only). PARITY's B5 row is "task runner"; the user-visible gap is that a `justfile` project shows no
   tasks. Detection must add just without executing recipes. → G-B5-1.
5. **The old task runner's `args…` parsing lived in the desktop** (`workspaces::parse_args`) and the
   engine appended the list. The new UI must send argv only and the engine must re-validate it
   (`validate_argv`). → G-B5-2.
6. **The old tool registry had no durable state outside JSON files** (`<tenant>/tools/state.json`,
   `installed.json`, `server.json`). The new engine has SQLite; the tool state must be a migration, not
   more files, so restart and multi-window are honest. → G-B5-4/G-B5-15.
7. **The old `fmt_*` MCP proxies spawned one fmtmcp child per call** (documented). That is a 75 s-first
   build and a per-call process; the new host should keep **one** sidecar session per engine (or a small
   pool) and bound it. → G-B5-9.
8. **Agents and mutating tools had no privilege model in common**: REA calls were confirmation-gated and
   read-only by default, but the engine's own MCP surface could not run tools at all. B5 must state the
   asymmetry once (§6.4), not per tool. → G-B5-19.
9. **The old `tools` capture is a single GPUI surface** (`docs/img/ide-tools.png`, plus
   `gpui-tools*.png`, `gpui-tasks.png`, `gpui-convert.png`). The web UI has no equivalent; the parity
   capture must be built from the engine's own data, not a fixture. → G-B5-17.
10. **`workflow/2`'s `tool` step is argv, not an MCP call.** If B5 exposes MCP-hosted tools to workflows,
    it must either add a typed step kind or keep tool steps argv-only and let the workflow call the
    engine's tool route. The cheap, honest choice: keep `tool` as argv and let a workflow's tool step be
    a `command` that runs the tool's CLI; MCP-hosted tools are called by *agents* and the UI, not by
    definitions. → §9.3, G-B5-15.

### 3.4 What B5 does **not** have to build

- A **second** MCP server: `codedon-mcp` exists and is digest-pinned; B5 grows its surface.
- A **second** process runner: `codedon-jobs` owns argv/cwd/env/log/kill; B5 adds plans and routes.
- The **library's data layer**: search/records/report/copy/verify are B1's; B5 adds `vend`/`scaffold`
  on top of `copy`'s licence gate.
- The **repo scraper** (`repo_*`, scrapbooks): its own phase per B1's ledger; B5 only keeps the MCP
  refusal honest.
- The **catalog extras views** (wiki/workflows/corpora/tools/dependencies/app-docs/languages): B1b per
  the ledger; B5 notes them in the no-cut list, not in its gates.
- A **sandbox**: §4.1/§8 say consent, argv-only and the staged workspace; a kernel jail is out of scope
  (B3's staged copy is the containment story).

---

## 4. The task runner

### 4.1 Detection: sources, rules, and the `just` exception

The new module lives in `codedon-jobs` (`crates/jobs/src/tasks.rs`), because execution is already there
(`JobSpec::task`, `validate_argv`, `ENV_ALLOWLIST`, `TASK_TIMEOUT_S`) and because the check runner's
`CheckPlan` is explicitly the generic shape B5 extends. Detection returns a `TaskPlan` (not a JSON blob)
and the engine maps it to the wire `TaskView`.

| source | files read (nearest manifest, depth ≤ 3) | tasks produced | notes (old parity) |
| --- | --- | --- | --- |
| **Cargo** | `Cargo.toml` (`[package] name`, `[[bin]]`, `[workspace] members`) | `cargo:check`, `cargo:build`, `cargo:test`, `cargo:clippy`, `cargo:run:<pkg>:<bin>`, `cargo:<kind>:<pkg>` per workspace member | old parity: generic tasks even when no package name; per-member `-p`; warnings for unparsable members; caps 24 members / 30 targets |
| **Node** | `package.json` (`scripts`), `pnpm-lock.yaml`/`yarn.lock`/`bun.lockb` | `npm run <script>` (or `pnpm run`/`yarn`/`bun run`), kind mapped from the name (`check` family, `build`, `test`, `run`, else `script`) | old parity: pnpm selected by lockfile; invalid JSON → warning + skipped; "declares no scripts" warning |
| **Python** | `pyproject.toml`, `pytest.ini`, `tox.ini`, `setup.cfg`, `requirements.txt` | `pytest`, `python -m <module>` (from `[project.scripts]`/`[tool.poetry.scripts]`), `uv run pytest` when `uv.lock` | old parity: pytest first; modules as tasks; no virtualenv discovery (documented limit) |
| **Make** | `Makefile`, `makefile`, `GNUmakefile` (target names only) | `make <target>` for targets that are not `.PHONY`/pattern/variable assignments; `.PHONY` targets included | old parity: target scanner, cap 30; `make` never run during detection |
| **just** | *no file parse*: `just --dump --dump-format json` when `just` is on `PATH` (or a configured path) | one task per recipe: `just <recipe>`, kind mapped from the recipe name/doc, `needs_args` from parameters | **new** (PARITY B5 names just); read-only probe: 3 s budget, output cap 512 KiB, cached 30 s with the detection snapshot, recipes cap 200 + `truncated`; `just` absent → no `just` group, no error |
| **custom** | `.codedon/tasks.json` | entries with `id`, `label`, `kind`, `command` (argv array), `cwd` (root-relative), `description`, `needs_args` | old parity: validated subset (argv array, cwd confined, ids unique, caps 48 tasks/64 argv); a file that is not valid JSON is a warning, never a crash |

Rules that are gates, not style:

- **Detection never executes cargo/npm/pytest/make.** The only subprocess is `just --dump` (and
  `just --version`); both are argv-only, bounded, and recorded as `detected_from: ["justfile","just --dump"]`.
  This is a **documented departure** from the old "no subprocess at all" rule, justified because a
  justfile is not a manifest and hand-parsing it would be a third dialect.
- **Every task carries an argv array and a cwd relative to the root.** Nothing is a shell string; the UI
  never composes one.
- **Caps and priority order are the old ones**: `TASK_MAX_TASKS` 48, `TASK_MAX_TARGETS` 30,
  `TASK_MAX_PACKAGES` 24, `TASK_MAX_DEPTH` 3, kind order `check, build, test, run, make, python, script`
  (+ new `just` group after `make`, before `python`; `script` last).
- **Scrapbooks are refused** (old `invalid_root_kind`); a task root is a trusted project/clone/workspace.
- **Detection is a route, not a watcher**: `GET /v1/tasks?root=…` computes on demand with a 30 s
  in-process cache keyed by `(root, manifest digests, just version)`, and `?refresh=1` bypasses it.

```jsonc
// TaskView (wire; fields the UI paints)
{"id":"cargo:test","kind":"test","label":"Test","command":["cargo","test"],
 "cwd":"","description":"Run the test suite","needs_args":false,
 "detected_from":["Cargo.toml"],"group":"test"}
```

```jsonc
// GET /v1/tasks?root=workspace:ws-…  (200)
{"root":"workspace:ws-…","root_kind":"workspace","root_name":"app",
 "detected_from":["Cargo.toml","package.json","justfile"],
 "tasks":[ /* TaskView[] */ ],
 "warnings":["package.json declares no `scripts`, so there is nothing to run"],
 "generated_at":"2026-12-02T…Z","cached":false}
```

### 4.2 Execution: one plan, the existing runner

`POST /v1/tasks/run {root, task_id, args?}` resolves the task from a **fresh** detection (the client
cannot submit an argv), validates `args` against `validate_argv`, computes cwd inside the root, and
submits `JobSpec::task`:

| property | value | source |
| --- | --- | --- |
| job kind | `task` (interactive admission class) | `crates/jobs/src/runner.rs` |
| argv | task argv + validated `args`, ≤ 64 entries / 4,096 chars each | same |
| cwd | root-confined; the label is `workspace:<id>`, never an absolute path | same |
| env | allowlist only (24 names); a task's own env is a *future* editor, not v1 | same |
| timeout | 30 min (`TASK_TIMEOUT_S`); a task cannot extend it | same |
| log | 500 KB cap, 300-line tail default (1,000 max), 8 KiB per line, control-escaped | `crates/jobs/src/log.rs` |
| cancel | `POST /v1/jobs/{id}/cancel` → tree kill (Job Object / process group), 5 s grace | `crates/jobs/src/process.rs` |
| retry | allowed only when the argv was not redacted (`retryable`), the B3 rule | `crates/jobs/src/redact.rs` |
| status | `202` with the job row (old contract) | old `/api/tasks/run` |

The UI's `args…` dialog parses quoting locally (`parseArgs` in the view-model, tested) and posts the
list; the engine treats each entry as one argv element. `; rm -rf /` is one argument.

**Why not a separate "task runner"** (`codedon-tasks` crate with its own child handling): the old product
had two task loops (Python scheduler and Rust jobs) and the B3 record exists to prevent exactly that.
`codedon-jobs` already carries the measured tree-kill (+128 ms `process-wrap` rejected), the log cap and
the recovery rule; a second loop would duplicate all three. The only new crate-level surface is a
module, not a crate.

### 4.3 What the task runner is *not*

- **Not a build system.** No dependency graph, no incremental check, no environment editor (old limits,
  kept and stated).
- **Not a `just` reimplementation.** A `just` task is `just <recipe>`; just's own semantics (modules,
  imports, `.env`, shebang recipes) stay just's.
- **Not agent-callable in v1.** The engine's MCP surface does not declare `tasks_run`; an agent can
  describe a project and run `cargo test` through its own terminal, but the engine does not let an
  agent start arbitrary argv with the user's environment (§6.4). The task runner is a human surface.
- **Not a workflow.** One task is one process; `workflow/2` is the layer above (§8.4).

---

## 5. Tool integrations

### 5.1 The registry (one typed row per tool)

A tool card is **detection output plus durable state**, and the engine owns both. The wire shape is the
old card (proven by the old UI) minus the tenant/write knobs the rebuild does not carry:

```jsonc
{"id":"rust-anything","name":"Rust Anything","purpose":"Plans a Rust port from another language.",
 "licence":"MIT OR Apache-2.0","status":"needs_build",
 "source":"installed","source_detail":"PATH: C:/…/rust-anything.exe",
 "version":null,"path":"C:/…/rust-anything.exe",
 "detection":{"cargo":"C:/…/cargo.exe","rust_version":"1.99.0"},
 "docs":[{"title":"Upstream","url":"https://github.com/erkamyaman/rust-anything"}],
 "actions":[{"id":"build","label":"Build CLI","enabled":true,"hint":"cargo build --release --locked"},
            {"id":"analyze","label":"Analyze port plan","enabled":false,"hint":"build the CLI first"}],
 "notes":["no built binary found; the crate is not bundled in this build"],
 "last_run":null,"last_runs":[],"prompt":"…"}
```

`status` is exactly `ready | needs_build | needs_install | installed | unavailable | missing` (old
vocabulary); `source` is exactly `env | installed | configured | missing` — **`bundled` is deliberately
gone** (§0 finding 2). Detection truth table:

| tool | looks at (in order) | ready when | honest states |
| --- | --- | --- | --- |
| Floorplan | `FLOORPLAN_SKILL_DIR`/`FLOORPLAN_DIR` → `floorplan` sibling of the data dir/cwd → `PATH` (`floorplan`) | `skills/floorplan/scripts/scan.mjs` exists **and** `node --version` ≥ 18 | `unavailable` (dir but no skill / no node), `missing` |
| Rust Anything | `RUST_ANYTHING_BIN` → `RUST_ANYTHING_DIR` → `PATH` | the CLI answers `--version` | `needs_build` when only a source checkout is configured (action `build`), `missing` |
| REA | `REA_MCP_URL`/`REA_DIR` → npm install record in the data dir → an MCP client config the user already has (`~/.claude.json`, `~/.codex/config.toml`, DSH cordis) → `PATH` | the MCP endpoint answers `server/discover`/`initialize` **and** `tools/list` | `installed` (package present, no listener), `needs_install` (pin only), `unavailable` (wired, nothing listening), `missing` |
| fmtmcp **(ours)** | the sidecar path the engine was built/staged with | the sidecar answers `server/discover` and lists 5 tools | `missing` (not built/staged), `unavailable` (binary present, protocol mismatch) |

A **listening port is a listener, not a health check** (old rule): REA's status says `listening` only
after a real `tools/list` round-trip; a bare TCP accept is `unavailable` with the probe result.

### 5.2 Runs are jobs (route table)

| route | body | job kind | result |
| --- | --- | --- | --- |
| `GET /v1/tools` | `?refresh=1` | — | detection cards (30 s cache, no subprocess after the first snapshot except bounded `--version` probes) |
| `POST /v1/tools/floorplan/map` | `{root, wait?}` | `tool_floorplan` | `{scan_file,index_path?,units,files,connections,routes,needs_agent,descriptions}` |
| `POST /v1/tools/rust-anything/analyze` | `{root, wait?}` | `tool_rust_analyze` | `{plan_json,plan_txt,units,waves,start_here,crate_fit,next_command,fallback}` |
| `POST /v1/tools/rust-anything/build` | `{wait?}` | `tool_rust_build` | `{built,binary,duration_s,offline}` |
| `POST /v1/tools/rea/install` | `{wait?}` | `tool_rea_install` | `{installed,version,path,install_dir}` |
| `POST /v1/tools/rea/launch` | `{wait?}` | `tool_rea_launch` | `{url,host,port,pid}` or `already_running` |
| `POST /v1/tools/rea/stop` | `{}` | — | `{stopped,url}` (only a server we launched) |
| `GET|POST /v1/tools/rea/connect` | `{}` | — | MCP session state (protocol version, server info, capabilities) |
| `GET|POST /v1/tools/rea/tools` | `{}` | — | advertised tools (names/descriptions/schemas, capped) |
| `POST /v1/tools/rea/call` | `{name,arguments,confirm:"call"}` | — | result or typed refusal |

All of them are the old contract's shapes and codes (`invalid_root`, `root_not_found`, `tool_missing`,
`tool_ready`, `tool_failed`, `output_too_large`, `rea_not_installed`, `rea_unreachable`, `rea_timeout`,
`rea_unauthorized`, `rea_mcp_error`, `rea_tool_denied`, `confirmation_required`), with the old caps:
300 s per tool run (rust build 1,200 s), 4 MiB per captured stream, 64 MiB plan/scan JSON, 30 s per MCP
call, 4 MiB response, 256 KiB returned content, 64 KiB per text item, 8 KiB per schema, 400 tools per
list.

### 5.3 Floorplan and Rust Anything are CLI integrations (argv only)

- Floorplan: `node <skill>/scripts/scan.mjs <root> --out <data-dir>/maps/<root-slug>/.cache/scan.json
  --json`, then `build.mjs` only when the project already has `floorplan/architecture.json`;
  `FLOORPLAN_UNATTENDED=1`; agent-authored files copied from `<root>/floorplan/` into the map dir; no
  model call, `needs_agent:true` when names/descriptions are missing.
- Rust Anything: `cargo build --release --locked` (retry once without `--locked` on a stale lock) then
  `analyze <root> --json`, with the read-only `map --json` fallback and a Markdown-report fallback for
  older CLIs (`plan_source`/`fallback` recorded). `go`/`bridge`/`record`/`diff`/`gate` are **never**
  run; the result carries the exact next command.

Both run in a `cwd` that is the tool's own directory or the data dir — never the user's project — and
write only under `<data-dir>/tools/…`/`<data-dir>/maps/…`. That is the old rule and it means the
`root` argument is a *read* target, one of the two places a tool gets to point at the user's tree.

### 5.4 REA is an MCP client lifecycle

Install is the only network action in the tool surface and remains an explicit, consent-gated job:

```
npm install --prefix <data-dir>/tools/rea --no-audit --no-fund --save-exact rea-agents@6.9.0
node <data-dir>/tools/rea/node_modules/rea-agents/scripts/rea.mjs mcp --http --host 127.0.0.1 --port 7799
```

The install writes `installed.json` (version/path/time/licence hash) and the launch writes
`server.json` (pid/url) — the old record shapes, now persisted as an audit row + a `tools_state` row so
a restart is honest. `stop` kills only a pid we launched. The MCP client is `rmcp` (§6.2); the
**read-only allowlist** is the old name-prefix rule (`inspect_`, `list_`, `get_`, `discover_`,
`status`), a write tool is `403 rea_tool_denied` unless the engine was started with an explicit
`--tools-allow-writes` (renamed from `--rea-allow-writes` so it covers mutating tools generally), and
every call requires `confirm:"call"` and appends one audit line (name + outcome, never arguments).

### 5.5 fmtmcp is the sidecar

**Build.** `tools/fmt/` is a **separate cargo workspace** (excluded from the root workspace like
`vendor/terminald`), created by copying the old repo's proven tree:
`tools/fmtmcp/{src,Cargo.toml,Cargo.lock,vendor,...}` → `tools/fmt/`, with:
- the five tools and their descriptions unchanged;
- the vendored craft-* set unchanged (incl. the `[patch.crates-io] hayro-syntax` tree);
- `VENDORING.md`/`SCRAP-*.md` provenance kept, and a `LICENSES/` + `THIRD_PARTY.md` row set generated by
  `tools/gen_third_party.py`-style machinery for the sidecar's own lockfile;
- CI runs `cargo deny` + `cargo test --release` + the ported 264-check negative suite **against the
  sidecar workspace**, so the format tree has the same gate quality as the main graph.

**Spawning.** The engine's MCP host spawns `fmtmcp --read-root <workspace> --write-root <workspace>`
through `codedon-jobs`'s guard (argv, scrubbed env, one long-lived child, killed on engine shutdown) and
speaks MCP stdio through `rmcp`'s `transport-async-rw` over our own pipes — not `process-wrap`.
`--read-root`/`--write-root` are the *trusted workspace*; the data dir is never a read root.

**Route.** `POST /v1/convert` (format conversion; see §9.1 for the name) with the old semantics:

```jsonc
// request (old /api/convert contract, typed)
{"root":"workspace:ws-…","filename":"report.docx","target":"md","content_base64":"…"}
// response
{"ok":true,"target":"md","filename":"report.md","markdown_or_text":"…# …",
 "dropped":[{"kind":"notes","reason":"…"}],"report":{"…":1},"bytes":1234}
```

Caps: 5 MiB decoded input (encoded-length pre-check before decoding), 120 s, 64 MiB output file read,
the old filename rule (`^[A-Za-z0-9][A-Za-z0-9 ._-]{0,120}\.(docx|md|html|htm)$`, no path components),
targets `md|txt|html`, `413 conversion_too_large`, `422` for an `isError` tool result. The
`fmt_capabilities` tool becomes `GET /v1/convert/capabilities` (the old GET) so the UI's format list is
the server's, not a hard-coded table.

**Why MCP and not the old NDJSON.** The old engine drove fmtmcp with a hand-rolled
"initialize + tools/call id 2 over newline-delimited JSON" because the engine could not link it and the
NDJSON seam was the *stable* interface. In the rebuild the stable interface should be the one **agents
and the UI both use**, i.e. MCP; the SDK gives us framing, version negotiation, error taxonomy, and the
`server/discover` path for free, and removes a bespoke wire format from the repo. It also means the
sidecar is directly attachable by an agent (`codedon-mcp`'s config writer already knows how to write a
stdio server entry).

### 5.6 Persistence and audit

- `tools_state` (SQLite migration `0003`): one row per `(tool, root)` last run, plus the REA install and
  server records. At most 12 runs per tool (old cap). No credentials.
- Audit rows (the existing `audit_log`): `tool.run`, `tool.build`, `tool.install`, `tool.launch`,
  `tool.stop`, `tool.rea_call`, `tool.convert`, `task.run`, `scaffold.run`, `vend.run`, `recipe.run`,
  `security.scan`. Each carries the argv *after* redaction and never an argument value that was masked.
- Every run is a normal `JobView` row: visible in `/v1/jobs`, cancellable, logged, retryable when the
  argv was not redacted.

---

## 6. The tool protocol: MCP, CLI JSON, library; versioning; sandbox; permissions; trust

### 6.1 Three integration shapes, one rule each

| shape | when | rule |
| --- | --- | --- |
| **MCP (stdio or streamable HTTP)** | the tool already is an MCP server: fmtmcp, REA, Rust Anything's own server (we still use its CLI for determinism), future tools | the engine is an MCP **client**; MCP 2026-07-28 modern + legacy `initialize`; tools are listed from the server, never hard-coded; a tool's input schema is shown to the user before a mutating call |
| **CLI (argv)** | the tool is a program: floorplan's Node scripts, rust-anything's CLI, `cargo`/`npm`/`just`/`make` | argv-only, bounded, cwd/data-dir confined, captured output capped; **no shell**, no string parsing |
| **Rust library** | the code is *ours*: the scaffolder, the security scan, the recipe runner | in-process, pure where possible, tested with fixtures; a library is not a protocol and gets no version negotiation |

The rule: **do not invent a protocol for a tool that has one, and do not link a tool that is not ours.**
The old product violated the second half for fmtmcp (forced by edition) and the first half for fmtmcp's
internal hop (NDJSON); the rebuild fixes both.

### 6.2 `rmcp` client: exactly the withheld features

The step-10 record pinned `rmcp =3.12.0` with `default-features = false` and **deliberately did not
enable** `auth`, `client*`, `reqwest*` and `skills-fs`. B5 enables, and only:

```toml
rmcp = { version = "=3.12.0", default-features = false, features = [
  "base64", "macros", "schemars",
  "server", "transport-io", "transport-streamable-http-server",   # unchanged
  "client",                        # the client session machine
  "transport-async-rw",            # stdio/pipe transport over our own child guard
  "transport-streamable-http-client",  # MCP streamable HTTP, backend-agnostic
] }
```

- **stdio**: `transport-async-rw` over `tokio::process` pipes owned by the jobs guard; no
  `process-wrap`, no second Job Object.
- **Streamable HTTP (REA)**: `rmcp::transport::streamable_http_client::StreamableHttpClientTransport`
  with a **first-party `hyper` backend** implementing the `StreamableHttpClient` trait
  (`hyper 1.13.0` + `hyper-util 0.1.21` + `http-body-util 0.1.5` are already in the lock through axum).
  **Loopback HTTP only, no TLS, no `reqwest`, no `rustls`** — REA's endpoint is `http://127.0.0.1:<port>/mcp`
  by construction; a non-loopback URL is refused before any socket. This is a ~60-line module and it
  keeps the dependency graph and the TLS surface unchanged.
- **No `auth`**: REA may take `Authorization: Bearer`; the first-party backend sets it from an
  environment variable (`REA_MCP_TOKEN`) or a stored handle, never a tool argument. OAuth flows are not
  in scope (`auth` stays off); a server that requires an interactive OAuth flow is `rea_unauthorized`
  with the reason.
- **No `which-command`/`transport-child-process`**: detection uses `which 8.0.6` (already pinned) and
  the jobs guard; the SDK's own child management would be a second path.

Versioning:
- **3.12.0 stays the pin.** 3.12.1 was published 2026-12-02 18:54Z (hours before this record) and
  carries no stated feature need; a patch bump is an explicit, gated act (MCP verify round-trip +
  client transport tests + `cargo deny`). The upgrade gate is G-B5-8/G-B5-20.
- **Protocol**: the host advertises `2026-07-28` and falls back to `initialize`; `server/discover` is
  the probe; an unsupported version from the peer is a typed `tool_protocol_mismatch`, never a guess.
- **Our server** (`codedon-mcp`) already does both eras; B5 must re-bless its digest when the tool list
  grows (§9.2).

### 6.3 Sandbox stance (measured, not claimed)

No tool runs in a kernel sandbox. The boundary is: **argv-only**, **cwd confined** to a trusted root or
the tool's data dir, **scrubbed environment** (the jobs allowlist; never `CODEDON_*`), **bounded
output/time**, **process-tree kill**, **no shell**, and **explicit consent for the mutating/network
actions**. The one network action (REA install) is a job with a consent flag and an audit row; MCP
`socket` calls are loopback-only. The old product's sentence is kept and re-worded for the new surfaces:
subprocesses run as the engine user with no sandbox, and the UI says so.

A future kernel/Container sandbox is B3's staged-workspace story, not B5's; tools that write (scaffold,
vend, recipes) run **inside a staged copy or a data-dir sandbox**, never against the user's tree
(§7.5, §8.3).

### 6.4 Permissions: the three tiers (stated once)

| tier | examples | consent | audit |
| --- | --- | --- | --- |
| **detect** | `GET /v1/tools`, `--version` probes, reading manifests/justfile | none (no meaningful side effect) | none (or a single debug log line) |
| **read-only action** | Floorplan map/scan, Rust Anything analyze, REA read-only tool calls, fmtmcp inspect/extract/detect, security scan, task list, `GET /v1/convert/capabilities` | none beyond the action itself; results are data | `tool.run`, `tool.rea_call`, `convert.*`, `security.scan` |
| **mutating / network** | Rust Anything **build** (fetches crates), REA **install** (network, ~325 MB), REA **launch/stop**, any REA write tool, **convert to a file**, **scaffold/vend**, **recipe run** | explicit per-tool consent: the first use opens a confirmation naming the exact argv and the effect; the grant is persisted per tool (`tools.grants`) with a revoke in Settings; a `--yes`-style non-interactive path does not exist | the same audit rows plus `tool.consent`/`tool.revoke` |

The privilege asymmetry: **an agent can call read-only tools through the engine's MCP surface only if
the MCP tool is declared; no mutating tool is declared in v1.** An agent that wants to scaffold or build
runs the CLI itself in its terminal (it already has full local privileges, `docs/agents.md`), and the
result is reviewed as files. This is the old product's REA-Call rule generalised, and it keeps "an
agent cannot make codedon run something the user did not see" true.

---

## 7. Scaffolder, convert and security scan

### 7.1 The old contract (the spec source)

- **CLI** (`tools/scraplib.py`): `copy <id> <dest>`, `vend <id> <dest> [--check] [--force]`,
  `scaffold <dest> --with <id[,id]> [--zip] [--ci] [--no-check] [--force] [--json]`; the machine answer
  is one `SCRAPLIB_RESULT {ok,dest,zip,check,crates,parts,ci,picked,offline}` line; exit code agrees with
  `ok`.
- **What the generated project contains**: `Cargo.toml` (workspace root, members, patches/profiles
  stripped), `crates/<vendored pkg>/` (each member manifest rewritten standalone: hoisted
  version/edition/license/rust-version, no `workspace = true`, path deps pointing at sibling payloads
  from the closure), `app/{Cargo.toml,Cargo.toml.deps,src/main.rs}`, `scraps/<id>/` for parts/docs
  (verbatim + `SCRAP-<id>.md`), `AGENTS.md`, `README.md`, `.gitignore`, optional
  `.github/workflows/ci.yml`, `LICENSES/` + `THIRD_PARTY_LICENSES.md`; `--check` runs
  `cargo check --quiet -p app` and reports `pass|fail|skipped` (a failed check fails the job though the
  files exist); `--zip` makes the download artifact; `offline: true` in the result.
- **GUI/agent surfaces** are *front ends* to the same CLI, not implementations (`scaffold_server.py`'s
  own doc says so). New product: the CLI is replaced by the engine; the local HTTP GUI is not carried
  (the UI is codedon).

### 7.2 The Rust port (B1b/B5): `codedon-library::{scaffold,vend}`

| piece | implementation | notes |
| --- | --- | --- |
| entry | `scaffold(root: &TrustedRoot, picks: &[ScrapId], opts: ScaffoldOptions) -> ScaffoldOutcome` and `vend(...)` | pure-ish; all writes go through one `write_tree` function with a **staged copy** target, then an atomic move/apply |
| picks | `catalog.entry`, closure from `entry.closure` (+ `deps`), licence gate from `copy.rs` | `NOASSERTION` refused with its note, exactly as B1's copy |
| payload | `copy_entry` per crate/part (re-hash source bytes first) | reuse, do not re-implement |
| manifests | **`toml_edit`**: parse each vendored `Cargo.toml`, delete `[dev-dependencies]`, replace `workspace = true` fields with hoisted values from a generated `[workspace.package]` mirror, rewrite path deps to sibling members; then write the root `Cargo.toml` with selected members | format-preserving where possible; the rewrite is golden-tested against the 12 recipe crates and the old `scaffold` output |
| templates | `include_str!` assets under `crates/library/src/scaffold/templates/` (`app/Cargo.toml`, `app/main.rs`, `AGENTS.md`, `README.md`, `.gitignore`, `ci.yml`) with a **first-party `substitute(template, &BTreeMap<&str,String>)`** that only replaces `{{name}}` tokens and fails closed on an unknown token | no template engine (§2.2); templates are reviewed code |
| check | a **job**: `cargo check --quiet -p app` (argv), 600 s, `CARGO_TARGET_DIR` inside the data dir, `--offline` when `offline` is set; result `pass|fail|skipped` and a 4 KiB tail | the evidence behind the build pill is the engine's, not the client's |
| zip | deterministic stored ZIP via the already-pinned `zip`-free path? **No** — use the library's existing deterministic zip code (`sha2`+`crc32fast`, B1's report artifact pattern) | repr: the zip is a *download*, the tree is the artifact |
| provenance | `SCRAP-<id>.md` per member + `THIRD_PARTY_LICENSES.md` + `LICENSES/` from the record's licence | the old rule, kept |
| result | typed `ScaffoldResult` = the old envelope fields (`ok,dest,zip,check,crates,parts,ci,picked,offline`) | wire-compatible with the old `SCRAPLIB_RESULT` for the gate's parity fixture |

**Vend** is the same machinery with one crate + closure, no `app/`, and `--check` optional.

**Where it runs.** A scaffold/vend job writes into a **staged workspace** (B3's `StageService` when the
target is an existing root, or a fresh data-dir directory when it is a new project) and the user applies
it; the engine never writes the user's tree in place from inside a tool run. That is the B3 staged-copy
decision applied to B1b/B5's writes, and it makes "scaffold failed halfway" a discard, not a repair.

### 7.3 Templating: the decision, once

The scaffold's variable surface is small and typed: project name/dir, picks (id, package, licence,
repo@commit), workspace lints/versions, CI on/off, offline on/off. Four candidates were evaluated
(§2.2) and all are *worse* than a substitution table for this surface: they add a runtime language
(minijinja/handlebars/tera) or a derive/compile-time dependency (askama) plus an injection surface
(template-controlled include paths, filters) to render ~8 files whose content is fixed by the
repository. The substitution table is ~40 lines, rejects unknown tokens, is exercised by golden tests,
and keeps the "templates are code" property that makes the licence/attribution rules reviewable.

**Falsifier:** a user-authored scaffold template (a product requirement beyond B5) reopens the
template-engine decision; `minijinja 3.1.0` (Apache-2.0) is the named candidate then, and it would need
a sandboxed loader (no filesystem include, no host functions).

### 7.4 The licence gate is the same gate

Scaffold and vend are `copy` with more files, so they inherit B1's gates: licence decision per pick,
`NOASSERTION` refusal with note, every source byte re-hashed, licence texts and attribution rows
generated from the records. A scaffold whose picks include an unlicensed record fails **before** any
write, with `library_tool_not_in_build`/`licence_denied` naming the record. The generated project
carries `LICENSES/` + `THIRD_PARTY_LICENSES.md`.

### 7.5 Convert (see §5.5) — the naming collision is real

`POST /v1/documents/convert` already exists and means **encoding conversion** (`DocumentConvertRequest`
= `{document_id, encoding, bom}`; `crates/engine/src/documents.rs:625` and the contract golden
`DocumentConvertRequest.json`). The old format conversion therefore cannot reuse that path without
breaking the editor contract. B5 adds **`POST /v1/convert`** (+ `GET /v1/convert/capabilities`), and the
contract changelog records the distinction in one sentence so the two "convert"s never merge.

### 7.6 Security scan: first-party, masked, bounded

The new core already owns a **secret classifier** (`FileMeta.sensitive`, the agent fs gate's write
refusal, `docs/rebuild-core-architecture.md` §8). B5 extends it from *paths* to *content*:
`codedon-core::secrets::scan(root, limits) -> Vec<SecretFinding>` with a first-party pattern table
(provider token shapes, private-key headers, assignment rules `*_TOKEN|*_SECRET|*_PASSWORD|*_KEY`, and a
Shannon-entropy check for high-entropy literals), walking with the workspace `ignore` matcher, skipping
binary files by NUL sniff, capping file bytes (the fs read cap) and findings (1,000), and **never
returning the matched text**:

```jsonc
// GET /v1/security/scan?root=workspace:ws-…   (POST body {root} is the additive form)
{"root":"workspace:ws-…","findings":[{"path":"src/config.rs","kind":"assignment","line":42}],
 "total":1,"scanned_files":312,"skipped":[{"path":"a.bin","reason":"binary"}],"scanned_at":"…"}
```

Why not `gitleaks`/`detect-secrets`/`trufflehog`: the parity requirement is the old endpoint's *shape and
masking discipline*, the rules must be the same classifier the agent gate uses (one policy, not two),
and a third-party scanner is another binary with its own rule set and trust story. `ripsecrets` (MIT,
0.1.11, last release 2025-05) was the only library candidate and is not a better rule engine than the one
we must implement anyway. A user-installed gitleaks may be **detected** as a future tool card (deferred).

---

## 8. Recipes

### 8.1 What the old recipes are (and are not)

Twelve crates under `recipes/`: `psd-roundtrip`, `pe-header`, `cfb-roundtrip`, `dxf-roundtrip`,
`docx-roundtrip`, `captions-roundtrip`, `markdown-roundtrip`, `csv-roundtrip`, `rtf-roundtrip`,
`zip-roundtrip`, `pptx-roundtrip`, `aaf-roundtrip`. Each vendors one scrap **plus its closure** and is
its own workspace root (the payload manifests inherit `workspace.package/dependencies/lints` from an
ancestor that does not exist, so the recipe *is* the ancestor). Each README states what it proves; the
`claims` ledger row is literal: *"12 recipe crates vendor a scrap and exit 0 when run."* — verified by
`python tools/scraplib.py recipes --run` (per recipe: `cargo run --quiet`, `CARGO_TARGET_DIR` in
`$TMPDIR/scraplib-recipes`, 600 s, exit code + first output line, non-zero overall exit if any fail).

They are **not** orchestration and not a workflow: they are the library's compile-and-run proof that a
vendored crate is actually wired the way a consumer would wire it, independent of the scaffolder.

### 8.2 The current validation approach in the new repo (honest)

- The 12 recipe directories live in the **old** checkout (`scraplibrary/recipes/`); the new repo has no
  copy, and the library data is read in place (B1's decision).
- `codedon-library` can *read* a recipe (`crates/library/src/catalog.rs` reads the generated catalog), but
  there is no runner and no evidence record.
- `codedon-jobs` can run any argv as a job but has no notion of a recipe, a recipe catalog or an
  evidence artifact.
- The `claims` ledger is old-repo-owned (B1 §9: the new app's replacement is `/v1/library/claims`).

### 8.3 Chosen: recipes are an evidence job, offline-first, consent-gated

**Catalog.** `GET /v1/recipes` returns the recipes discovered under the configured library root
(`<library>/recipes/*/Cargo.toml`), with `{id, title, scrap_id, closure, description, last_run?}` from
the recipe README's first line + the `SCRAP-*.md`/`vendor/` provenance. Absent library root → an empty
list with the reason (`library_root_not_configured`), never an invented catalog. The catalog is **data
found in the checkout**, and the recipe list is validated (id slug, path inside the library root,
`Cargo.toml` is the workspace root).

**Run.** `POST /v1/recipes/{id}/run {wait?, allow_network?}` creates a job kind `recipe`:

1. copy the recipe directory into a **fresh data-dir sandbox** (`<data-dir>/recipes/<id>/<run>/`) —
   never run inside the library checkout (the checkout is read-only data);
2. argv: `cargo run --quiet` (cwd = the sandbox), env: the jobs allowlist +
   `CARGO_TARGET_DIR=<data-dir>/recipes/<id>/target` + `CARGO_TERM_COLOR=never`;
   **`--offline` unless `allow_network` is explicitly true**;
3. caps: 600 s (old), 4 MiB captured streams, 500 KB job log; cancel kills the tree;
4. on success, hash the recipe's declared artifacts (the README/`recipe.json` lists them; default: the
   sandbox's `Cargo.lock` + the run's stdout) and write
   `<data-dir>/evidence/recipes/<id>-<run>.json` — schema `recipe-evidence/1`:
   `{schema, recipe:{id,scrap_id,closure_sha256}, run:{job_id,started,finished,exit_code,duration_ms},
     argv, offline, cargo_version, target_dir, artifacts:[{path,bytes,sha256}], limitations:[…]}`;
5. a receipt is **not** fabricated. The evidence file is what the library's `claims`/report can cite; if
   the user wants a `receipt/2` claim ("this vendored crate runs"), they create one with B2's route and
   attach the evidence (the `receipt collect` path).

**Consent.** A recipe run is tier-3 (§6.4): the first run of a recipe asks once, names the exact argv
and the fact that `cargo` will execute the vendored crate's **build scripts**, and the grant is
persisted. Network is off by default and the toggle is recorded in the evidence (`offline:true|false`).
This is the "no external code execution without consent" rule with the two facts that matter named:
*the code is third-party build scripts* and *network is a capability, not a default*.

**Why not a workflow/2 step.** A recipe is one process with one evidence artifact; workflow/2's `check`
step covers cargo check/test/clippy and its `command` step can run `cargo run` today. Adding a
`StepKind::Recipe` would force a workflow/3 revision for no capability the `command` step lacks — the
missing piece is the **evidence record**, which belongs to the recipe job, not the DAG. If a workflow
should produce recipe evidence, it can call `POST /v1/recipes/{id}/run` once a `recipe.*` route id is
added to `ROUTE_ALLOWLIST` (deferred: B5b).

### 8.4 The relationship to workflows (the old `tooling/workflows` layer)

The old `workflow/1` layer is already superseded by B3's `workflow/2` (DAG, gates, resume, receipt).
The four old definitions (`map-and-plan`, `scrap-to-project`, `port-new-project`, `inspect-and-document`)
are **not** B5's to port as JSON: their steps call the tool routes B5 builds (`tool floorplan`,
`tool rust-anything`, `scrap-to-project` route, `rea inventory`). B5's job is to make those routes exist
and be job-backed; a B5b task recreates the four definitions against `workflow/2` and adds the route ids
to `ROUTE_ALLOWLIST`. That is the honest sequencing: definitions are cheap once the verbs are real, and
a definition that calls a route the engine does not have is exactly what `workflow/2`'s load-time
validation exists to refuse.

---

## 9. Contract and engine integration

### 9.1 The revision is a finding, not a detail

B3 labels itself schema revision **10** (`contract/v1/VERSION`), and B4's record (§6.0) says the next
free revision is **11 if B3 lands first, else 10**. B5 therefore does **not** claim a number here: it
takes **the next free revision at landing** (11 if B5 lands before B4, 12 if B4 lands first). The B5
changelog section must state the distinction between `POST /v1/documents/convert` (encoding) and
`POST /v1/convert` (format), or two reviewers will merge them.

### 9.2 Routes (additive, typed)

| group | routes | notes |
| --- | --- | --- |
| tasks | `GET /v1/tasks`, `POST /v1/tasks/run` | detection + job; `TaskView`, `TaskListResponse`, `TaskRunRequest`, `TaskStartResponse` |
| tools | `GET /v1/tools` (refresh), the old-style action paths (`POST /v1/tools/floorplan/map`, `/v1/tools/rust-anything/{analyze,build}`, `/v1/tools/rea/{install,launch,stop,connect,tools,call}`), `POST /v1/tools/consent` (grant/revoke) | card/action types; the action set is data, the paths are the old contract's names so the CLI, tests and docs keep one vocabulary |
| convert | `GET /v1/convert/capabilities`, `POST /v1/convert` | §5.5 |
| recipes | `GET /v1/recipes`, `GET /v1/recipes/{id}`, `POST /v1/recipes/{id}/run` | evidence path in the response |
| security | `GET|POST /v1/security/scan` | old shape |
| library | `POST /v1/library/entries/{id}/vend`, `POST /v1/library/scaffold` (job), `GET /v1/library/scaffold/{job_id}` | or reuse `/v1/jobs/{id}` and return the job (preferred: scaffold is a job like every other) |
| MCP | re-bless the digest; declare the new tools (`fmt_*`, `tools_*` read-only, `convert_*`, `security_scan`, `tasks_list`) and keep `library_scaffold`/`library_vend` **undeclared** until the mutating tier is agent-safe | the refusal list is part of the surface |

### 9.3 Events and error codes

New event types (closed vocabulary): `task.detected` (optional; the UI can poll), `job.phase` already
covers runs, `tool.status`, `tool.run`, `convert.done`, `recipe.run`, `security.scan`. Prefer the
already-declared `job.*` events for anything that *is* a job; add only `tool.status` (detection changed)
and `tool.consent` (a grant/revoke). New error codes (~15): `task_not_found`, `task_invalid`,
`task_root_kind`, `tool_missing`, `tool_ready`, `tool_failed`, `tool_output_too_large`,
`tool_consent_required`, `tool_protocol_mismatch`, `rea_not_installed`, `rea_unreachable`, `rea_timeout`,
`rea_unauthorized`, `rea_mcp_error`, `rea_tool_denied`, `confirmation_required`, `convert_invalid_input`,
`convert_unsupported_pair`, `conversion_too_large`, `recipe_not_found`, `recipe_failed`,
`recipe_network_denied`, `security_scan_failed`.

### 9.4 Engine wiring and the B3 dependency

B5's task/tool routes need **jobs**, and B3's route mounting is the missing half
(`docs/scaffold-phase-b3-evidence.md` §8: "engine route mounting … the 24 B3 routes are in the contract
but `codedond`'s handlers need the `AppState`/`JobSink`/`StageService` wiring"). Therefore:

- **B5 depends on B3's mounting.** The first B5 step is not a tool route; it is the `JobRuntime` service
  in `crates/engine/src/jobs.rs` + the `/v1/jobs` handlers + startup recovery, because every B5 run is a
  job. If B3's mounting is not landed when B5 starts, B5 must land it as its step 0 and say so (it cannot
  invent a second job store).
- **B5 owns the `TaskService`, `ToolService`, `ConvertService`, `RecipeService`, `ScanService`** in
  `crates/engine/src/services.rs` + handlers in `crates/engine/src/http/{tasks,tools,convert,recipes,
  security}.rs`, mounted behind the same host/token/contract/CSRF guards.
- **MCP host** lives in a new `crates/mcp-host` (package `codedon-mcp-host`) so `codedon-mcp` (server) and
  `codedond` (client) share one MCP stack without a cycle: `codedon-mcp-host → rmcp`; `codedond →
  codedon-mcp-host`; `codedon-mcp` unchanged. The DAG rule stays downward.

---

## 10. UI: the Tools panel, the task picker, the run view, output and captures

### 10.1 Surfaces (parity target: the old `tools` capture + the Tasks dock)

| surface | where | what it shows (parity rows) |
| --- | --- | --- |
| **Tools** activity | new activity-bar destination (7th, glyph `⚒`), main-area view like Library/Receipts | the tool cards: status dot/word, source, path, licence, version, actions (Enabled/disabled with the reason), last run per root, notes; a **Workflows** card and a **Recipes** card below (the old desktop grouped them this way) |
| **Task picker** | bottom dock tab **Tasks** (and palette *Run task…*) | grouped tasks (`Check, Build, Test, Run, Make, Just, Python, Scripts`) for the selected root, per-row Run/`args…`, rerun remembered per root (`task_last` in the shell's persisted state, old rule) |
| **Run view** | same dock, replaces the picker while a run is live, with a back row | job status, argv (redacted), cwd label, elapsed, log tail (byte-offset polling of `/v1/jobs/{id}/log`, never ANSI-interpreted), **Cancel**, **Rerun**, **Copy argv**, and the settled exit code |
| **Tool run detail** | centre tab (`tool:<id>:<job>`) | the normalised result: Floorplan map facts + Open map/Open folder/Copy agent prompt; Rust Anything units/waves/`start_here`/crate fit + next command + Open plan; REA install/launch/server + tools sheet; every failure paints the engine's code and message |
| **Convert sheet** | Tools view + editor action on a `.docx`/`.md`/`.html` | the old convert form (file, target md/txt/html), the capability matrix from `/v1/convert/capabilities`, the dropped-content report, and the result opened in a tab |
| **Recipes view** | Tools view card / main-area list | the 12 recipes, what each proves, licence, last evidence (exit code, duration, artifact hashes), **Run** (consent dialog first), the evidence path |
| **Scan view** | Tools view card ("Security scan") | root picker, findings table (path/kind/line), **Open file at line**, the skipped list with reasons, and the explicit sentence that matched text is never returned |
| **Output** | dock tab | the selected job's log (same component as Run view, read-only) — the old `panel-output` parity row belongs to B3, but B5's runs are its first real content |

### 10.2 The dock is the shared prerequisite (a cross-phase finding)

The shell has no bottom dock (`apps/codedon/src/components/AppShell.tsx`). B3 owes Jobs/Problems, B4
plans Debug, B5 needs Tasks/Tools/Output. Building the dock **once** is cheaper than three colliding
inventions:

- `cd-dock` region between `main` and `StatusBar`, `role="region"` + labelled tab list (RAC `Tabs`),
  persisted height and active tab in the shell's persisted state, keyboard: `Ctrl+J` toggle, `Ctrl+1..9`
  select, `Esc` collapse; the panel is resizable by a splitter that is also a labelled separator with
  arrow-key resize.
- The tab contract is data: `{id, label, glyph, component, badge?}`; a phase mounts a tab by adding a
  descriptor, not by editing the layout.
- **Sequencing**: if B3 lands first, B5 reuses its dock; if B5 lands first, B3/B4 mount into B5's. The
  B5 gate asserts the tab contract so a later phase cannot fork it.

### 10.3 View models (pure, Vitest)

`src/lib/model/tasks.ts` (grouping/ordering, kind labels, `args…` parsing, run-state derivation, rerun
selection), `tools.ts` (card status vocabulary, action enablement matrix, source labels, last-run
formatting, REA lifecycle gating), `convert.ts` (target list from capabilities, dropped-report
formatting, size pre-check), `recipes.ts` (evidence formatting, consent requirement), `scan.ts`
(finding grouping by path/kind, skipped reasons). No component computes a product rule; the engine's
status/codes are painted verbatim (the B3 rule).

### 10.4 Tests and captures

- **Vitest**: the five view models + the dock's tab/geometry reducer; `parseArgs` quoting/escaping.
- **Playwright** (`apps/codedon/e2e/`): `tools.spec.ts`, `tasks.spec.ts`, `taskRun.spec.ts`,
  `convert.spec.ts`, `recipes.spec.ts`, `scan.spec.ts`, run against the **real engine** with fake tool
  binaries on a temp `PATH` and a fake MCP server for REA (the B4 fake rule). Each asserts an aria
  snapshot, zero axe violations, and the specific rows: a card's status word/source/licence, a task
  group and its run, the log tail, the convert dropped report, the recipe evidence hash, a scan finding
  path/line.
- **Parity capture**: the old `ide-tools.png` maps to the web `tools` capture; `gpui-tasks.png` →
  `tasks` + `task-run`; `gpui-convert.png` → `convert`; `gpui-tools*.png` → the three tool cards'
  states (`ready`, `needs_build`, `installed/unavailable`). Captures through Chromium **and** WebKit (the
  repo's proxy rule).
- **Real-tool opt-in job** (`#[ignore]`d CI job): with a real `node`/`cargo`/`npm`/`just` present, run
  the Floorplan scan on a fixture, the Rust Anything build+analyze on a small crate, `just --dump`, and
  (if installed) REA install/launch; record versions and outcomes; "not installed" is a reported skip.

---

## 11. Security, sandbox and trust boundaries (the short list a reviewer checks)

1. **No shell anywhere.** Task argv, tool argv, scaffold check, recipe run: argv arrays; `.cmd`/`.bat`
   programs get `COMSPEC /c <program> <args…>` (the B3 shim); a `sh -c`-shaped argv is refused at
   validation.
2. **Roots are resolved, never supplied.** Every `root` is a registered workspace id; a tool's `root`
   argument is resolved through the registry and proven inside the root. No client path reaches a
   subprocess.
3. **Writes land in a staged copy or the data dir.** Scaffold/vend/convert write to a stage; tool runs
   write under `<data-dir>/tools|maps|recipes`; a tool that must write the user's tree does it through
   the stage apply, not behind the engine's back.
4. **Secrets never persist.** Job argv is redacted before storage; a masked argv is not retryable; scan
   findings never carry matched text; MCP tool arguments are not logged.
5. **Network is a named action.** REA install, Rust Anything first build, and a recipe run with
   `allow_network` are the only network paths, each consent-gated and audited; everything else is
   loopback-only (MCP client refuses a non-loopback URL before any socket).
6. **Agents cannot promote themselves.** The engine's MCP surface declares read-only tool calls at most;
   a mutating action is a human action (or the agent's own terminal, which is the user's grant).
7. **Tool output is data.** MCP content, scan findings, convert reports and tool logs are rendered as
   text/JSON, capped, and never executed; a tool result cannot be turned into an engine command.
8. **The sidecar is not privileged.** fmtmcp has only the roots it was given; the engine owns its pipes
   and its death (tree kill at shutdown).

---

## 12. Testing strategy

| layer | instrument | what it proves |
| --- | --- | --- |
| detection | pure fixtures for every source: a Cargo workspace (members + bins), a package.json (npm and pnpm lock), a pyproject (pytest + scripts), a Makefile (targets/.PHONY), a justfile (via a **fake `just`** that prints a recorded `--dump --dump-format json`), `.codedon/tasks.json` (valid/invalid/over-cap) | grouping, ordering, ids, caps, warnings; **no cargo/npm/pytest/make spawn** (a fake binary that writes a marker file and the test asserts the marker is absent) |
| task run | the real job runner with fake programs (`fake-task` prints lines and sleeps) | argv-only, cwd, env allowlist, timeout, cancel/tree-kill (grandchild marker never written — B3's kill test reused), log cap/truncation, retry rules |
| tool detection | temp `PATH` with fake `node`/`cargo`/`npm`/`just`/`rust-anything`/`floorplan` scripts + a fake MCP server | the status matrix, source precedence (`env` > configured > PATH), cache (second call = no probe), 30 s refresh, honest `needs_build`/`needs_install` |
| tool runs | fake node/cargo/npm (the old test_studio.py pattern) + a fake loopback MCP JSON-RPC server | argv construction, caps, timeouts, cancel, `already_running`, install/launch/stop records, allowlist/confirmation, MCP errors/auth/timeout, session reuse, audit lines |
| MCP host | real stdio child (the fmtmcp sidecar) and the fake HTTP server | dual-era negotiation, `server/discover`, `tools/list`, `tools/call`, `tools/call` refusal, response caps, one-session-per-engine, child death → typed error and respawn |
| convert | the **real fmtmcp** (built in the gate) + the ported negative subset (framing/paths/caps/truncations) | the five tools, roots confinement, 5 MiB/120 s/64 MiB caps, filename rule, `isError` → 422, no panic/hang |
| scaffold/vend | the real library data **when present** (old checkout, read-only) + committed fixtures otherwise | the golden project tree, manifest rewrite (no `workspace = true` left, dev-deps stripped, path deps resolve), licence refusal, `cargo check` fake, deterministic zip, evidence |
| recipes | fixture recipe crates (a tiny vendored crate + closure) and, when present, one real recipe on the opt-in job | sandbox copy, `--offline`, target dir, caps, evidence schema + hashes, consent record |
| scan | fixture files (tokens/keys/assignments/high-entropy/binary) | finding shape, line numbers, masking (the text never appears in the response), caps, skipped reasons |
| contract | revision bless + goldens + bindings check + the route table | additive-only, closed vocabularies, generated TS in sync |
| UI | Vitest view models + Playwright captures | the surfaces above, aria snapshots, axe, keyboard reach |
| determinism | 20 consecutive runs of the fake suite; both OSes required, no `continue-on-error` | no flakes, no OS-conditional logic hidden in the tests |

---

## 13. The chosen stack, stated once

Build **no new runtime and no new protocol**. `codedon-jobs` grows `tasks.rs` (detection plans) and the
existing runner executes them; `codedon-core` grows a content secret scan; `codedon-library` grows
`scaffold`/`vend` on `copy`'s licence gate using `toml_edit` and reviewed templates; a new
`codedon-mcp-host` is the engine's MCP **client** over `rmcp` (stdio on our process guard, streamable
HTTP on a first-party hyper backend, loopback only); `tools/fmt/` is the fmtmcp sidecar built from its
own workspace and driven over MCP; Floorplan, Rust Anything and REA are **detected external tools** run
as durable jobs with the old caps; recipes are an evidence job with offline-first execution; the
contract takes the next free revision; and the UI gets a Tools destination plus **one** dock that B3/B4
also mount into. Every tool action is classified into detect / read-only / mutating, and only the first
two are agent-reachable.

---

## 14. Risks (each with a falsifier)

| # | risk | likelihood | impact | mitigation | falsifier |
| --- | --- | --- | --- | --- | --- |
| R-B5-1 | **B3's route mounting does not land before B5** and B5 grows a second job store to compensate | high | high | B5 step 0 is B3's `JobRuntime` + `/v1/jobs` mounting; the gate asserts one runner | two job tables or two runner modules exist |
| R-B5-2 | **The fmtmcp sidecar drifts** from the vendored format crates (a second lockfile nobody updates) | medium | high | its own `cargo deny`/tests/negative suite in CI; refresh procedure in `tools/fmt/VENDORING.md`; a `cargo update` there is a reviewed change | a sidecar advisory or a drifted SCRAP provenance not caught by CI |
| R-B5-3 | **Vendored format crates carry an advisory** we cannot patch (the craft-libs tree is ours, so a patch is possible but costly) | medium | medium | its own advisory gate; the sidecar's blast radius; a documented "format tree advisory" exception process like typst's | `cargo deny` in `tools/fmt` fails with no documented exception |
| R-B5-4 | **The Rust scaffolder diverges from the Python one** (manifest rewrite edge cases: workspace inheritance, patches, members with `default-features`, `license-file`) | high | high | golden parity fixtures generated from the old CLI output for the 12 recipes + 3 scraps; a differential test in the opt-in job (old CLI vs port on the same picks) | a generated project differs from the old CLI's for the same picks |
| R-B5-5 | **Recipes cannot run offline** (vendored crates need registry deps not in the local cache) | high | medium | offline is the default and a failure is honest (`recipe_offline_failed` with the missing crate); `allow_network` is the recorded opt-in; CI warms a cache | a recipe that succeeds online fails offline with no named cause |
| R-B5-6 | **`just`'s JSON shape drifts** across versions | medium | low | parse defensively; unknown/missing fields degrade a task row, not the route; a version floor in the probe (`just_unsupported` with the reason) | a justfile project shows zero tasks with a shape error not surfaced as `just_unsupported` |
| R-B5-7 | **Tool detection lies** (a same-named program, a PATH shim, a floorplan dir without the skill) | high | medium | the source/path/notes fields make the heuristic visible; `missing`/`unavailable` are distinct; no invented version | a card says `ready` and the action fails with an engine bug rather than a typed `tool_missing` |
| R-B5-8 | **REA install is 325 MB and network-bound**, and its Node engine range excludes the user's node | high | medium | explicit consent, install path in the data dir, a disk-space report, a node-version check with the package's own `engines` range | install fails with a raw npm error rather than `rea_node_unsupported` |
| R-B5-9 | **A mutating tool is agent-reachable** (a new MCP tool declared carelessly) | low | critical | the tier table is a contract test: every declared tool maps to detect/read-only; a mutating declaration fails the test | an MCP tool call causes a build/install/scaffold with no consent row |
| R-B5-10 | **Convert's two meanings** (`/v1/documents/convert` encoding vs `/v1/convert` format) collide in review or in the UI | medium | medium | distinct paths, distinct types, one changelog sentence, a contract test asserting both shapes | a client sends `DocumentConvertRequest` to `/v1/convert` or vice versa |
| R-B5-11 | **The dock is built three times** (B3/B4/B5) | high | medium | the tab-descriptor contract + a gate; B5 builds it only if absent | two dock components, two geometry models |
| R-B5-12 | **The task `args…` dialog becomes a shell** ("it's easier to just join the string") | medium | high | the UI parses to a list; the engine re-validates; a test asserts `; rm -rf /` arrives as one argv entry | a task argv contains a shell metacharacter path that reaches `COMSPEC /c` with `-c` |
| R-B5-13 | **Scaffold writes the user's tree in place** on a partial failure | medium | high | writes go to a stage then apply; the B3 stage rules | a failed scaffold leaves a half-written project without a stage/discard |
| R-B5-14 | **Windows shims** (`.cmd` npm/just/make wrappers) break argv delivery | high | medium | the `COMSPEC /c` shim rule + a test per shim; `PATHEXT` in the allowlist | a task with a quoted argument loses its quoting through a `.cmd` |
| R-B5-15 | **Contract revision collision with B4** | high | low (process) | "next free at landing" is the rule; the changelog is the authority | two sections claim one revision |
| R-B5-16 | **Tool output blows the UI** (a 64 MiB plan, a 300 K-line map) | medium | medium | the old caps + UI virtualization/truncation with the reason painted | a frame over 64 KiB or a frozen tab on the 64 MiB cap |
| R-B5-17 | **Recipe evidence is mistaken for a verification receipt** | medium | medium | the schema is `recipe-evidence/1`, never `receipt/2`; the UI says "evidence, not a verdict"; promotion is an explicit receipt action | a UI row paints a recipe run as verified |

---

## 15. B5 gates (each testable, in the repository's gate style)

All on Windows 11 and macOS 15+, numbers stored under `docs/evidence/b5/`.

| # | gate | threshold / evidence | new |
| --- | --- | --- | --- |
| G-B5-1 | **Task detection** | per-source fixtures (Cargo workspace+bins, package.json npm/pnpm, pyproject/pytest/scripts, Makefile, justfile via a fake `just`, `.codedon/tasks.json` valid/invalid/over-cap); grouping/order/ids/labels/`needs_args`/`detected_from`/warnings equal the fixture goldens; caps 48/30/24/depth 3; a fake cargo/npm/pytest/make that writes a marker is **never executed**; scrapbook root refused | new |
| G-B5-2 | **Task run** | argv-only (an injected shell string stays one argv entry); cwd confined and labelled; env = allowlist only (no `CODEDON_*`); 30-min cap; cancel kills the tree (grandchild marker absent); 500 KB log cap + 300-line tail + control escaping; retry refused for a redacted argv | new |
| G-B5-3 | **Jobs integration** | a task appears in `/v1/jobs`, `GET /v1/jobs/{id}/log` byte-offset paging, cancel/retry via the job routes, recovery marks `interrupted` on restart; no second runner exists (grep + DAG) | new |
| G-B5-4 | **Tool detection** | the status/source matrix with fake binaries on a temp PATH (incl. `env` precedence, `needs_build`, `needs_install`, `installed`, `unavailable`, `missing`); 30 s cache (second call = zero probes); `--version` bracket; REA only `listening` after a real `tools/list`; no version invented | new |
| G-B5-5 | **Floorplan** | a real `scan.mjs` run from the detected skill on a fixture (node present) → `scan.json`/`index.html`; `needs_agent` without `architecture.json`; agent file copy from `<root>/floorplan/`; caps 300 s/4 MiB/64 MiB; cancel | new |
| G-B5-6 | **Rust Anything** | fake cargo build (incl. stale-lock retry) → binary; `analyze --json` + Markdown + `map` fallbacks; `plan_source`/`fallback`; no `go`/`bridge`/`record`/`diff`/`gate` ever spawned; caps 1,200 s build / 300 s analyze | new |
| G-B5-7 | **REA lifecycle** | fake npm install (no network) → `installed`; launch on a free loopback port → `already_running`/`listening`; stop only our pid; connect/tools/call against a fake MCP server: confirmation refusal, allowlist refusal, write-mode refusal, RPC error, timeout, unreachable, auth; audit lines | new |
| G-B5-8 | **MCP host** | stdio (real fmtmcp) + streamable HTTP (fake): dual-era negotiation, `server/discover`, `tools/list`/`tools/call`, response caps, one session reused, child death → typed error + respawn, non-loopback URL refused before any socket, no `reqwest`/TLS in the graph | new |
| G-B5-9 | **Convert** | the real fmtmcp built in the gate: the five tools; `POST /v1/convert` docx/md/html → md/txt/html with the dropped report; 5 MiB/120 s/64 MiB caps; filename rule; traversal/root escapes refused; `isError` → 422; the ported negative subset (framing, paths, truncations) passes; `GET /v1/convert/capabilities` equals the server's |
| G-B5-10 | **MCP surface** | declared tools re-derived: `fmt_*`, read-only `tools_*`, `convert_*`, `security_scan`, `tasks_list`; `library_scaffold`/`library_vend` still refused with the phase reason (or declared only after the mutating tier is agent-safe); digest re-blessed; every declared tool maps to the detect/read-only tier | new |
| G-B5-11 | **Scaffolder** | golden project tree for 1 pick / multi pick / part pick / `--ci` / `--no-check`; no `workspace = true` remains; dev-deps stripped; path deps resolve; licence refusal before any write; deterministic zip; staged write + apply/discard; the typed result equals the old `SCRAPLIB_RESULT` fields | new |
| G-B5-12 | **Vend** | closure resolution (siblings), dev-deps stripped, standalone workspace, `cargo check` (fake) pass/fail/skipped, `SCRAP-VENDORED.md` provenance | new |
| G-B5-13 | **Recipes** | catalog from the library root (and the honest empty state); sandbox copy; offline default (`recipe_offline_failed` with the missing crate); `allow_network` recorded; 600 s cap; cancel; `recipe-evidence/1` schema + artifact SHA-256s; consent row; never a `receipt/2` | new |
| G-B5-14 | **Security scan** | fixture findings (token/private key/assignment/high-entropy) with path/kind/line; matched text absent from the response, the audit row and the log (grep the response bytes); binary/skipped reasons; caps; audit `security.scan` | new |
| G-B5-15 | **Contract** | next free revision blessed: routes/types/events/codes + goldens + bindings + changelog (with the two-convert sentence); no revision collision | new |
| G-B5-16 | **UI view models** | `tasks`/`tools`/`convert`/`recipes`/`scan` reducers + dock tab/geometry reducer + `parseArgs`; honest status vocabulary; disabled-with-reason; no product rule in a component | new |
| G-B5-17 | **Parity captures** | Playwright `tools`, `tasks`, `task-run`, `convert`, `recipes`, `scan` (Chromium + WebKit) against the real engine + fake tools; aria snapshots; axe zero; the old `ide-tools.png`/`gpui-tasks.png`/`gpui-convert.png` rows represented | new |
| G-B5-18 | **Accessibility** | keyboard-only path for the dock, task picker, run cancel, tool actions, convert form, scan table; the RAC tripwire (no div-button tree/tab); focus returns after a dialog | new |
| G-B5-19 | **Boundaries** | no shell; argv redaction before storage; a masked argv not retryable; writes only to stage/data dir; non-loopback MCP refused; every declared MCP tool in the detect/read-only tier; tool output never executed | new |
| G-B5-20 | **Hygiene** | `cargo deny` on the root **and** `tools/fmt`; DAG (`check_dag.py`) with the new `mcp-host` edge; `gen_third_party.py --check` (root + sidecar); `check-licence-gate.ps1`; clippy `-D warnings`; no new `unsafe`; MSRV 1.98 check | new |
| G-B5-21 | **Performance** | warm `GET /v1/tasks` p95 ≤ 150 ms on a 500-file project; task start (POST→running) p95 ≤ 100 ms; log tail paint ≤ 200 ms for 300 lines; detection `GET /v1/tools` warm ≤ 50 ms; convert of a 1 MiB docx ≤ 2 s on the reference machine | new |
| G-B5-22 | **Exit/edge** | empty project → empty task list with the "nothing detected" state, not an error; no tool installed → cards `missing` with the install hint; engine restart mid-run → `interrupted`; sidecar killed → typed error + respawn, not a daemon crash | new |

**What B5 deliberately does not prove:** that any particular external tool version works on a machine
where it is not installed (the opt-in job reports); macOS tool behaviour (CI jobs record it); a kernel
sandbox (not claimed); recipe supply-chain provenance beyond the pinned commits and licence files
(that is the library's job); that a scaffolded project is *good* code (it is a build-checked assembly).

---

## 16. Proposed edits to the governing documents (proposed, **not applied**)

- `docs/PARITY.md`: replace the B5 row with the landed criteria — "tool registry + three detected tools
  + fmtmcp sidecar over MCP + task runner (cargo/node/python/make/just/custom) + scaffold/vend port +
  recipe evidence + security scan + Tools/Tasks/Output dock, with the parity captures and G-B5-1…22".
  Add to "What is explicitly not being carried over": the bundled Floorplan/Rust Anything copies and the
  local scaffolder GUI (a capability move, not a cut), and the old `fmtmcp` NDJSON internal hop.
- [`../rebuild-core-architecture.md`](../rebuild-core-architecture.md): §3.1 crate table — add
  `codedon-mcp-host` (`{model, rmcp}`; MCP client transports) and the engine edge to it; correct the
  `codedon-core` row's "jobs · tasks" to "tasks detection lives in `codedon-jobs`; core owns the secret
  classifier and the fs boundary"; §4.1 E2 — record that detection reads manifests and only `just` is
  probed; §8 — record the content-scan extension, the tool consent tiers and the write targets
  (stage/data dir); §10 V8 — add the five B5 budgets; §12.1 — the new pins (`toml`, `toml_edit`,
  `regex`) and the sidecar workspace's licence policy; §14 — insert **Phase B5** with G-B5-1…22 and the
  note that B5 = B3's mounting + the new routes.
- [`../DECISIONS.md`](../DECISIONS.md): a component decision "Phase B5 (tools, tasks, recipes)" with the
  five adoptions: fmtmcp as an MCP sidecar (not linked); tools detected not bundled; `toml_edit` +
  reviewed templates (no template engine); recipes as evidence jobs; one dock.
- `contract/v1/CHANGELOG.md`: the next free revision section once landed (routes/types/events/codes,
  and the `documents/convert` vs `convert` distinction); not written now.
- `crates/README.md`: rows for `mcp-host/` and the extended responsibilities of `jobs/` (tasks),
  `library/` (scaffold/vend), `core/` (content scan).
- `docs/research/phase-b3-jobs-sandbox.md` / B4 record: cross-reference "B5 owns the dock primitive if it
  lands first" and "B5 takes the next free revision" (this record supersedes neither).

---

## 17. Unverified and open items (each names where it is discharged)

| # | item | why it is open | discharged by |
| --- | --- | --- | --- |
| 1 | **fmtmcp 2.0.0 builds and passes its negative suite in this repo's workspace** | the old build was edition 2024/MSRV 1.95 in its own workspace; the new `tools/fmt` copy is new plumbing | G-B5-9 + G-B5-20 (build, tests, deny, negative suite) |
| 2 | **`rmcp` 3.12.0's `transport-streamable-http-client` works with a first-party hyper backend** | the SDK's `StreamableHttpClient` trait is read from docs; the backend is unbuilt | G-B5-8; if it is not viable, the named fallback is `transport-streamable-http-client-reqwest` (adds reqwest + rustls, a recorded dependency decision) |
| 3 | **`just --dump --dump-format json` shape across 1.x** | the README documents the flag and the format was stabilised, but the exact recipe/parameter/dependency fields vary | G-B5-1 with the fake `just` fixtures + G-B5-4's version floor; a shape change is `just_unsupported`, not a crash |
| 4 | **REA's `mcp --http` endpoint against the `rmcp` client** | old repo proved the HTTP JSON-RPC path with its own client; the new SDK path is unmeasured | G-B5-7 fake server + the opt-in real-REA job |
| 5 | **Scaffolder parity with the Python CLI** | the port is a rewrite; the old CLI's edge cases (license-file, patches, default-features) are not enumerated | G-B5-11 goldens + the opt-in differential job |
| 6 | **Recipes' offline feasibility** | the vendored recipes need registry deps; whether the CI cache covers them is unmeasured | G-B5-13 with a warm cache job; the failure mode is named |
| 7 | **`make` on Windows** (`make` vs `mingw32-make` vs `nmake` target syntax) | detection is data; the observed binaries matter | G-B5-1 fixtures + the Windows real-tool job |
| 8 | **The dock's interaction with B3's Jobs/Problems** | both phases want the region; only one can be first | the tab-descriptor contract + whichever lands first; the gate asserts it |
| 9 | **Tool-card persistence and migration 0003** | the schema is decided here, not written | G-B5-4/G-B5-15 |
| 10 | **The exact next contract revision** | depends on B4's landing order | G-B5-15; §9.1 names both cases |

---

## 18. Sources

Primary (fetched/read 2026-12-02):

- Model Context Protocol: the **2026-07-28** specification announcement
  (<https://blog.modelcontextprotocol.io/posts/2026-07-28/>; stateless per-request `_meta`,
  `server/discover`, `resultType`, the tasks extension) — the current revision; the repo's dual-era
  server (`crates/mcp`) and the old server's dual-era notes are consistent with it.
- crates.io API metadata: `rmcp` **3.12.1** (published 2026-12-02 18:54Z, Apache-2.0, edition 2024,
  rust-version 1.88, 76 versions; feature list incl. `client`, `transport-async-rw`,
  `transport-streamable-http-client`, `transport-streamable-http-client-reqwest`,
  `transport-child-process`); `toml` **1.2.3+spec-1.1.0** (MIT OR Apache-2.0, 1.85);
  `toml_edit` **0.25.21+spec-1.1.0** (MIT OR Apache-2.0, 1.85); `cargo_metadata` **0.23.1** (MIT, 1.86);
  `minijinja` **3.1.0** (Apache-2.0, 1.70); `handlebars` **6.4.4** (MIT, 1.85); `tera` **2.4.0** (MIT);
  `askama` **0.16.1** (MIT OR Apache-2.0, 1.88); `ripsecrets` **0.1.11** (MIT, 2025-05-27); `just`
  **1.59.0** (2026-10-15, **CC0-1.0**, rust-version 1.89).
- `rmcp` docs: `rmcp::transport::streamable_http_client` (the `StreamableHttpClient` trait and the
  backend-agnostic `StreamableHttpClientTransport`).
- `just`: the manual (<https://just.systems/man/en/>) and the README/changelog
  (<https://raw.githubusercontent.com/casey/just/master/README.md>,
  <https://raw.githubusercontent.com/casey/just/master/CHANGELOG.md>): `--dump --dump-format json`,
  "Metadata can be read using `just --dump --dump-format json`", `--json` as a synonym (master's
  changelog), and the JSON dump's stabilisation entry.
- Old-repo docs (read-only): `docs/tools-integrations.md`, `docs/workflows.md`, `docs/scaffolder.md`,
  `docs/mcp-server.md`, `docs/fmtmcp-hardening.md`, `docs/repo-scrapper.md`, `docs/gpui.md`
  (§Task runner / §Tools / §Workflows), `tools/bundled/{README.md,floorplan/rust-anything/rea VENDORED.md}`,
  `tools/fmtmcp/{Cargo.toml,VENDORING.md,src/main.rs}`, `recipes/README.md`,
  `catalog/{tools,workflows,dependencies,corpora}.md`, `THIRD_PARTY.md`, `docs/claims.md`,
  `docs/img/{ide-tools,gpui-tools,gpui-tools-map,gpui-tools-bundled,gpui-tasks,gpui-convert}.png`.

Repository (new, read-only in this pass):

- `docs/PARITY.md`; `docs/rebuild-core-architecture.md` §2.4/§3/§4.1/§8/§10/§12/§14;
  `docs/DECISIONS.md`; `docs/scaffold-phase-b1-evidence.md` §9; `docs/scaffold-phase-b3-evidence.md` §8;
  `docs/research/{step-3-engine-stack,step-9-terminal-stack,step-10-agent-stack,phase-b2-receipts,
  phase-b3-jobs-sandbox,phase-b4-debugger}.md`.
- `crates/jobs/src/{lib,runner,process,check,log,redact,workflow}.rs`; `crates/engine/src/{documents,
  services}.rs`, `crates/engine/src/http/{mod,documents,library}.rs`; `crates/mcp/src/{lib,server,
  client,verify}.rs`; `crates/library/src/{copy,licence_bundle,catalog,model}.rs`; `crates/api/src/
  {jobs,library,documents,error,routes}.rs`; `contract/v1/{VERSION,CHANGELOG.md,Routes.json}`;
  `Cargo.toml`, `Cargo.lock`, `deny.toml`, `THIRD_PARTY.md`, `vendor/terminald`;
  `tools/{stage-sidecars.ps1,gen_third_party.py,check_dag.py,check-licence-gate.ps1}`;
  `apps/codedon/src/{components/{AppShell,ActivityBar,Sidebar,TerminalPanel}.tsx,lib/model/{palette,
  shellReducer}.ts}`, `apps/codedon/e2e/*.spec.ts`.
