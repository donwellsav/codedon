# gaps-terminal-cli — the operator terminal CLI and the control environment

*2026-12-04, terminal-control CLI/env follow-up. Scope: `docs/PARITY-GAPS.md` row 897
("Terminal control API — 12 HTTP routes + `codedon-gpui terminal` CLI + env injection"), whose
remaining column named exactly two things: **no operator CLI subcommand equivalent** and **no
`CODEDON_TERMINAL_*` env injection (B8.8)**. This record closes both without changing the wire
contract: no route, type, golden, `ErrorCode` or schema revision moved.*

**The one-line result.** `codedond` — the existing first-party CLI (serve/status/stop/doctor) and
the binary that already owns data-directory/token discovery — gains a **`terminal` command group**
with the twelve verbs (`create`, `split`, `list`, `read`, `send`, `wait`, `rename`, `focus`,
`resize`, `close`, `transcript`, `status`), `--json`, typed errors, bounded deadlines and
direct-to-daemon discovery. Every terminal session created by the shell (UI/launcher) **and** by
the engine's `/v1/terminal/sessions` create/split routes now receives the documented
`CODEDON_TERMINAL_SESSION`, `CODEDON_TERMINAL_SOCKET`, `CODEDON_TERMINAL_TOKEN`,
`CODEDON_WORKSPACE` and `CODEDON_TERMINAL_CLI` environment, so an agent inside a session can drive
**its own** session through that CLI or the existing `terminal_*` MCP tools. The token never appears
in the UI, JSON, human output, logs or the fallback journal; the in-process fallback gets only the
session variables and says so.

No new crate, no new package and no new dependency: the command group lives in
`crates/engine/src/terminal_cli.rs` (the engine already links `codedon-terminal`), the environment
contract lives in `crates/terminal/src/control_env.rs`, and the vendored `codedon-terminald` is
**unchanged** (no P8 patch; the vendor drift check still describes upstream@`bea9cdd3be` + P1–P7).

---

## 1. Why this binary (and not a new `codedon-terminal` sidecar)

The old product's CLI was `codedon-gpui terminal` (inside the desktop binary). The vendored
`codedon-terminal` sidecar already speaks the daemon protocol for eight verbs, but:

- it is **vendored** (an extra patch series entry, a provenance update and a drift-check change);
- it deliberately accepts the old platform-**shell** `--command` form, while this task requires
  argv-only creation;
- it cannot reach the engine-owned presentation facts (`rename`/`focus`).

`codedond` is the right existing binary: it is first-party, it is the CLI that already documents an
exit-code contract and resolves the data directory/engine token, and its crate already depends on
`codedon-terminal` (DAG edge unchanged). Adding the group there means no new binary is staged, no
installer payload changes and no vendor patch.

## 2. The CLI surface

```
codedond terminal [--json] [--socket <ENDPOINT>] [--token-file <PATH>]
                  [--terminal-data-dir <DIR>] <COMMAND>

  status                                      daemon reachable? pid, protocol, session counts
  create [--session <ID>] [--cwd <DIR>] [--workspace <ws-…>]
         [--cols N] [--rows N] [--argv <ARG>]…  create or reattach; argv verbatim
  split <SESSION> [--direction right|down] [--cwd <DIR>]
        [--cols N] [--rows N] [--argv <ARG>]…   a sibling in the parent's workspace/cwd
  list [--include-exited] [--workspace <ws-…>]  the daemon's session rows
  read <SESSION> [--offset N] [--limit N] [--scrollback]
  send <SESSION> [TEXT]… [--submit] [--interrupt] [--answer-prompt]
  wait <SESSION> --for exit|idle|attention [--timeout <SECS>] [--idle-ms <MS>]
  rename <SESSION> <LABEL>                     engine presentation store
  focus <SESSION>                              engine-recorded intent (the shell applies it)
  resize <SESSION> --cols N --rows N           advisory
  close <SESSION> [--expect-incarnation <ID>]
  transcript <SESSION> [--out <PATH>]          bounded raw recording
```

Rules the implementation fixes (not taste):

- **No shell string.** `create`/`split` take repeated `--argv`; there is no `--command` and
  `clap` rejects it. `argv[0]` empty or any NUL is a typed `invalid_argv` refusal before any daemon
  contact. A `--argv` value that starts with `-` is accepted because the values are collected by
  the flag (`--argv --wait`), never re-split.
