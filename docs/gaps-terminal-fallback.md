# gaps-terminal-fallback — in-process PTY fallback, argv-verbatim launcher, real-toast gate

*2026-12-03, terminal build-gap phase. Scope: app-feature work only (no release/packaging). It closes
the three build gaps recorded in [`gaps-terminal.md`](gaps-terminal.md) §6/§9 (item 4 and item 5)
and the real-toast `[NOT RUN]` item in [`parity/WEBVIEW-A11Y.md`](parity/WEBVIEW-A11Y.md) §1 — the
last one as an **operator gate**, not a claim.*

**The one-line result.** When `codedon-terminald` is unavailable the shell now opens a **real PTY in
its own process** (the vendored `terminald` session: `portable-pty` console + `alacritty_terminal`
grid) instead of refusing to open a terminal, and says exactly what that means
(`backend: in-process`, not durable); the launcher now sends the engine's **verbatim argv** over the
daemon's `exec-argv-v1` path (terminald minor 4) rather than a shell-quoted command line; and the
Windows `notification_show` path has a real operator gate (a Tauri app on the production
notification plugin) with the remaining visual check recorded honestly.

> **Update 2026-12-03 (terminal durability/attention phase — the fallback's honest limits below are
> partly superseded).** See [`gaps-terminal-durable.md`](gaps-terminal-durable.md): fallback sessions
> now persist a **bounded journal** under `<app-data>/terminal/fallback/<session>/` (restart →
> read-only scrollback, Reopen = a fresh session with the recorded argv/cwd/env), have a
> **documented heuristic attention** flag (always labelled `heuristic`, deduped through the existing
> single notification path; `terminal_wait attention` now reports it), support multi-subscriber
> fan-out with a **last-subscriber close**, and offer one-click **Relaunch in daemon** when a daemon
> becomes available. The "not multi-client" and "no attention heuristic" limits in §1 are therefore
> obsolete; "not durable" is now a narrower statement (a fallback session still ends with the app,
> but its output survives as read-only history). The §5/§6 numbers below stay as the record of that
> phase.

---

## 1. In-process PTY fallback (real PTY, honest limits)

### What was wrong

`gaps-terminal.md` §6 chose "no in-process PTY" and shipped the exact reason + one-click
**Start terminal daemon**. That is an honest *failure*, but it is still a failure: with no daemon
executable anywhere the panel could never run a shell, even though the app has a perfectly good PTY
stack available in-process. The task's build gap is that a user without the daemon gets no terminal
at all.

### What ships

`apps/codedon/src-tauri/src/terminal/in_process.rs` owns a real fallback backend built on
`codedon_terminald::session::PtySession` — the **same** implementation the daemon uses for spawning,
UTF-8 framing, the authoritative `alacritty_terminal` grid, resize and child kill. There is no
second ad-hoc PTY loop:

| Concern | How it works |
| --- | --- |
| spawn | `PtySession::spawn` with the request built from `session_id`, `cols/rows`, `cwd`, `command` **or** the verbatim `argv`, `env`, workspace tag. A program sees a real TTY (ConPTY on Windows, a Unix PTY elsewhere). |
| byte path | the vendored session's single output thread fans out to each attached pane pump; the pump applies the shell's existing watermark rule (`seq > snapshotWatermark`), `Coalescer` (16–64 KiB, 4 ms quiet flush, bounded gap) and raw `InvokeResponseBody` Channel — the **same** path daemon frames take. |
| reattach (same app run) | subscribe first, then take the vendored emulator's snapshot (rehydrate → grid → frame restore) as the seed; later data at/below the watermark is dropped, so nothing is printed twice. |
| input / resize / kill | the pane's session `write_raw` / `resize` / `kill` (the child's real process group on Unix, the job/handle kill on Windows). |
| exit | the vendored session's `StreamEvent::Exit` becomes `{type:"exit", payload:{code}}` on the pane's JSON event Channel, exactly like the daemon's. |
| transcript | the vendored session's bounded 1 MiB recording; the header names `producer: the in-process PTY fallback`, never `codedon-terminald`. |
| list / wait | `terminal_list` merges fallback rows; `terminal_wait` reports `exit`/`idle` from the fallback and returns `satisfied:false` with `in_process_fallback_has_no_prompt_heuristic` for `attention` instead of guessing. |
| sessions bound | 32 live sessions; the oldest **exited** session is pruned first, and a 33rd live session is an honest refusal. |

