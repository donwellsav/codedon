# gaps-terminal-durable — fallback journal, heuristic attention, Promote

*2026-12-03, terminal durability/attention phase. Scope: app features only (no release/packaging).
It closes the honest limits recorded for the in-process fallback in
[`gaps-terminal-fallback.md`](gaps-terminal-fallback.md) §1/§6: a fallback session's output was lost
when the app exited, the fallback had no `attention` rule, a live fallback could not be moved to the
daemon without losing its launch, and "one app process" was the whole multi-client story.*

**The one-line result.** Every in-process PTY session now persists a **bounded, fsync-bounded
transcript journal plus a lifecycle record** under `<app-data>/terminal/fallback/<session>/`; after a
restart the dock offers that output as **read-only scrollback with "the process is gone" honesty**
(Reopen starts a fresh session with the recorded argv/cwd/env — never a fake reattach); a
**documented, labelled heuristic** marks blocked prompts / OSC notifications / BEL / non-zero exits
as `needs you (heuristic)` in tabs and the inbox; when `codedon-terminald` becomes available a
one-click **Relaunch in daemon** creates a new argv session and ends the fallback only after the
daemon confirms it; and a fallback session fans every chunk out to every attached subscriber, closing
only when the **last** subscriber detaches or on an explicit kill.

---

## 1. Durable fallback journal

### Where it lives

```text
<app-data>/terminal/fallback/<session-id>/
    record.json     lifecycle record: argv/cwd/env, pid, geometry, state, exit code, successor
    journal.log     the bounded raw PTY output (the journal proper)
```

`<app-data>` is the shell's mutable root (`AppPaths::root`): `%LOCALAPPDATA%\dev.codedon.desktop` on
Windows, `~/Library/Application Support/dev.codedon.desktop` on macOS, the XDG data directory
elsewhere. The exact root is returned by `terminal_fallback_state.journalRoot` — nothing is a hidden
guess.

### The policy (bounded, and reported in diagnostics)

| Bound | Value | Where it is reported |
| --- | --- | --- |
| journal transcript | **last 1 MiB** of raw PTY bytes; the head is dropped and `journalTruncated: true` (never a complete-recording claim) | `journalBytes`, `journalTruncated`, restore `note` |
| fsync | every chunk is written through to the OS (an app restart keeps it); `sync_data` at most once per **250 ms** plus once at finalize, so only an OS/power loss can lose the newest ≤ 250 ms | `fsyncIntervalMs` |
| lifecycle record | rewritten atomically (same-directory temp + `rename`) on spawn / exit / close / kill / promote / app-exit; carries the writing `appInstance` | `record.json` |
| retention | at most **64** session directories; the oldest ended journals are pruned when a new one is created; a live session is the last to go | `journalLimit` |
| read-back | sanitized plain text: ANSI/OSC/BEL/control sequences stripped, `\r\n` normalized; it is text, **not** a VT replay | restore `note` + `textTruncated` |

Journaling is **best-effort**: if the directory cannot be created the terminal still works, the
failure is reported as `terminal_fallback_state.journalError`, and no session pretends to be
journaled. The launch environment is persisted in `record.json` because Reopen must preserve it
(bounded to 64 entries × 4 KiB); it is a local file under the same app-data protection as the rest of
the mutable root.

### Save/restore lifecycle in the shell

`apps/codedon/src-tauri/src/terminal/fallback_journal.rs` owns the files and the bounds;
`in_process.rs` opens a journal **before** the PTY starts (so early output is not lost), fills in the
incarnation/pid/command line after a successful spawn, and finalizes it on the real exit, an explicit
kill (`killed`), a last-subscriber detach (`closed`), a promotion (`promoted`, with
`successorSessionId`), or the app's own drop (`app-exit`). A **crash** leaves the last written
`running` record; the next launch reports that journal as `processGone: true` — the process is gone,
and the file never claims otherwise.

### Restore: read-only scrollback, Reopen = a fresh session

