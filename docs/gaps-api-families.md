# Gap record — the missing engine API families (status/engine/overview/help/connect/watch)

*2026-12-03. Closes the matrix-B rows in [`PARITY-GAPS.md`](PARITY-GAPS.md) §4 and §5.1 for
"Health/doctor/status/overview/help/connect" and "Watch (scriptable)" — the last missing read-only
engine families from the old product's 173-route surface.*

**App feature only; no release work.** Seven read-only `/v1` routes, their wire types, one additive
error code, one additive check field (from the concurrent project-test work), the Help activity and
the `ide-help` capture. No new dependency, no new runtime service, no token exposure.

---

## 1. What was missing (verbatim from the audit)

> `GET /api/help`, `/api/help/<id>`, `/api/status`, `/api/engine`, `/api/overview`, `/api/connect`
> — "`/v1/health` only; help topics deferred to B7" (`PARITY-GAPS.md` §5.1)
>
> Watch: `POST /api/watch/{start,stop}`, `GET /api/watch/{events,list}` — "core watcher +
> `/v1/events` SSE (different consumer)" (`PARITY-GAPS.md` §5.1)

The old engine's `status()`/`engine_info()`/`connect()` exposed the product's own state (mode,
capabilities, limits, MCP wiring, offline help) so the UI, the CLI and support patches did not each
re-implement it. The rebuild had `/v1/health` (a handshake) and `codedond doctor` (a CLI probe), but
no route a desktop surface could read.

## 2. What landed (contract schema revision 25)

### 2.1 Routes

| route | returns | source of truth |
| --- | --- | --- |
| `GET /v1/status` | [`StatusResponse`]: state, contract, process facts, optional `?workspace=` scope, registry counters, capability summary | live `AppState`, `Core::stats`, the compiled `ROUTES` table |
| `GET /v1/engine` | [`EngineDetailResponse`]: version, build profile/target/stamped commit, data dir, pid, uptime, the real limits | `env!` build facts + the constants the router/services enforce |
| `GET /v1/overview` | [`OverviewResponse`]: real counts for workspaces/projects/jobs/receipts/library; optional `?workspace=` scope | the existing families' own stores/routes |
| `GET /v1/help` | [`HelpIndexResponse`]: the nine-topic catalog, optional `?q=` offline filter | embedded `docs/help/*.md` static assets |
| `GET /v1/help/{topic}` | [`HelpTopicResponse`]: one topic + its Markdown body + the asset path | the same embedded catalog |
| `GET /v1/connect` | [`ConnectResponse`]: loopback URL, auth facts (**never the token**), contract header, JSON/SSE transport, MCP mount, desktop discovery files | live `AppState.port`, the MCP mount's status row, the RPC constants |
| `GET /v1/watch` | [`WatchResponse`]: watcher roots/status/gaps, event-ring state, the honest "not scriptable" index | live `Core::stats` |

All seven are inside the authenticated router: host guard → bearer token → contract header → CSRF →
body/deadline, like every route except `GET /v1/health`. `crates/engine/tests/api_families.rs`
asserts the 401 before any handler.

### 2.2 Honesty rules (the reason the shapes look the way they do)

- **No fabricated zeros in `/v1/overview`.** Every count is `Option<u64>` on the wire. `null` means
  "not established" and `notes` names why: the library root is not configured, the receipt store
  could not be read, the 10,000-row scan cap was reached, or the engine was built without the
  library feature. A fresh engine's `0` is a real zero, read from the same route that lists the rows.
- **Capabilities are derived, not promised.** `CapabilitiesView.routes` is `ROUTES.len()` and
  `families` is the unique first path segment of the compiled table; `features` are booleans over
  that list. A family cannot be advertised while it is absent from the table.
- **The token is never on the wire.** `/v1/connect` exposes the loopback URL, the auth scheme/header
  and the token **file name** (a discovery fact), never the token, its hex, or its contents.
  `ConnectAuthView.token_exposed` is the constant `false`; the route test greps the raw body for the
  live token and fails if it appears.
- **`/v1/watch` does not invent the old family.** The core watcher publishes into the event stream;
  the old `watch/start|stop|events|list` long-poll family is not reproduced. The route returns the
  watcher state (roots, backend, active/degraded/failed + reason, gap counters) and the event-ring
  state, and reports `subscriptions.supported: false` and `scriptable.{start,stop,events,list}:
  false` with the replacement named. This is an index of the substitution, not a stub that lies.