**Only new sessions fall back.** A live daemon session, its control connection and its pane are
never migrated or killed. The fallback is entered when (a) boot cannot resolve a
`codedon-terminald` executable, (b) a resolved daemon fails startup, or (c) a daemon that was in use
dies **before a new session is created**. In case (c) the existing daemon panes keep their closed
stream event; new sessions use the fallback and the diagnostics line changes to `in-process`.

**One-click daemon start still exists and now preserves the fallback.** `terminal_start_daemon`
re-runs the same bounded resolver/staged spawn. If it succeeds, the status becomes `daemon` (mixed
line: `· N in-process fallback session(s) (not durable)`) and **the live fallback panes keep
running**; only new sessions use the daemon. If it fails, the exact new `fallback_reason` is shown.
Press **Start terminal daemon** from the fallback banner.

### Diagnostics (honest, never a fake daemon)

`terminal_backend` returns `backend: "in-process"` with:

```
terminal backend: in-process fallback (<exact reason>); a real PTY in the shell process, but the
sessions are not durable and end with the app · N in-process session(s)
```

plus `fallbackReason` and `inProcessSessions`. There is no `executable`, no pid, no protocol version
and no feature list — a fallback is not a daemon and does not claim daemon facts. The dock shows a
`role="status"` panel with the line, the sentence that these sessions are **not durable**, and the
Start-daemon action.

### Honest limits (recorded, not hidden)

1. **Not durable.** Closing the app ends the PTYs. A persisted layout replayed after a restart shows
   the normal "the processes are gone" path; it never claims a reattach.
2. **Not multi-client.** The daemon's handover, snapshot/incantation registry and secure-channel
   multi-client model are not reproduced. One app process owns these sessions.
3. **`attention` is unavailable** in the fallback (the daemon's prompt heuristic is daemon-side).
4. **No `runInTerminal` handover, no operator CLI, no daemon transcript/death record** — those are
   daemon features by definition.
5. **Fallback shell/command resolution** is `PtySession`'s (the daemon's own) resolver, so a plain
   shell behaves the same on both backends, but the fallback's environment is the shell's
   environment at spawn time.

### Proof

Shell unit tests (`cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml --lib terminal::`):

- `an_argv_is_exec_d_verbatim_and_its_output_reaches_a_subscriber` — real PTY, argv verbatim
  (`cmd /D /C echo …` / `/bin/sh -c printf …`), output through a subscriber, exit 0.
- `input_reaches_the_pty_and_resize_changes_the_geometry` — interactive shell, typed bytes echoed
  back, `resize(100, 40)` then the session's real PTY size is `(100, 40)`, kill ends it.
- `cwd_and_env_are_preserved_into_the_child` — a unique temp cwd is the child's cwd and an
  `env` map entry reaches the child's environment.
- `exit_status_and_transcript_are_reported` — `exit 7` reports the real code in the event and the
  transcript; the transcript's command line names the argv.
- `kill_ends_a_live_session_and_a_snapshot_seeds_a_reattach` — live child kill; the vendored
  emulator snapshot carries the output for a reattach seed.
- `the_manager_streams_an_in_process_pty_to_the_raw_sink_and_reports_exit` — the **manager** path
  with no daemon: create-or-attach returns a new fallback session, the pane pump coalesces its
  output onto a `RawByteSink`, the JSON event channel reports `exit`, `terminal_list` shows the
  exited row, and `terminal_backend` reports `backend: in-process` with the session count.
- status-line tests for `in-process`, the mixed daemon line, and the transcript producer naming.