On restart `terminal_fallback_state` returns the previous run's journals in `restorable` with
`processGone: true` and `readOnly: true`. The dock offers them (`Fallback journals` dialog; also a
`Fallback history (N)` toolbar button):

* **Scrollback** calls `terminal_fallback_restore`, which returns the sanitized text + the launch
  facts and the honest note *"The process that wrote this journal is gone … read-only scrollback …
  not a live terminal and not a reattach."* The tab is a read-only `<pre>` with a `process is gone`
  banner, no attach, no input and no resize; a live fallback session is explicitly **refused** by the
  command (its pane is the live terminal).
* **Reopen** starts a **fresh** session with the recorded argv (or the legacy shell `command`), cwd
  and env — exactly the launch the journal preserved. The fresh PTY gets a new id and a new
  incarnation; nothing resumes the old process.

The old webview layout (`codedon:terminal-layout/v1`) is unchanged; read-only journal tabs are never
written back into it.

---

## 2. Attention detection: a documented heuristic, always labelled

The daemon derives attention from its own prompt/declared-status model. The fallback has no daemon,
so `apps/codedon/src-tauri/src/terminal/attention.rs` ships an explicitly versioned heuristic
(`codedon-fallback-attention/1`) with three honesty properties:

1. every fact carries `heuristic: "codedon-fallback-attention/1"` and `certainty: "heuristic"`;
2. the UI paints `needs you (heuristic)` (tab strip, side list, inbox row, notification body) and
   never calls it `declared`;
3. a fact can raise a **live/starting/waiting** tab to attention; it never overrides the certain
   `exited`/`done` status of a process that ended.

### The rule (quiet-gated, bounded)

Only evaluated after the output has been quiet for **400 ms** (`attentionQuietMs`), over the last
4 KiB of decoded output:

| Reason | Shape |
| --- | --- |
| `osc-notification` | an OSC 9 / OSC 777 / OSC 99 notification introducer (`ESC ] 9 ; …`, …) |
| `bell` | a raw `BEL` (`0x07`) that is not terminating one of those OSC sequences |
| `blocked-prompt` | the last non-empty line (ANSI stripped, trimmed, ≤ 200 chars) ends in a confirmation token (`(y/n)`, `[y/n]`, `[Y/n]`, `(yes/no)`, `[yes/no]`, `yes/no`) or contains `press any key` / `press enter to continue` / a trailing `password:` / `passphrase:` / `passcode:` |
| `question` | the last non-empty line is a short (≤ 200 chars) line ending in `?` |
| `nonzero-exit` | the child exited with a code other than 0 (the tab/exited row keeps the certain `exited` status; the fallback history reports this heuristic reason) |

Typing into the session clears the flag (a human acted); a later quiet window with no match clears it
again (the program moved on). A busy stream never evaluates, so a long build log cannot latch a
status word mid-flight. `terminal_wait --for attention` on a fallback session now waits for this
heuristic and reports its stable name in the reason
(`codedon-fallback-attention/1:blocked-prompt`), replacing the old honest refusal.

### Dedup with the existing unfocused notice

There is still exactly **one** notification mechanism: `unfocusedNotice` in
`apps/codedon/src/lib/terminal/session.ts`, keyed `${tabId}:${status}`. A heuristic attention tab
raises the same single notice (line `Claude Code: needs you (heuristic)`), so a 4 s status poll cannot
produce a toast storm and there is no second toast path to double-notify from. Shell tabs stay quiet
as before; the inbox shows the heuristic row with `· heuristic` provenance.

---

## 3. Promote / Relaunch in the daemon

`terminal_fallback_promote(sessionId)` (Rust `TerminalManager::promote`) is one click, honest in its
ordering:

1. it requires a live in-process fallback session and a reachable daemon (`DaemonUnavailable` with
   *"the fallback session is still running"* otherwise);
