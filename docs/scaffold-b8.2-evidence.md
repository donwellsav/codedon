# Scaffold B8.2 evidence — terminal in the app: engine control routes, the dock panel, the seven `ide-terminal-*` surfaces

*Evidence record for parity phase **B8.2** (`docs/PARITY-GAPS.md` §8). Governing documents:
[`PARITY-GAPS.md`](PARITY-GAPS.md) B8.2, the old product's `docs/terminal-control.md`,
`docs/terminald.md` §8, `docs/gpui.md` "Terminal panel", and
[`scaffold-step9-evidence.md`](scaffold-step9-evidence.md) (the daemon/crate this phase integrates).
Commands were run on this machine (Windows 11, Rust 1.99.0, Node 26.13.0, pnpm 12.9.1, Chromium +
WebKit Playwright) on 2026-12-02 from commit `5342127` plus the uncommitted B8.2 tree.*

**Claim status legend.** `[VERIFIED]` = a command below produced it. `[MEASURED]` = a number from this
machine with the command that produced it. `[BLOCKED]` = the gate is external to B8.2 in this tree and
the exact reason is named. Nothing is described as verified that was not run.

---

## 1. What landed

| area | files |
| --- | --- |
| engine control routes (schema revision 14) | `crates/api/src/terminal.rs` (11 new wire types + `TerminalSessionView.label/focused/kind`), `crates/api/src/routes.rs` (6 new templates: create, split, rename, focus, resize, transcript), `crates/engine/src/http/terminal.rs` (handlers, label/kind/focus store, honest errors), `crates/engine/src/http/mod.rs` (mounts) |
| engine gate | `crates/engine/tests/terminal.rs` — 3 real-binary tests (honest unavailable, validation-before-daemon, route-mount matrix) + 1 `#[ignore]` real-`codedon-terminald` journey |
| UI | `apps/codedon/src/components/terminal/{TerminalDock,TerminalPane}.tsx` (new), dead `src/components/TerminalPanel.tsx` deleted, `AppShell.tsx` dock arm, `lib/model/dock.ts` fifth tab, `lib/model/commands.ts` + `commandsRuntime.ts` `dock.terminal`, `crates/config` `DockTerminal` + `Mod+Shift+J`, regenerated `contract/{commands,default-keymap,keymap-vectors,settings.schema}.json` |
| UI view-models | `src/lib/terminal/{session,layout,text,argv}.ts` + `pasteGuard.ts` preview; Vitest `session/layout/text/argvPreview` tests |
| e2e | `apps/codedon/e2e/terminal.spec.ts` (8 tests × Chromium+WebKit), `terminal.captures.spec.ts` (7 committed captures), `bridge.ts` `terminal_*` fixtures |
| captures | `docs/evidence/b8.2/ide-terminal-{agents,launcher,live,restore,paste-guard,inbox,side-tabs}.png` |
| docs | this file; `PARITY-GAPS.md` B8.2 rows updated |

The daemon did **not** change: generation 67, protocol minor 4. B8.2 is the integration phase the
step-9 evidence explicitly deferred (mounted panel, restore/inbox/launcher/side-tabs, engine control
verbs) — not a second terminal implementation.

## 2. Engine routes — the control API an out-of-process agent needs

All eleven routes are the engine's bounded proxy over the same `codedon-terminal` client the shell
uses (`crates/engine/src/http/terminal.rs`; no second PTY, no token in a webview). Added in B8.2:

| route | request → answer | honesty rule |
| --- | --- | --- |
| `POST /v1/terminal/sessions` | `TerminalCreateRequest` → `TerminalCreatedView` | optional `session_id` is the **reattach** form (`is_new:false` for the same `term-<ULID>`); `argv` and `command` are mutually exclusive; a `ws-…` tag is validated by the daemon's own rule before any contact |
| `POST /v1/terminal/sessions/{id}/split` | `TerminalSplitRequest` → `TerminalCreatedView` | the engine has no pane tree: it creates the sibling PTY in the parent's workspace/cwd and reports `split_from`/`direction`; geometry and ratios stay the shell's |
| `POST /v1/terminal/sessions/{id}/rename` | `TerminalRenameRequest` → `TerminalRenameResponse` | the daemon has no label field: the engine keeps the display label in a bounded, data-directory-scoped record (control characters removed, whitespace collapsed, 48 chars, empty resets) and `TerminalSessionView.label` reads it |
| `POST /v1/terminal/sessions/{id}/focus` | — → `TerminalFocusResponse` | the engine records **intent** (`applies_to:"shell"`, `live` from the daemon); it cannot move another process's GUI focus, and the answer never claims it did |
| `POST /v1/terminal/sessions/{id}/resize` | `TerminalResizeRequest` → `TerminalResizeResponse` | advisory: applied to the PTY now, the shell's next measured frame may override it |
| `GET /v1/terminal/sessions/{id}/transcript` | — → `TerminalTranscriptResponse` | the daemon's bounded 1 MiB raw recording plus start/end/exit facts, `truncated` when the head dropped, `alt_screen_seen` so no consumer claims a faithful frame replay |

Existing routes (list/screen/input/wait/delete) are unchanged. `TerminalSessionView` gained `label`,
`focused` and `kind` (the launcher tag); the workspace tag is the step-9 `workspace` filter.

**No-daemon honesty.** With no daemon data directory every route answers the typed
`{"code":"unavailable"}` envelope (HTTP 503) — never a hung request or a fabricated row `[VERIFIED,
crates/engine/tests/terminal.rs::with_no_daemon_every_terminal_route_is_an_honest_unavailable]`.
**Auth.** The routes sit behind the engine's existing bearer+contract middleware; the terminal test
asserts a token-less `GET /v1/terminal/sessions` is `401` `[VERIFIED, same file, second test]`.
**Route completeness.** The mount test walks every `/v1/terminal/` template in `codedon_api::ROUTES`
and fails on 404/405, so a contract route that is not mounted is a test failure `[VERIFIED,
every_contract_terminal_route_is_mounted]`.

## 3. Daemon / crate / engine tests (measured)

```text
[VERIFIED 2026-12-02, Windows 11]

cargo test --manifest-path vendor/terminald/Cargo.toml --locked
  lib 35 passed + bins 4 passed; tests/daemon_integration.rs 3 passed (0 failed)

cargo test -p codedon-terminal --locked --lib
  54 passed (the step-9 crate, unchanged)
cargo test -p codedon-terminal --test survive -- --ignored --nocapture --test-threads=1
  2 passed (122.65 s) — real codedon-terminald + real codedon-terminal CLI
      close_the_ui_then_read_with_the_cli_then_reattach_the_same_session ... ok
      ui_input_reaches_the_pty_and_survives_the_ui_connection_dying ... ok

cargo test -p codedond --lib --locked
  104 passed (includes the three B8.2 label-store/route-table unit tests)
cargo test -p codedond --test terminal --locked
  3 passed, 1 ignored (the real-daemon journey)
CODEDON_TERMINALD_BIN=<vendor>/target/debug/codedon-terminald.exe \
  cargo test -p codedond --test terminal -- --ignored --nocapture
  1 passed (2.56 s): create → reattach same term id (is_new:false) → workspace filter sees/hides it
  → rename paints the label → focus records intent+live → resize → typed marker read back through
  /screen → split inherits workspace/kind and reports split_from/direction → transcript carries the
  raw output + facts → closed with the daemon's outcome

cargo test -p codedon-api --locked (contract gate)
  68 unit passed; tests/contract.rs 8 passed, 1 ignored (bless); 450 golden cases at revision 15

cargo test -p codedon-config --locked
  7 passed (the regenerated `dock.terminal` inventory/keymap artifacts are current)

cargo clippy -p codedond --all-targets --locked -- -D warnings   PASS (0 warnings)
rustfmt --edition 2024 --check crates/engine/{src/http/terminal.rs,tests/terminal.rs} +
crates/config/src/{command,keymap,menu}.rs                        PASS
python tools/check_dag.py                                         DAG GATE PASSED: 18 workspace crates
```