Playwright (`e2e/terminal.spec.ts`, Chromium + WebKit) covers the in-process state end-to-end:
the fallback banner's exact wording, a shell still opens and streams output through the same raw
Channel, and one-click daemon start records `terminal_start_daemon` and flips the line to `daemon`
(all under the bridge's `terminal.backend: "in-process"` fixture).

---

## 2. Argv-verbatim launcher (`exec-argv-v1`, terminald minor 4)

### What was wrong

`gaps-terminal.md` §9 item 5: the launcher displayed the engine's exact argv but then sent it as a
**shell-quoted command line** through `terminal_attach(command)` (the step-9 shell shape). A value
with quotes/backslashes reached the daemon re-parsed; "exact argv" was only true on screen.

### What ships

- `terminal_attach` gained `argv: Option<Vec<String>>` (and `env: Option<HashMap<String,String>>`),
  passed straight into `CreateRequest.argv` → the daemon's protocol-minor-4 `exec-argv-v1` path:
  **no shell, no splitting, no quoting**. The older `command` form remains for the platform-shell
  row; the two are mutually exclusive (the daemon refuses the pair and the fallback refuses it too).
- The launcher's agent/TUI/recent/custom-argv rows carry their argv into the tab and the pane sends
  it verbatim. The UI renders the engine's exact argv on the row (`argvLine`, quoting only for
  display) and exposes the raw array in the element's title/accessible name, so the displayed value
  is auditable against the request.
- `cwd`, `env` and the workspace tag travel on the same attach request (`env` is preserved into the
  child; the daemon applies it, the fallback applies it to `CommandBuilder`).
- The persisted layout record gained an optional `argv: string[]` (bounded: ≤64 values, ≤4096
  chars each). Recent rows and Relaunch reuse the verbatim array instead of re-splitting a command
  string; an old record without `argv` keeps working via the command fallback.
- An older daemon (negotiated minor < 4) gets the existing typed
  `unsupported_in_protocol_minor: feature=exec-argv-v1 requires minor 4, negotiated N` refusal; no
  silent shell fallback.

### Proof

- Playwright: the launcher sends `terminal_attach` with the **exact array** (asserted from the
  bridge's recorded call body — including the wired `--mcp-config <abs>` values and a value with a
  space), while the old shell-quoted `command` argument is `null`.
- Vitest: `parseArgvLine` / `argvLine` round-trip, layout `argv` capture/parse bounds, and the
  recent-row argv source.
- Shell: the fallback spawn test above asserts argv-verbatim execution; the attach command's
  register/allowlist/bindings drift gate is re-exported (the added arguments appear in
  `commands.json`).

---

## 3. Real Windows toast: the operator gate

### What was wrong

`parity/WEBVIEW-A11Y.md` §1 and `gaps-terminal.md` §9 item 1: Playwright proves the dock calls
`notification_show` once per deduped raise, but a browser has no OS notification platform, so a
**real** toast was never exercised.

### What ships

1. `commands/app.rs` factors the notification call into
   `show_notification<R: Runtime>(&AppHandle<R>, &NotificationRequest) -> bool`; the command is the
   same function with the production `Wry` handle.
2. `apps/codedon/src-tauri/tests/notifications.rs` (`#[ignore]`d, Windows-only) builds a **real
   Tauri app on the `MockRuntime` with the production `tauri-plugin-notification`**, calls that
   function with a real `AppHandle`, and asserts the notification platform accepted it. This is
   the exact wiring the shell ships, without WDIO.
3. `tools/verify-windows-toast.ps1` is the exact runner. It prints
   `HKCU\…\PushNotifications\ToastEnabled` (so the operator knows whether a toast can render at
   all), runs the gate with `--ignored --nocapture`, and fails if the platform refused the request.

### Honest limits

- On Windows `tauri-plugin-notification` queues the toast on a background task and returns `Ok`
  immediately; `true` means **accepted by the notification platform**, not **rendered**. The plugin
  docs also note that an unpackaged/dev build shows the `powershell` identity.
- On **this host** `ToastEnabled = 0` (notifications disabled for the user session); a rendered
  toast cannot be observed here. The gate is therefore recorded as `[OPERATOR]` with the exact
  runner, not as a passed visual check — no fake.