2. it creates a **new** daemon session (`TermSessionId::mint`, same geometry, argv/cwd/env/workspace)
   and asks the daemon to list it as live;
3. only after that confirmation does it finalize the journal as `promoted` (naming the successor) and
   kill the fallback PTY, waiting up to 3 s for the exit;
4. failures at each stage say exactly what happened and leave the fallback running; the one partial
   case (daemon session created, fallback did not end) is reported as an error naming both sessions.

The dock shows the mixed banner (`backend: daemon` + live fallback sessions) with one
`Relaunch in daemon` button per session. The new session is a fresh argv session — **not** a reattach
of the fallback — and the UI opens a tab for the returned id, then removes the old fallback tab.

---

## 4. Multi-client safety

`InProcessSession`'s `Broadcaster` fans every event out to every subscriber (each pane owns its own
`Receiver`); each event is delivered exactly once per subscriber, so two panes on one fallback PTY
receive the same output and neither sees a chunk twice. The manager now keeps a **list** of panes per
session (`HashMap<String, Vec<Arc<PaneAttachment>>>`) instead of one:

* `detach` pops exactly one attachment; the session is untouched while any subscriber remains;
* detaching the **last** subscriber closes the session (`mark_final_state("closed")`, kill, journal
  finalized `closed`) — an in-process PTY never leaks because a pane was unmounted;
* an explicit `kill` closes the session regardless of subscriber count, and every pump still receives
  the real exit event once.

Honest limit (unchanged by design): a daemon session survives having no subscriber; a fallback
session is owned by this process, so hiding the dock (which detaches) closes its last subscriber. Its
journal keeps the output, and the fallback history offers read-only scrollback / Reopen — the honest
fallback lifecycle, never a daemon claim.

---

## 5. Contracts

No `/v1` engine contract revision changed (no route, type or golden touched; still revision 31). The
shell's typed command allowlist gained three commands (and therefore the generated
`commands.json` / `capabilities/main.json` were regenerated):

* `terminal_fallback_state` — no arguments, returns the fallback facts;
* `terminal_fallback_restore { sessionId }` — read-only scrollback;
* `terminal_fallback_promote { sessionId }` — relaunch in the daemon.

The webview still holds no token and no daemon request; bytes still only travel on the attach
Channel; the new commands return bounded JSON facts.

---

## 6. Tests and gates

*Rust shell (`apps/codedon/src-tauri`):*

- `terminal::attention` unit tests — confirmation prompts, OSC/BEL, short-question vs long-line
  rejection, quiet gate (mid-stream never latches), input clear, non-zero exit fact, bounded tail,
  ANSI-stripped matching.
- `terminal::fallback_journal` unit tests — restart survival + read-only restore with launch facts,
  a crashed instance's `running` record reported as gone, tail bound + `truncated`, bounded fsync
  (`syncs ≤ interval… + finalize`), retention, final state/successor, persisted heuristic attention,
  path-escape refusal.
- `terminal::in_process` unit tests — every existing real-PTY test still passes (argv verbatim,
  input/resize, cwd+env, exit 7, kill, snapshot), plus multi-subscriber fan-out (once per subscriber)
  and the journal record + heuristic flag + input clear.
- `terminal::` manager tests — raw-sink stream + exit, journal survives a restart and restores
  read-only (and Reopen is a fresh incarnation), heuristic attention in `terminal_fallback_state` and
  in `terminal_wait attention`, Promote without a daemon fails honestly and keeps the fallback
  running, an **opt-in real-daemon Promote** journey (the vendored `codedon-terminald` debug build was
  present on this host, so it ran: new daemon session confirmed with the same argv/cwd/env, fallback
  confirmed ended, journal `promoted` + `successorSessionId`), two panes fan out and only the last
  detach closes (journal `closed`, exit once per subscriber), an unusable journal root is reported but
  never breaks the terminal.

*Playwright (`apps/codedon/e2e/gaps.terminal-durable.spec.ts`, Chromium + WebKit):*