- **No hidden defaults for destructive verbs.** `close` is fenced only when
  `--expect-incarnation` is given; without it the daemon's own kill path runs (the same one the UI
  uses). `rename`/`focus` refuse with `engine_unavailable` when no engine is running rather than
  writing a private copy of the label.
- **`send` keeps the agent guard.** The confirmation-menu heuristic is on by default (the same
  `agent_prompt_blocked` refusal the MCP tool has); `--answer-prompt` is the explicit human action
  that turns it off.
- **`wait` is bounded and honest.** `--timeout` is 1..=600 s (default 30), `--idle-ms` 1..=60 000
  (default 500), and a timeout is the `satisfied:false` result the daemon returns — printed as a
  timeout and exiting `4`, never an error claiming success.
- **Every control round trip is bounded** (20 s; `wait` gets its deadline + 5 s) by running the
  blocking daemon work on a worker thread and returning the typed `timeout` error instead of
  hanging the CLI on a wedged daemon.

## 3. Discovery (daemon first)

The session verbs go **straight to `codedon-terminald`** over its authenticated local socket, which
is why the injected environment names the endpoint and token. Precedence, highest first:

1. `--socket` / `--token-file`;
2. `CODEDON_TERMINAL_SOCKET` / `CODEDON_TERMINAL_TOKEN` (the token **value**, as injected);
3. the daemon data directory: `--terminal-data-dir` → `CODEDON_TERMINAL_DATA_DIR` → terminald's
   platform default (`CODEDON_TERMINALD_HOME` aware), with the token path and endpoint taken from
   the daemon's own pid record when it names non-default ones.

`rename` and `focus` are the exception, and are documented as such: labels and the focus intent are
**engine presentation facts** (the daemon has no label/focus field). The CLI calls the running
engine's existing `/v1/terminal/sessions/{id}/rename|focus` routes with the engine token it already
knows how to discover; with no engine it exits `3` and says why. No route changed.

The default target session is `CODEDON_TERMINAL_SESSION`. When the environment carries an injected
token, an explicit session id that differs from the injected one is refused with the typed
`terminal_scope` error (exit `4`) — the CLI pins an agent to its own session. `create` mints a new
id, so it stays available; `list`/`status` take no session.

## 4. The environment contract

| variable | daemon session | in-process fallback |
| --- | --- | --- |
| `CODEDON_TERMINAL_SESSION` | the durable `term-<ULID>` | the same |
| `CODEDON_TERMINAL_SOCKET` | the daemon endpoint | **absent** (no daemon control channel) |
| `CODEDON_TERMINAL_TOKEN` | the daemon's per-start token | **absent** |
| `CODEDON_WORKSPACE` | the session's working directory, when the creator knew it | the same |
| `CODEDON_TERMINAL_CLI` | the absolute `codedond` path | the same, when resolvable |

Injection sites (all use `codedon_terminal::control_env::ControlEnv`, so the names and the
redaction rule have one implementation):

- **shell** (`apps/codedon/src-tauri/src/terminal/mod.rs`): `daemon_create` reads the daemon token
  it already authenticated with and merges the daemon environment; `create_in_process` merges the
  session-only environment; `promote` (Relaunch in daemon) inherits the daemon injection through
  the same create path.
- **engine** (`crates/engine/src/http/terminal.rs`): the `POST /v1/terminal/sessions` create and
  `POST …/{id}/split` routes merge the daemon environment, so MCP-created/agent-launched sessions
  get it too. DAP `runInTerminal` sessions are not agent terminals and are unchanged.