- The photograph/visual half stays `[NOT RUN]` until an operator runs
  `pwsh tools/verify-windows-toast.ps1` on a host with `ToastEnabled = 1` and Focus Assist off and
  sees the toast titled **codedon notification gate**.

---

## 4. Gates run

Command results from this host (Windows 11, Rust 1.99.0, Node 26.13, Playwright Chromium + WebKit).
The concurrent LSP/computer-use phase was editing the same tree while these ran; results name the
files that belong to that phase rather than hiding them.

```text
# Rust shell (in-process fallback, status lines, transcript producer, argv attach args)
cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml --lib terminal::   PASS 11/11
cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml -- --test-threads=1
                                                                                PASS
                                                                                (132 lib + 4 bindings
                                                                                + 3 event_view; the
                                                                                notification gate stays
                                                                                ignored. NOTE: the
                                                                                bindings test file's
                                                                                `export_commands_registry`
                                                                                and drift check race when
                                                                                run in parallel — a
                                                                                pre-existing test design
                                                                                issue, widened by the
                                                                                registry change; it passes
                                                                                serially and the committed
                                                                                registry is current)
cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml --test bindings    PASS 4/4
cargo fmt --manifest-path apps/codedon/src-tauri/Cargo.toml -- --check          PASS
cargo clippy --manifest-path apps/codedon/src-tauri/Cargo.toml --all-targets -D warnings
                                                                                PASS
# The notification operator gate, run explicitly with --ignored
cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml --test notifications -- --ignored
                                                                                PASS 1/1
# workspace
cargo test -p codedon-terminal --lib                                            PASS
cargo test --workspace                                                          see §6
cargo deny check                                                                PASS
python tools/check_dag.py                                                       PASS (19 crates)
python tools/gen_third_party.py --check                                         FAIL — stale from the
                                                                                concurrent dependency
                                                                                additions (objc2 etc.), not
                                                                                this phase (no new crate)
cargo fmt --all -- --check                                                      FAIL only on concurrent
                                                                                crates/engine/tests/index_lsp.rs
cargo clippy --workspace --all-targets -- -D warnings                           FAIL only on concurrent
                                                                                crates/lsp/src/bin/codedon-fake-lsp.rs
                                                                                (clippy::unnecessary_map_or)

# UI
pnpm typecheck                                                                  PASS (3 tsc projects)
pnpm lint                                                                       PASS
pnpm test                                                                       PASS 459/459 (41 files)
                                                                                at this phase's tree; in the
                                                                                final integrated tree one
                                                                                test fails on the concurrent
                                                                                LSP command fixture (its
                                                                                `commandClient.test.ts`
                                                                                argument map lacks the three
                                                                                new LSP commands that the
                                                                                shared `commands.json` now
                                                                                carries) — recorded rather
                                                                                than masked
pnpm exec playwright test e2e/terminal.spec.ts                                  PASS 30/30
                                                                                (15 tests × Chromium+WebKit, axe 0)
pnpm exec playwright test e2e/terminal.captures.spec.ts --project=chromium      PASS 7/7 (7 PNGs refreshed)
pnpm exec playwright test e2e/b8.8.agents.spec.ts                               PASS 12/12
pnpm fmt:check                                                                  PASS
pnpm licenses:check                                                             PASS
pnpm third-party:web:check                                                      PASS
```

The operator notification gate was also invoked directly and reported
`notification_show accepted the request: the Windows notification platform was called` (see §3).

---

## 5. File map

Shell / PTY:

- `apps/codedon/src-tauri/src/terminal/in_process.rs` — the fallback backend (vendored `PtySession`
  wrapper, fan-out, snapshots, transcript, wait, unit tests).
- `apps/codedon/src-tauri/src/terminal/mod.rs` — status (`in-process`, `fallbackReason`,
  `inProcessSessions`), fallback/daemon routing, pane kinds, both pumps, transcript producer,
  one-click daemon retry that preserves fallback panes, `drop` kills fallback PTYs.