- the journal offer, read-only scrollback ("the process is gone", no `terminal_attach`), and Reopen
  attaching with the recorded argv/cwd/env;
- a heuristic attention flag in the tab (`needs you (heuristic)`), the inbox (`needs you ·
  heuristic`) and exactly one deduped `notification_show`;
- Relaunch in the daemon: the mixed banner, `terminal_fallback_promote`, the new id attached with
  the preserved argv/cwd/env, the announced promotion line;
- a refused promote says *"The fallback session was left running"*, keeps the row, and attaches
  nothing.

*Vitest (`src/lib/terminal/__tests__/fallback.test.ts`):* the labelled heuristic, the never-override
rule, dedupe key, read-only restore rows, state words, policy line, Reopen launch preservation.

Gate results from this host (Rust 1.99.0, Node 26.13, Playwright Chromium + WebKit) are recorded in
§7.

---

## 7. Gates run

Command results from this host (Windows 11, Rust 1.99.0, Node 26.13, pnpm 12.9.1, Playwright
Chromium + WebKit). The shell and the UI are separate cargo/pnpm scopes, so both are reported (the
repo's documented pattern). Another agent was editing the workspace crates (`crates/core`,
`crates/engine`) concurrently; the workspace-wide gates are reported with that caveat rather than
hiding it.

```text
# Shell (the feature's crate)
cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml --lib terminal::
                                                     PASS (36/36, serial)
cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml -- --test-threads=1
                                                     PASS (190 lib incl. the opt-in real-daemon
                                                     Promote test + 4 bindings + 3 event_view +
                                                     3 dap_install_http)
cargo fmt --manifest-path apps/codedon/src-tauri/Cargo.toml -- --check
                                                     PASS
cargo clippy --manifest-path apps/codedon/src-tauri/Cargo.toml --all-targets -- -D warnings
                                                     PASS
# Workspace
cargo fmt --all -- --check                            PASS
python tools/check_dag.py --cargo <toolchain>/cargo.exe
                                                     PASS (19 crates)
python tools/gen_third_party.py --check --cargo <toolchain>/cargo.exe
                                                     PASS
cargo deny check                                     PASS (advisories/bans/licenses/sources)
cargo clippy --workspace --all-targets -- -D warnings PASS
# Workspace test (blocked by host memory, see §9.7)
cargo test --workspace                                NOT COMPLETED (first run: paging file is too
                                                     small while a concurrent phase compiled; -j1
                                                     retry cancelled after ~50 min)
# UI
pnpm typecheck                                       PASS (3 tsc projects)
pnpm lint                                            PASS
pnpm test                                            PASS (544/544, 47 files)
pnpm fmt:check                                       PASS
pnpm licenses:check                                  PASS
pnpm third-party:web:check                           PASS
pnpm exec playwright test e2e/gaps.terminal-durable.spec.ts
                                                     PASS (8/8: 4 tests × Chromium + WebKit, axe 0)
pnpm exec playwright test e2e/terminal.spec.ts e2e/terminal.captures.spec.ts
                                                     PASS (36 passed, 1 known WebKit flake that
                                                     passed on retry, 7 skipped; captures unchanged:
                                                     no `docs/evidence/b8.2` PNG changed)
```

---

## 8. File map

Shell / journal:

- `apps/codedon/src-tauri/src/terminal/fallback_journal.rs` — the journal files, bounds, retention,
  read-only read-back, lifecycle record.
- `apps/codedon/src-tauri/src/terminal/attention.rs` — the documented heuristic + facts.
- `apps/codedon/src-tauri/src/terminal/in_process.rs` — journal/attention wiring, launch facts,
  multi-subscriber broadcaster, promote journal finalization.
- `apps/codedon/src-tauri/src/terminal/mod.rs` — panes-as-subscribers, last-detach close, promote
  ordering, `fallback_state`, `restore_journal`, attention in `terminal_wait`, app-exit finalize.