The **reattach proof** therefore has three independent legs: (1) the step-9 survive test re-run above
proves a CLI `read` while the UI is attached and a relaunch reattaches the **same session id and
incarnation**; (2) the engine journey proves the same thing through `/v1/terminal/sessions`; (3) the
browser suite reloads the app with a persisted layout and asserts the **same `term-<ULID>`** is
attached (`e2e/terminal.spec.ts` "offers the saved layout, reattaches the same term id and replays the
earlier output").

## 4. UI surfaces (phase requirement → where → assertion)

The panel mounts as the shared bottom dock's fifth tab (`AppShell.tsx` → `Dock` children →
`TerminalDock`), reached by the action bar's Terminal tab, the palette command **Toggle Terminal
Dock**, or `Ctrl+Shift+J` (`dock.terminal`, generated from `codedon-config`). No second panel
container was invented (B5's dock is the one container).

| surface | implementation | assertion |
| --- | --- | --- |
| tabs/tags/status | `TerminalDock` tab strip (toggle buttons with `aria-pressed`), status dot + word + `declared`/`derived` source, per-pane diagnostics line | e2e "opens … with the daemon diagnostics line and a live shell"; Vitest `session.test.ts` status table |
| pane splits | `panes.ts` tree rendered as nested flex boxes; Split → / Split ↓; each leaf is a real attach | e2e "splits into two panes…" asserts two panes and ≥2 distinct attach ids |
| launcher | `launcherRows` over `GET /v1/agents/harnesses` (detected CLIs with versions, missing ones disabled with `not installed`), the TUI catalogue, the persisted recent sessions and the two custom rows (quote-aware argv line) | e2e "launches a detected agent…" asserts the attached command and the tab tag; Vitest `launcherRows`/`argparse` cases |
| paste guard (no `window.confirm`) | React Aria modal: 8×120 preview with control characters as caret escapes (`^C`/`^[`/`^?`) and a legend, true line count, hidden-line count, the line-break rule, **Cancel focused**, Send writes the break-stripped text; the follow-up adds the tab/session scope sentence, the live bracketed-paste mode and the dedicated `PasteGuardDialog` (Unicode Control Pictures rendered as tofu, so the visible form is the caret escape — `docs/gaps-paste-guard.md`) | e2e "guards a multi-line paste…" plus the follow-up's Cancel/Enter/Escape/exact-bytes/focus/axe tests (6 × 2 browsers); Vitest `pastePreview`/scope/warning (17) + the modal component (8) |
| restore prompt + raw-tail replay | `layout.ts`: bounded 256 KiB/tab, 1 MiB total, line-boundary + surrogate-safe cut, agent/alt-screen/no-output skips with reasons; restore matches by stored daemon id → reattach / reopen with tail / resume / relaunch / skip; `PROCESSES_GONE_BANNER` when the daemon no longer holds it | e2e two restore tests; Vitest 10 layout tests |
| needs-you inbox | `inboxRows` from declared status (blocked → attention) then host facts, buckets blocked → needs-you → exited → done, `declared`/`derived` stated, badge counts only blocked+needs-you; row focuses the open tab or reattaches the unopened session | e2e "lists a declared blocked session and reattaches it"; Vitest inbox cases |
| side tabs | `resolveTabLayout` auto → vertical at 7+ tabs or <720 px, side rows with kind/dot/label/active, `Alt+1…9` switching | e2e "paints the vertical side list at eight terminals and switches with Alt+3" |
| search | search over the pane's captured output (case-insensitive substring, `n of m` live count, next/prev, Enter/Shift+Enter) plus xterm's search addon when the renderer loaded | e2e asserts `1 of 1` for the captured `ERROR: boom`; Vitest `text.test.ts` |
| transcript save | the daemon's `getTranscript` document (header + raw body, truncation/alt-screen caveats) rendered then downloaded as `codedon-transcript-<session>-<UTC>.txt` | e2e asserts the filename and a real Playwright download |
| resize | `ResizeObserver` → fit → `terminal_resize`; the engine's advisory resize route exists for agents | e2e resizes the viewport and asserts a recorded `terminal_resize` |

Accessibility: the panel is a labelled `region`; tabs are real pressed buttons; the pane exposes a
visually-hidden `role="log"` mirror (independent of the renderer) and a polite status; every e2e test
runs `@axe-core/playwright` with `wcag2a`/`wcag2aa` and asserts **zero violations**. The grid owns the
shell's keys; the panel's own chords are a capture-phase window listener (so they work from the grid
and after a dialog closes) limited to `Ctrl+Shift+T/E/O/W/F/S`, `Alt+1…9`, `Alt+N`, `F2`.

## 5. Committed captures (the seven `ide-terminal-*` surfaces)

`apps/codedon/e2e/terminal.captures.spec.ts` drives the production bundle and writes into
`docs/evidence/b8.2/`; Chromium is the committed set because it is the WebView2 proxy (the WebKit
suite proves the same surfaces with assertions, per the step-6 evidence rule):

- `ide-terminal-agents.png` — the launcher's detected agent opened as a tagged tab with its status.
- `ide-terminal-launcher.png` — the launcher dialog: detected agents (version / missing reason), TUI
  catalogue, recent sessions, custom argv.
- `ide-terminal-live.png` — a layout reattached after "restart": the earlier output is in the pane and
  the session is the same id.
- `ide-terminal-restore.png` — the Restore terminals? prompt with per-tab action words, the
  "processes are gone" banner and **Not now**.
- `ide-terminal-paste-guard.png` — the paste modal over a live shell, numbered lines, Cancel focused.
- `ide-terminal-inbox.png` — the needs-you inbox over a declared `blocked` session and an exited one.
- `ide-terminal-side-tabs.png` — the automatic vertical side list over eight terminals.

## 6. Persistence and the honest limits of this build

- **Where the layout lives.** The webview persists the versioned record under
  `codedon:terminal-layout/v1` (webview storage), not the old `desktop.json`. That is a deliberate
  scaffold choice so the rules (`layout.ts`) are renderer-independent; a future shell-file adapter
  replaces the two storage functions without touching the rules. Recorded here rather than implied.
- **Bounded tail.** 256 KiB per tab, 1 MiB total (equal share above four tabs); cut at a line start and
  never inside a surrogate pair; agent tabs never persist a tail; an alternate-screen buffer is
  skipped — when the caller knows. The pane does not receive an alt-screen flag from the step-9 shell
  event channel yet, so in this build the record's `altScreenSeen` is `false`; alt-screen replay is
  therefore only skipped for records that carry the flag (future shell event or a daemon field). The
  restriction and its current state are stated, never claimed.
- **Launcher argv.** The launcher's rows are argv arrays (the engine create route execs them
  verbatim), but the step-9 Tauri `terminal_attach` command takes one command line, so the UI joins
  the argv with quoting (`argv.ts`, tested). An argv containing shell metacharacters that the platform
  shell re-interprets is a real difference from the engine route; the launcher hint says the values
  are the argv and B8.8's preset-launch path is expected to move this to the verbatim route.