- `apps/codedon/src-tauri/src/commands/terminal.rs` — `argv`/`env` attach arguments, manager
  methods, producer-named transcript.
- `apps/codedon/src-tauri/src/commands/app.rs` — factored `show_notification`.
- `apps/codedon/src-tauri/Cargo.toml` — direct `codedon-terminald` path dependency (same package the
  terminal client already links; no new third-party crate) and the test-only Tauri feature.
- `apps/codedon/src-tauri/tests/notifications.rs` — the real notification operator gate.
- `tools/verify-windows-toast.ps1` — exact runner + host capability check.

UI / e2e:

- `apps/codedon/src/lib/api/transport.ts` — `TerminalBackend` fallback fields, attach `argv`/`env`.
- `apps/codedon/src/lib/terminal/{layout.ts,session.ts}` — persisted `argv`, recent-row argv.
- `apps/codedon/src/components/terminal/{TerminalDock.tsx,TerminalPane.tsx}` — launcher argv,
  fallback banner, exact-argv display, restore argv.
- `apps/codedon/e2e/{bridge.ts,terminal.spec.ts}` — argv capture, in-process fixture, new asserts.

Docs: this file, `docs/gaps-terminal.md` (superseded notes), `docs/PARITY-GAPS.md`,
`docs/parity/WEBVIEW-A11Y.md`, `THIRD_PARTY.md` unchanged (no new package).

---

## 6. Results and remaining gaps

1. **In-process fallback — implemented and tested.** Shell `terminal::` unit tests 11/11 (argv
   verbatim, typed input + resize (100×40 observed on the real PTY), cwd+env preservation, exit 7,
   kill, snapshot reattach seed, the manager-level pump + exit event + list, status lines,
   producer-named transcript), Playwright 30/30 across Chromium + WebKit (fallback banner, streamed
   output through the raw Channel, one-click daemon start), Vitest, typecheck/lint, `cargo deny`,
   DAG and the UI gates pass. **Honest remainder:** sessions are not durable, are not multi-client,
   have no `attention` heuristic and no cross-restart reattach; all stated in the fallback banner
   and §1.
2. **Argv-verbatim launcher — implemented and tested.** `terminal_attach` carries `argv` + `env`;
   the bridge-recorded request body is asserted to be the exact array (including
   `--mcp-config <abs>` and a value with a space) with `command: null`; the fallback spawn test
   executes an argv verbatim; the layout record preserves the array. An old daemon (< minor 4)
   refuses with the typed `unsupported_in_protocol_minor` error; it never silently shell-quotes.
3. **Real Windows toast — `[OPERATOR]` with the exact runner.** `tests/notifications.rs` drives the
   production `tauri-plugin-notification` wiring on a real `AppHandle` and **passed** on this host
   (`notification_show accepted the request: the Windows notification platform was called`), but the
   host has `ToastEnabled = 0`, so a rendered toast cannot be observed here. `pwsh
   tools/verify-windows-toast.ps1` is the runner; a visual confirmation on a host with notifications
   enabled replaces this item, not before.
4. **Concurrent-tree gate notes.** `cargo fmt --all --check`, workspace clippy, the generated
   `THIRD_PARTY.md` check and one Vitest case (`commandClient.test.ts`'s LSP command argument map)
   currently fail only on files owned by the concurrent LSP/computer-use phase
   (`crates/engine/tests/index_lsp.rs`, `crates/lsp/src/bin/codedon-fake-lsp.rs`, its new
   dependencies, and its three new shell commands that the shared `commands.json` now carries after
   `bindings:export`). This phase adds no third-party package (the PTY stack was already in the
   shipped graph through `codedon-terminald`), so those failures are integration hand-offs for the
   lead, recorded rather than masked. The committed `commands.json` was regenerated by
   `bindings:export` and therefore also contains the concurrent phase's three LSP commands; the
   `terminal_attach` `argv`/`env` arguments are the only entries this phase added.
5. Real-webview WDIO, real screen-reader pass and real npm network install remain the other
   intentionally `[NOT RUN]` gates recorded in `parity/WEBVIEW-A11Y.md` / `gaps-terminal.md`.