- `apps/codedon/src-tauri/src/commands/terminal.rs` — the three commands.
- `apps/codedon/src-tauri/src/commands/mod.rs`, `src/commands/allowlist.rs`,
  `capabilities/main.json`, `tests/bindings.rs`, `src/lib/api/generated/commands.json` — the command
  registry and its drift gate.
- `apps/codedon/src-tauri/src/app.rs` — the journal root (`<app-data>/terminal`).

UI / e2e:

- `apps/codedon/src/lib/api/transport.ts` — the three typed commands and their payloads.
- `apps/codedon/src/lib/terminal/fallback.ts` — the pure model seam (labels, restore rows, policy,
  Reopen launch).
- `apps/codedon/src/lib/terminal/session.ts` — `heuristic` status source, `statusWordWithSource`,
  the labelled unfocused notice, side-row provenance.
- `apps/codedon/src/components/terminal/FallbackScrollback.tsx` — the read-only journal pane.
- `apps/codedon/src/components/terminal/TerminalDock.tsx` — fallback-state poll, attention merge,
  journal offer/Reopen, mixed banner + Relaunch, journal policy line.
- `apps/codedon/e2e/{bridge.ts,gaps.terminal-durable.spec.ts}` — the fallback fixtures + the new
  browser tests.

Docs: this file, [`PARITY-GAPS.md`](PARITY-GAPS.md), [`help/terminal.md`](help/terminal.md), and the
superseded-limits note in [`gaps-terminal-fallback.md`](gaps-terminal-fallback.md).

---

## 9. Results and remaining gaps

1. **Durable fallback journal — implemented and tested.** Bounded transcript + atomic lifecycle
   record, bounded fsync, retention, restart read-only restore, Reopen from the recorded launch, and
   an honest journal-error state.
2. **Attention heuristic — implemented and tested.** Quiet-gated, bounded, documented, labelled
   `heuristic` everywhere (tab/side list/inbox/notification), deduped through the existing single
   notification path; `terminal_wait attention` now works on the fallback and names the heuristic.
3. **Promote/Relaunch — implemented and tested.** The failure paths are Rust-tested; the **success**
   path is both Rust-tested against a real vendored daemon (opt-in test, ran on this host because
   `vendor/terminald/target/debug/codedon-terminald.exe` exists) and Playwright-tested through the
   shell's command layer. The real-daemon test spawns its own daemon under a temp data directory and
   kills it (and the new session) afterwards.
4. **Multi-client — implemented and tested.** Fan-out once per subscriber; close only on the last
   detach or an explicit kill; no double output.
5. **Remaining honest limits.** The fallback still has no cross-process reattach (by definition);
   the journal is a transcript, not a full VT frame replay (restore is sanitized text); a heuristic
   can be wrong by design and is labelled as such; the dock's last-subscriber detach means hiding
   the terminal panel closes in-process sessions (daemon sessions persist) — stated in the UI and
   here.
6. **`[NOT RUN]`/`[OPERATOR]`:** a real-webview WDIO run, a real screen-reader pass and a
   photographed real Windows toast remain the same operator gates as before; none is claimed here.
7. **Workspace-wide `cargo test` record.** The workspace suite was attempted twice on this host and
   did not complete: the first parallel run failed with
   `found invalid metadata files for crate 'codedond' … paging file is too small (os error 1455)`
   (host memory pressure while a concurrent phase compiled the same workspace), and the `-j1` retry
   was still running after ~50 minutes when it was cancelled so the shell crate could be
   re-verified after the final edits. This is an environment/resource limit, not a test failure of
   the changed crates: the shell crate's full suite
   (`190 lib + 4 bindings + 3 event_view + 3 dap_install_http`), `codedon-terminal`'s 55 tests,
   `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all`, `cargo deny check`,
   the DAG gate, the THIRD_PARTY check and every UI/browser gate passed. The retry's result is
   recorded with the phase hand-off.