- **Limits are the enforced constants.** `/v1/engine` reads `BODY_LIMIT_BYTES`,
  `WRITE_BODY_LIMIT_BYTES`, `DOCUMENT_BODY_LIMIT_BYTES`, `BODY_DEADLINE`, `Core::limits()`,
  `Core::caps()`, the `codedon-jobs`/`codedon-agents`/`codedon-core::event` caps. The test compares
  them to the same constants, so a route can never advertise a limit the engine does not enforce.

### 2.3 Offline Help (static assets, no runtime filesystem dependency)

The old route read `docs/help/*.md` from the checkout. The rebuild embeds the topic bodies with
`include_str!` from [`docs/help/`](help): `keyboard`, `terminal`, `agents`, `receipts`, `library`,
`projects`, `search`, `debug`, `computer`. The catalog order is the reading order; ids are stable
contract values. Search is the old small offline filter (whitespace terms, every term, case-
insensitive over title/summary/tags/body), not a ranked index. A query over 200 chars is
`invalid_query`; an unknown topic is `help_topic_not_found` (404) with `details.topics` carrying the
nine ids.

### 2.4 Additive wire changes in the same revision

- `ErrorCode.help_topic_not_found` (404) → `ErrorCodeVocabulary` changes.
- `CheckRequest.path` (optional, omitted when absent) from the concurrent project-test work: the
  workspace-relative directory a check runs in; the canonical `CheckRequest` golden is unchanged
  because the fixture omits the `None`.
- 32 new public types. `contract/v1/VERSION`: revision 25, digest
  `fnv1a128:5cdd0a04a04bf373bf2d742158d37eaf`; 578 golden cases (was 546); 259 route templates
  (was 252).

### 2.5 Shell/UI consumption

- **Help activity** (`components/help/HelpView.tsx`): a React Aria two-pane surface — a searchable
  ListBox of the catalog (server-side `help_index` with the query) and a topic reader showing the
  Markdown body, with the asset path and body size. It is a direct activity (like SCM/Projects/
  Inspect, no new command id), so the palette/keymap vocabulary is unchanged.
- **About** reads `engine_info` (the `/v1/engine` projection) for the build profile/target, the
  stamped commit, the data directory, the uptime and a limits summary; it keeps the existing
  `app_info`/`engine_status` facts. Nothing shown is hard-coded.
- Both are typed Tauri command proxies (`help_index`, `help_topic`, `engine_info`); the engine token
  stays in Rust exactly as for every other command.
- **Capture:** `docs/evidence/gaps-api-families/ide-help.png` + `.aria.txt` from the Chromium project
  (the WebView2 proxy), asserted in both browser projects; the capture is a new-only name outside the
  35-old matrix, like `ide-inspect`.

## 3. Tests and evidence

### 3.1 Rust

- `cargo test -p codedon-api` — 86 unit tests plus the 8 contract-gate tests; the golden set is
  byte-current, the manifest/VERSION/changelog agree, and the gate still refuses an unannounced
  change.
- `cargo test -p codedond --test api_families` — **8 passed**, real `codedond` binary over a
  loopback socket:
  - `status_reports_the_live_engine_and_derived_capabilities`
  - `a_workspace_scope_is_validated_and_echoed` (200 scoped, 404 unknown, 400 malformed)
  - `engine_reports_build_data_dir_pid_uptime_and_limits`
  - `overview_counts_agree_with_the_other_family_routes` (each count compared to its route; the
    library `null` carries a note)
  - `help_is_the_embedded_static_catalog` (nine ids in order, the DAEMON filter, the embedded body,
    the typed 404 listing the ids)
  - `connect_never_exposes_the_token` (raw body grep for the live token)
  - `watch_reports_the_watcher_and_not_the_old_scriptable_family` (one open workspace → one root)
  - `the_new_routes_are_authenticated` (401 on all seven)
- `crates/engine/src/help.rs` unit tests assert every embedded body's H1 matches its catalog title
  and every id is a unique slug; `crates/api/src/ops.rs` and `help.rs` unit tests pin the
  omit/`null`/no-token shapes.

### 3.2 UI