`CODEDON_TERMINAL_CLI` is the running binary (`current_exe` for engine-created sessions; the
supervisor's resolved `codedond` path for shell-created sessions), so an agent can run
`$CODEDON_TERMINAL_CLI terminal --help` without `PATH` being right.

### Redaction

- `ControlEnv` has a redacting `Debug`, no `Serialize`, and the token is never returned by a
  command (the UI never receives the environment map at all). The injected `create` reply names the
  variable **names** (`controlEnv`), never values.
- The CLI reads the token into `Zeroizing` storage, uses it only for the daemon connection/child
  environment, and its JSON/human/error output contains no token. `status` reports the endpoint,
  pid, protocol and counts — not the token.
- The fallback journal filters `CODEDON_TERMINAL_TOKEN` out of the bounded environment it persists
  (defence in depth; the fallback has none today) and a test asserts the on-disk `record.json`
  cannot contain a token value.
- Logs are unchanged: the shell's `terminal.backend` line and the engine's `terminal.request_refused`
  log carry facts, never the environment.

## 5. Security model, stated honestly (scoped/least privilege)

The token in `CODEDON_TERMINAL_TOKEN` is terminald's **per-start token**, minted when the daemon
starts and invalidated when it exits. terminald protocol minor 4 (and its vendored daemon) has a
single per-daemon token and one authenticated role: there is **no per-session ACL on the wire**, so
this work does not pretend the token is a capability scoped by the daemon. What it does do:

- the CLI **pins** the target to `CODEDON_TERMINAL_SESSION` whenever the injected token is present
  (`terminal_scope`), so an agent's accidental `terminal close <other-id>` is refused;
- the token is only injected where the session's creator already holds it (the shell/engine), never
  returned by a command, never painted or logged, and never journaled;
- the daemon remains loopback + same-user IPC; the OS user is the real authorization boundary, as
  it was for the old in-app control server. A true per-session ACL would require a terminald
  protocol change (a vendor patch and a provenance update); it is named as the remaining gap in
  §8 rather than claimed here.

## 6. UI / launcher help

- The terminal dock's footer now states the control-env truth for the current backend:
  **`control env: available (token hidden)`** for the daemon, **`control env: session only (no
  daemon control channel)`** for the fallback, `unavailable` otherwise.
- Agent tab buttons and the AGENTS strip rows carry the tooltip
  *"Agent terminal: terminal-control env available (CODEDON_TERMINAL_*; the token is never shown)"*.
- The launcher dialog explains the full variable list and the fallback difference; the Help
  activity's `terminal` topic (`docs/help/terminal.md`) documents the same contract.
- No token value is ever rendered: the notes come from
  `apps/codedon/src/lib/terminal/controlEnv.ts`, whose test asserts none of the strings is
  token-shaped.

## 7. Tests / evidence

| gate | what it proves |
| --- | --- |
| `cargo test -p codedon-terminal` (`control_env` tests) | the daemon/fallback environments, redacted `Debug`, `scrub`, empty-value handling |
| `cargo test -p codedond --lib` (`terminal_cli` tests) | the whole command tree parses, `--command` does not exist, `--argv` stays verbatim, session pinning/`terminal_scope`, typed-error → exit-code mapping, geometry/argv guards, bounded timeout, wait bounds |
| shell tests (`cargo test` in `apps/codedon/src-tauri`, terminal module) | a **real in-process PTY** sees `CODEDON_TERMINAL_SESSION/WORKSPACE/CLI` inside the child shell and the fallback has no token variable; the journal scrubs the token; status/list JSON never carry it |
| shell ignored test | the same environment on a **real `codedon-terminald`** session, and the daemon token never appears in status/list JSON (run with `CODEDON_TERMINALD_BIN`) |
| `crates/engine/tests/terminal_cli.rs` (always-on) | the real `codedond` binary: typed `daemon_unavailable`/`session_required` JSON + exit `3`/`1` with no daemon; no command prints the token |
| `crates/engine/tests/terminal_cli.rs` (`#[ignore]`, `CODEDON_TERMINALD_BIN`) | the **real daemon + CLI journey**: create → list → read → send → wait → transcript → close, JSON and human modes, argv-verbatim creation, and the injected env visible inside the real shell |
| `crates/engine/tests/terminal.rs` (`#[ignore]`, real daemon) | the engine-created session's env inside the real shell and no token in the route JSON |
| `pnpm test` (Vitest) | the UI control-env notes: every variable named, no token-shaped string, daemon vs fallback wording |
| `pnpm fmt:check`, `pnpm lint`, `pnpm typecheck`, `pnpm test`, `pnpm build`, `pnpm licenses:check`, `pnpm third-party:web:check`, `pnpm bindings:check` | the UI gates |
| `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `python tools/check_dag.py`, `python tools/gen_third_party.py --check`, `./tools/check-licence-gate.ps1`, shell fmt/clippy/test | the repository gates |

The ignored real-daemon tests are the same harness the existing `crates/terminal/tests/survive.rs`,
`crates/engine/tests/terminal.rs` and `crates/engine/tests/mcp_terminal.rs` use: build
`vendor/terminald` and set `CODEDON_TERMINALD_BIN`. They are opt-in because CI has no PTY daemon
binary in the workspace build.

### Measured on this host (2026-12-04, Windows 11, pinned 1.99.0 toolchain)

The daemon binary used for the opt-in runs is the vendored debug build
(`vendor/terminald/target/debug/codedon-terminald.exe`).

| command | result |
| --- | --- |
| `cargo test -p codedon-terminal --lib control_env` | 5/5 pass |
| `cargo test -p codedon-terminal` | 60/60 pass (2 survive + 1 throughput ignored) |
| `cargo test -p codedond --lib terminal_cli` | 9/9 pass |
| `cargo test -p codedond --test terminal_cli` | 4/4 pass (the real-daemon test is `#[ignore]`) |
| `CODEDON_TERMINALD_BIN=… cargo test -p codedond --test terminal_cli -- --ignored` | **1/1 pass** — status → create (argv env probe) → wait exit → read → list → live shell create → send → read marker → resize → transcript (stdout + file) → split → close both → engine `rename`/`focus`; every captured stdout/stderr asserted token-free |
| `CODEDON_TERMINALD_BIN=… cargo test -p codedond --test terminal -- --ignored` | **1/1 pass** — the engine-created session sees `ENGINE_ENV_SESSION=<session>` inside the real shell, and the token is absent from the list route |
| shell `cargo test --features custom-protocol,fake-engine,crash-monitor --lib terminal::` | 39/39 pass, including the real in-process PTY env test, the daemon-env merge unit test and the journal-token scrub |
| `cargo fmt --all --check` (root and shell workspaces) | pass |
| `pnpm typecheck`, `pnpm test` (Vitest) | pass; 49 files / 578 tests |
| `pnpm exec playwright test terminal.spec.ts gaps.terminal-durable.spec.ts --workers=2` | 48/48 pass (Chromium + WebKit), including the new footer/launcher control-env assertions |

The remaining repository gates (`cargo clippy --workspace --all-targets --locked -- -D warnings`,
`cargo test --workspace --locked --no-fail-fast`, `cargo deny check`,
`python tools/check_dag.py`, `python tools/gen_third_party.py --check`,
`./tools/check-licence-gate.ps1`, the shell clippy/test pair, `pnpm fmt:check`, `pnpm lint`,
`pnpm typecheck`, `pnpm build`, `pnpm licenses:check`, `pnpm third-party:web:check`, and
`pnpm bindings:check`) are the same gates CI runs. Results on this host for this change:

| gate | result |
| --- | --- |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| shell `cargo clippy --all-targets --features custom-protocol,fake-engine,crash-monitor -- -D warnings` | pass |
| `cargo test --workspace --locked --no-fail-fast` | pass (all packages; 0 failed) |
| shell `cargo test --features …` | 193 pass with `--test-threads=4`; the host's default fully-parallel run hits a **pre-existing** PTY-under-load flake (an existing, untouched in-process PTY test fails with empty output at the same time; `docs/PARITY-GAPS.md`'s 2026-12-03 note records the same host limit) |
| `cargo deny check` | `advisories ok, bans ok, licenses ok, sources ok` |
| `python tools/check_dag.py` | `DAG GATE PASSED` (19 crates) |
| `python tools/gen_third_party.py --check` | `THIRD-PARTY CHECK PASSED` |
| `./tools/check-licence-gate.ps1` | pass (AGPL-3.0-only fixture rejected, exit 4) |
| `pnpm fmt:check`, `pnpm lint`, `pnpm typecheck`, `pnpm build`, `pnpm licenses:check`, `pnpm third-party:web:check` | pass |
| `pnpm bindings:check` | **not ours**: the parallel merge-conflict work left new `GitConflict*` contract types and the generated files stale; this change adds no contract type or binding |

The vendored daemon was not touched, so its separate fmt/clippy/test/deny gate (CI's
`vendor/terminald` job) is unchanged.

## 8. What is honestly left

- **A true per-session ACL** needs a terminald protocol minor (scoped tokens registered per
  session) — a vendored patch series entry plus a provenance update, deliberately not done here.
  Until then the CLI's pinning is a client-side guard and the OS user is the boundary (§5).
- `rename`/`focus` need the engine to be running (they are engine presentation facts); the daemon
  verbs do not.
- The in-process fallback is not daemon-controllable from a shell: it receives no socket/token, and
  the CLI reports `daemon_unavailable` inside it. That is the fallback's documented limit
  (`docs/gaps-terminal-fallback.md` §1), not a new gap.
- The Tauri window was exercised through the existing Playwright/Vitest gates (fake bridge for the
  footer/launcher notes), not a real WebView2/WKWebView manual pass; the real-daemon CLI and
  env-in-shell proofs above run against the real binaries.