- **Not ported in B8.2** (named, not hidden): the AGENTS strip and OS toasts for attention/exits; the
  per-tab right-click menu (rename/receipt) beyond the toolbar's Rename/Save transcript; collecting a
  receipt from an exited agent tab (B8.8); `Alt+Shift+↑/↓` side-list highlight navigation; OSC 7501
  parsing in the webview (the daemon's `declaredStatus` is used, which is the same signal);
  tmux/SSH/remote sessions (out of scope from the old docs).
- **Real-webview caveat.** The terminal e2e runs the production bundle in Chromium/WebKit as proxies
  for WebView2/WKWebView (the same rule as phases B1–B6). A Tauri window run is B8.10's WDIO item.

**Follow-up 2026-12-03 (terminal-app gaps, `docs/gaps-terminal.md`).** The side-list
`Alt+Shift+↑/↓` navigation named above is now implemented (selection + DOM focus, wrapping, distinct
from `Alt+1…9`, accessible row names); the launcher shows the engine-computed exact argv and appends
the documented Claude Code `--mcp-config <abs>` only when the project `.mcp.json` is wired; detection
is cached for 60 s with a Refresh bypass and honest cached/stale metadata; the notification dedupe is
asserted end-to-end through the bridge; and an unavailable daemon now shows its exact reason plus a
one-click **Start terminal daemon** (the same bounded resolver/staged spawn — no fake in-process PTY;
the in-process fallback itself is deliberately not implemented). `e2e/terminal.spec.ts` is now 13
tests per browser (26/26 across Chromium+WebKit) and the `ide-terminal-launcher` capture is
refreshed (new e2e assertions listed in `docs/gaps-terminal.md`).

## 7. Gates run (verbatim results)

```text
[VERIFIED 2026-12-02 unless marked]

cargo clippy -p codedond --all-targets --locked -- -D warnings       PASS
cargo test -p codedond --lib --locked                                PASS 104
cargo test -p codedond --test terminal --locked                      PASS 3, 1 ignored
cargo test -p codedond --test terminal -- --ignored (real daemon)    PASS 1 (2.56 s)
cargo test -p codedon-api --locked                                   PASS 68 + 8 contract (1 ignore)
cargo test -p codedon-config --locked                                PASS 7
cargo test -p codedon-terminal --locked --lib                        PASS 54
cargo test -p codedon-terminal --test survive -- --ignored           PASS 2 (122.65 s)
cargo test --manifest-path vendor/terminald/Cargo.toml --locked      PASS 35 lib + 4 bin + 3 integration
python tools/check_dag.py                                            DAG GATE PASSED: 18 crates
pnpm vitest run src/lib/terminal                                     PASS 55 (7 files)
pnpm vitest run (whole app)                                          324 passed, 7 failed — all 7 are B7's
  in-flight update/crash additions (5 settings-surface tests, 1 doctor crash-monitoring test,
  1 generated-command-registry coverage test), not B8.2; the two B8.2 regressions this gate caught
  (DOCK_TABS count in b5.test, a text-mirror expectation) are fixed and pass
pnpm exec playwright test e2e/terminal.spec.ts --workers=2           PASS 16/16 (Chromium+WebKit)
pnpm exec playwright test e2e/terminal.captures.spec.ts --project=chromium  PASS 7/7 (captures written)
pnpm third-party:web:check                                           PASS
pnpm licenses:check                                                  PASS (79 shipped / 285 total)

[BLOCKED — external to B8.2 in this tree]
pnpm typecheck        fails on B7's in-flight src-tauri crash/update TS + SCM files; the B8.2 files
                      are type-clean (tsc reports no terminal/AppShell/dock/commands error)
cargo deny check      licenses FAILED on `MIT-0` (a dependency introduced by another in-flight phase,
                      not by codedon-terminal; advisories/bans/sources ok)
python tools/gen_third_party.py --check
                      stale because other in-flight phases added crates; B8.2 added no dependency
cargo fmt --all --check
                      diffs in other agents' files (crates/agents/service.rs, crates/api/bindings.rs);
                      the B8.2 Rust files are rustfmt-clean
```

## 8. File map (B8.2)

- engine: `crates/engine/src/http/terminal.rs`, `crates/engine/src/http/mod.rs` (terminal mounts),
  `crates/engine/tests/terminal.rs`
- contract (blessed in the shared revision-15 union): `crates/api/src/terminal.rs`, terminal section of
  `crates/api/src/routes.rs`, `crates/api/tests/support/fixtures.rs`, `contract/v1/golden/Terminal*.json`
- config/commands: `crates/config/src/{command,keymap,menu}.rs`, `contract/{commands,default-keymap,
  keymap-vectors,settings.schema}.json`, `apps/codedon/src/test/b6DefaultKeymap.ts`,
  `apps/codedon/src/lib/model/{dock,commands,commandsRuntime}.ts`
- UI: `apps/codedon/src/components/terminal/{TerminalDock,TerminalPane}.tsx`,
  `apps/codedon/src/lib/terminal/{session,layout,text,argv,pasteGuard}.ts`, tests under
  `src/lib/terminal/__tests__/`, `src/components/AppShell.tsx`, `src/components/shell.css`
- e2e/fixtures: `apps/codedon/e2e/{terminal.spec.ts,terminal.captures.spec.ts,bridge.ts}`,
  `apps/codedon/src/lib/api/transport.ts` (terminal commands through the one transport)
- captures/docs: `docs/evidence/b8.2/*.png`, this file, `docs/PARITY-GAPS.md`