`apps/codedon/src/components/__tests__/helpView.test.tsx` (Vitest + testing-library) covers the
catalog load, the search filter call, the topic reader and the honest error state;
`apps/codedon/e2e/gaps.api-families.spec.ts` drives the production bundle against the typed bridge in
Chromium **and** WebKit (open Help, filter, open a topic, assert the body/heading, axe 0) and writes
the Chromium capture.

### 3.3 The gate run (2026-12-03)

- **Rust:** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D
  warnings` and `cargo test --workspace --locked -j 2` all passed. Two stale expectations surfaced
  by the revision bump were fixed in the same batch: `crates/engine/tests/agents_workflow.rs` (a
  hard-coded `schema_revision == 24`) and `crates/engine/tests/core.rs` (a hard-coded 252-route
  count); both now read `SCHEMA_REVISION` / the new count.
- **Contract:** `cargo test -p codedon-api` (86 unit + 8 contract-gate tests) passed; `VERSION`,
  `schema.json`, `SCHEMA_REVISION` and the `schema_revision 25` changelog section agree on digest
  `fnv1a128:5cdd0a04a04bf373bf2d742158d37eaf`.
- **Shell (separate cargo workspace):** `cargo fmt --all --check`, `cargo clippy --all-targets
  --features custom-protocol,fake-engine,crash-monitor -- -D warnings`, the serial
  `cargo test --features custom-protocol,fake-engine,crash-monitor` (164 lib + 4 bindings + 7
  supervisor + 3 event-view + 3 DAP-install + 1 crash record; the two operator/network gates
  ignored) and `cargo deny --config ../../../deny.toml check` passed. The new commands are
  registered in the allowlist, the capability file and the generated `commands.json`.
- **Supply chain / structure:** `cargo deny check` (advisories/bans/licenses/sources ok),
  `tools/check_dag.py --self-test` + gate (19 crates), `tools/gen_third_party.py --check`,
  `tools/check-licence-gate.ps1` (the AGPL fixture is rejected) and `tools/check_versions.py`
  passed.
- **UI:** `pnpm fmt:check`, `pnpm lint`, `pnpm typecheck`, `pnpm test` (Vitest, 495 tests),
  `pnpm test:browser` (56 CM6 tests in Chromium+WebKit), `pnpm licenses:check`,
  `pnpm third-party:web:check` and `pnpm build` passed; `pnpm bindings:export` is idempotent (a
  second run changes no generated file).
- **Playwright:** the full suite passed (373 passed, 72 Chromium-only/list skips); the only
  non-pass was the known 50k-line editor performance test, which failed its p95 assertion once
  under the loaded run and passed on Playwright's retry (`1 flaky`, not a failure).
- **Evidence refresh:** the new Help item is in the activity bar, so the full Playwright capture
  runs refreshed every committed capture's screenshot and aria snapshot (115 files, +2 aria lines
  each — the Help button — plus the expected screenshot bytes). That is the parity evidence
  catching up with the UI, not an unrelated change.

## 4. Limits / remaining (named, not cut)

- **The scriptable watch family is not reproduced by design.** The replacement (core watcher +
  authenticated SSE with replay/gap) already has the behaviour; `/v1/watch` is the read-only index.
  An agent that needs a subscription uses `GET /v1/events`; a long-poll reimplementation would be a
  second event path.
- **`/v1/overview` is a read of the existing families, not a new store.** Its counts therefore
  inherit their limits: a job/receipt count over the 10,000-row scan cap is `null` (with a note), and
  the library count is `null` when the library root is unconfigured.
- **No `doctor` route.** The old `/api/doctor` was a probe run; `codedond doctor` remains the CLI
  probe, and `/v1/engine` + `/v1/status` give the desktop the facts without running probes. A
  `/v1/doctor` route would need a cache/consent decision; it is not added here.
- **Help is read-only and compiled-in.** Adding a topic is a code+asset change (by design: offline,
  no filesystem dependency), not a user-editable docs folder.
- **Build commit.** `/v1/engine.build.commit` is `null` unless the build stamps
  `CODEDON_BUILD_COMMIT`; the release pipeline does not set it yet (release work, out of scope here),
  and the field is explicit `null` rather than a guessed checkout hash.
- **Real WebView2/WKWebView run** stays gate-4 `[NOT RUN]` (the captures are the production bundle in
  Chromium/WebKit proxies), unchanged by this work.
