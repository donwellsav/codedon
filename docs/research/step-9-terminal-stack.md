# Step 9 stack research — durable terminal (`codedon-terminald`) + xterm.js 6 over Tauri IPC

*Research record. Written 2026-12-02. Scope: **scaffold step 9** — vendoring the Orca-derived
terminal daemon, the xterm.js 6 renderer in the webview, the Tauri byte path between them, session
lifecycle (durable ids, attach/detach, snapshots, exit retention, recording, multi-client), packaging
the daemon, security, and the headless tests that make the step's gate measurable.*

Requirements are [`../rebuild-core-architecture.md`](../rebuild-core-architecture.md) §5 (T1/T1b/T2/T3),
§2.3 (IPC), §2.4 (crash/restart), §9.5 (packaging), §12 (licence policy), §14 step 9, and
[`step-6-ui-stack.md`](step-6-ui-stack.md) §6/§10/§12 (the Tauri shell, the command layer, the
allowlist, and the IPC risk it already wrote). The previous implementation's contract is
`D:\ai projects\storytold\scraplibrary\docs\terminald.md` (read-only; called **"the terminald doc"**
below) with its source at `scraplibrary/tools/terminald` and its client at
`scraplibrary/desktop/gpui/src/terminal_daemon.rs`, `terminal_pty.rs`, `terminal_vt.rs`.

**This document changes no application code.** It is a decision input: exact pins, the vendoring
delta, the chosen integration and its fallbacks, rejected alternatives with numbers, the security
model, the measurable step-9 gate (G9-n), risks with falsifiers, and a work hand-off (§12) that a
scaffold step can execute.

It continues the finding numbering: step 3 E1–E15, step 4 E16–E25, step 5 E26–E40, step 6 E40–E56,
step 7 E57–E74, step 8 E75–E97. **This record's findings are E98–E117.**

Evidence tags are the architecture document's own:

`[VERIFIED]` = checked against published metadata, a package's own declarations/source or a doc page, and the check is named;
`[MEASURED]` = a number produced on this machine, quoted with the command and the inputs;
`[PAIR]` = read from a first- or third-party source document, cited;
`[INFERENCE]` = engineering judgement from the evidence above, not observed;
`[PLANNED]` = decided but not yet true of any code;
`[UNVERIFIED]` = assumed and **must be discharged** at the named step.

**Reference convention.** An unqualified `§n.m` means `docs/rebuild-core-architecture.md`; "the UI
decision" means `docs/rebuild-ui-foundation.md`; "the step-6 record" means
[`step-6-ui-stack.md`](step-6-ui-stack.md); "this §n.m" means this document. A version in backticks
with `=` is an exact pin.

**Where the repository actually is (2026-12-02).** `crates/` holds `model`, `api`, `core`,
`storage`, `document`, `engine` (step 8 is landing concurrently). `apps/codedon/` exists with the
Tauri 2.13.0 shell, the React 19.3.1 UI, Vitest/Playwright and the generated bindings (step 6) and
is gaining CodeMirror 6 (step 7). **There is no `vendor/` directory, no `crates/terminal`, no
xterm.js dependency and no terminal command in the shell yet** — verified by directory listing and
`grep -i terminal` over `apps/codedon/src*`, `crates/`, `e2e/`: the only hits are the shared
`SessionId` vocabulary (`sess-`), `codedon-engine`'s exit-code 20 comment (reused from terminald on
purpose) and a `terminal_layouts` storage table name. So every pin and every integration seam in this
document is additive, and §12's work list is the complete step.

---

## 0. The stack in one page

Versions verified **2026-12-02** against crates.io, the npm registry, the upstream git host, and the
packages' own files (§13) unless marked *measured*.

| layer | chosen | version (2026-12-02) | licence | why in one line |
| --- | --- | --- | --- | --- |
| durable terminal daemon | **`codedon-terminald`** vendored from `stablyai/orca` `native/orca-terminal-host`, pinned to commit **`bea9cdd3be`** | upstream `0.1.0`, `PROTOCOL_VERSION = 67` | **MIT** (© 2026 Lovecast Inc.) | proven out-of-process PTYs + an authoritative VT grid + snapshots; the one thing the rewrite would cost years to replace |
| PTY | **`portable-pty`** (inside the vendored crate) | `=0.9.0` | MIT | ConPTY on Windows, `nix`-based PTY on Unix; already the daemon's path and already tested on Windows 11 |
| VT grid (daemon side) | **`alacritty_terminal`** (inside the vendored crate) | `=0.26.0` | Apache-2.0 | headless `Term`, scrollback, and the rehydrate/ANSI snapshot the reattach depends on |
| local IPC (Windows) | **`interprocess`** named pipe (inside the vendored crate) | `=2.4.11` | MIT OR Apache-2.0 | already the daemon's Windows transport; per-user pipe name + token |
| local IPC (Unix) | `std::os::unix::net::UnixListener` + `SCM_RIGHTS` handover (inside the vendored crate) | std + `libc =0.2` (unix only) | MIT/Apache-2.0 | `0o600` socket in a `0o700` directory; fd handover for upgrades |
| renderer | **`@xterm/xterm`** | `=6.0.0` | MIT | the UI decision's own choice: IME and accessibility live in the webview; WebGL renderer is the default GPU path |
| GPU renderer | **`@xterm/addon-webgl`** | `=0.19.0` | MIT | WebGL2 renderer; **the only GPU renderer in xterm.js 6** — the canvas renderer was removed in 6.0 |
| renderer fallback | xterm.js **DOM renderer** (core, no addon) | — | MIT | stated in diagnostics, never a silent switch (the canvas addon is rejected: §4.7) |
| fit / sizing | **`@xterm/addon-fit`** | `=0.11.0` | MIT | pane geometry → cols/rows; the shell sends every resize to the daemon |
| search | **`@xterm/addon-search`** | `=0.16.0` | MIT | scrollback search is the UI decision's requirement; the daemon has no search API |
| links | **`@xterm/addon-web-links`** | `=0.12.0` | MIT | OSC 8 is parsed by the daemon's grid; the webview needs the activation handler |
| serialization (tests/diagnostics only) | **`@xterm/addon-serialize`** | `=0.14.0` | MIT | snapshot goldens and "copy output"; **not** the restore path (the daemon is authoritative) |
| wide-character width | **`@xterm/addon-unicode11`** | `=0.9.0` | MIT | Unicode 11 width rules; the graphemes addon is experimental and rejected (§5.3) |
| headless tests | **`@xterm/headless`** (dev) | `=6.0.0` | MIT | deterministic VT assertions in Node/Vitest — the renderer half of the gate needs no browser |
| shell ↔ webview bytes | **Tauri `ipc::Channel` with `ipc::InvokeResponseBody::Raw`**, coalesced in `src-tauri` into 16–64 KiB chunks | Tauri `=2.13.0` (already pinned), `@tauri-apps/api =2.13.0` | MIT OR Apache-2.0 | the only in-app byte path that does not JSON-encode terminal output; thresholds are in Tauri's own source (§6) |
| paste guard | **view-model** in `apps/codedon/src/lib/terminal/pasteGuard.ts` (opencode-rune rule, MIT) | — | MIT OR Apache-2.0 | multi-line/control paste asks, final break stripped when bracketed paste is off, `ESC[201~` always asks (§5.6) |
| IPC benchmark | a **first-party bench harness** (`tools/bench-terminal-ipc/`), not a dependency | — | MIT OR Apache-2.0 | the ≥10 MB/s gate must be a recorded number on both OSes (§6.5, G9-6) |

**The three decisions a reader may disagree with, stated plainly:**

1. **Vendor a *newer* upstream than the previous repo did** (E98/E104). The previous tree is pinned
   at `1d0dee03d8` (2026-12-01T23:05:01Z) and today's upstream HEAD is **six commits and ~11 hours
   further on**, with real bug fixes inside the crate (answered-ConPTY-startup-query stripping, Unix
   handover atomicity, a spawn-admission limiter). The wire protocol is *unchanged* (`67` on both
   commits, verified from `protocol.rs` at each ref), so the old client code carries over. We vendor
   HEAD-at-research `bea9cdd3be`, re-apply codedon's additive patches as a documented patch series,
   and treat every later upstream move as an explicit re-vendor through the same gate. The cost is
   the patch series; the alternative ships known upstream bugs on day one.
2. **Only the raw Channel path is allowed for terminal bytes, and `Channel<Vec<u8>>` is the trap**
   (E110). Tauri's blanket `impl<T: Serialize> IpcResponse for T` means a `Vec<u8>` channel silently
   serialises to a **JSON number array** (`[27,91,...]`): bigger than base64, parsed on the UI thread.
   Byte frames must go through `Channel<tauri::ipc::InvokeResponseBody>` with
   `InvokeResponseBody::Raw(bytes)`, and because 2.13.0 delivers raw payloads **>1024 bytes through
   one `invoke()` per message**, the shell must coalesce to 16–64 KiB before sending.
3. **xterm.js' `serialize` is not the restore path and the daemon's grid stays authoritative**
   (E115). Reattach is `rehydrateSequences` → `snapshotAnsi` → `frameRestoreAnsi` from the daemon, and
   DATA frames at/below the snapshot's `outputSequence` are dropped — the previous client's rule, moved
   one layer out. xterm.js is a *renderer*; `@xterm/addon-serialize` is for tests and "copy output",
   never for rehydrating a pane.

Each has a named falsifier (§11).

---

## 1. Method

1. Read the governing documents (§5, §2.3/§2.4, §9.5, §12, §14 step 9), the step-6 and step-7 records
   (for the Tauri shell pins and the IPC risk), and the previous implementation's contract and source
   (`scraplibrary/docs/terminald.md`, `tools/terminald`, `desktop/gpui/src/terminal_{daemon,pty,vt}.rs`,
   `tools/build-terminald.ps1`, `fixtures/{smoke,survive}.txt`, `THIRD_PARTY.md`).
2. Fetched the upstream repository at the previously-vendored commit and at today's HEAD and **diffed
   them file by file** (`git diff --no-index` over `native/orca-terminal-host`) so "what changed
   upstream" is a measured delta, not a claim (§3.2).
3. Queried crates.io and the npm registry for every candidate and every existing pin; read the actual
   package manifests/typings at the tag, not just the registry (addon versions at xterm.js `6.0.0`; the
   vendored crate's `Cargo.lock`).
4. Measured what can be measured without app code: **xterm.js 6.0.0 headless parse throughput and
   snapshot cost** on this machine (§5.7), so the 10 MB/s gate is attributed to the right hop.
5. Read Tauri 2.13.0's IPC source (`crates/tauri/src/ipc/{channel,mod,format_callback}.rs` at tag
   `tauri-v2.13.0`) for the byte-delivery thresholds and ordering guarantees (§6.2), and checked the
   release changelog for the channel-queue fixes in 2.13.0.
6. Checked the alternatives' release reality (Ghostty/libghostty-vt, wezterm, own VT) rather than
   accepting the architecture's summary; two claims in §5.1 of the architecture are now out of date
   (§10, E117).

**Bounds of this record.** No application code was written and no Tauri app was built, so the
Tauri-IPC throughput number is **not** measured here — it is the step-9 gate (G9-6) with its harness
specified in §6.5. The daemon was not rebuilt from the new upstream commit either (that is the first
step-9 task, T9-1): the delta in §3.2 is a source diff, not a test run. Everything that says
`[UNVERIFIED]` names the task that discharges it.

---

## 2. Version table (registries fetched 2026-12-02)

### 2.1 Chosen pins

**Rust — the vendored daemon.** The vendored crate keeps its own `Cargo.lock` (as the previous tree
did: a standalone crate, not a workspace member, so its dependency resolution is auditable in one
file). Exact pins to write into `vendor/terminald/Cargo.toml`/lock:

| crate | pin | licence | role |
| --- | --- | --- | --- |
| `alacritty_terminal` | `=0.26.0` | Apache-2.0 | headless grid, `Term`, `Osc52::OnlyCopy`, rehydrate |
| `portable-pty` | `=0.9.0` | MIT | ConPTY (Windows) / `nix` PTY (Unix) |
| `interprocess` | `=2.4.11` (Windows target only) | MIT OR Apache-2.0 | named pipe listener/client |
| `serde` | `=1.0.229` | MIT OR Apache-2.0 | wire types |
| `serde_json` | `=1.0.154` | MIT OR Apache-2.0 | NDJSON control + frame metadata |
| `uuid` | `=1.29.3` (features `v4`) | MIT OR Apache-2.0 | token + launch nonce |
| `libc` | `=0.2.191` (Unix target only) | MIT OR Apache-2.0 | `SCM_RIGHTS`, socket modes |
| `vte` | `=0.15.0` (transitive via `alacritty_terminal`) | Apache-2.0 OR MIT | ANSI parser — pinned because a parser bump changes snapshots |
| `nix` | `=0.28.0` (transitive via `portable-pty` 0.9) | MIT | PTY termios; note it is **older than the current 0.32.0** because `portable-pty 0.9.0` pins it |
| `serial2` | `=0.2.39` (transitive) | MIT | tty |
| `filedescriptor` | `=0.8.3` (transitive) | MIT/Apache-2.0 | fd ownership |
| `signal-hook` | `=0.4.6` (transitive) | Apache-2.0/MIT | child/signal handling |
| `base64` | `=0.22.1` (transitive, per the old lock) | MIT OR Apache-2.0 | history-seed transfer encoding |
| `unicode-width` | `=0.2.3` (transitive) | MIT OR Apache-2.0 | width tables |

Caveat recorded, not hidden: the daemon's dependency set is **not** the workspace's pinned set.
`alacritty_terminal 0.26.0` released 2026-04-06 and `portable-pty 0.9.0` released 2025-02-11 are the
latest stable of each `[VERIFIED crates.io 2026-12-02]`; `portable-pty` has had **no release in 1.8
years** while wezterm's default branch is active, and `nix 0.28` is four minor versions behind. They
are transitive and already exercised on Windows 11 by the previous 26-test suite. `cargo deny`'s
advisory scan plus a recorded re-check each time the daemon is re-vendored is the mitigation
(§11 R9-4).

**npm — the renderer and its addons.** Addon versions were read from the **`6.0.0` tag's own
`addons/*/package.json`** and are identical to npm `latest` today `[VERIFIED github xterm.js 6.0.0
tag + npm registry]`:

| package | pin | licence | notes |
| --- | --- | --- | --- |
| `@xterm/xterm` | `=6.0.0` | MIT | published 2025-12-22; no stable 6.1 yet (`6.1.0-beta.340` is the only newer tag) |
| `@xterm/addon-webgl` | `=0.19.0` | MIT | WebGL2; the default renderer |
| `@xterm/addon-fit` | `=0.11.0` | MIT | resize |
| `@xterm/addon-search` | `=0.16.0` | MIT | scrollback search |
| `@xterm/addon-web-links` | `=0.12.0` | MIT | OSC 8 activation |
| `@xterm/addon-serialize` | `=0.14.0` | MIT | tests/diagnostics only (§0 decision 3) |
| `@xterm/addon-unicode11` | `=0.9.0` | MIT | width rules |
| `@xterm/headless` | `=6.0.0` | MIT | **dev dependency**; Node tests |
| `@xterm/addon-image` | *deferred* (`0.9.0`) | MIT | sixel/kitty raster, only if §11's falsifier fires |
| `@xterm/addon-progress` | *deferred* (`0.2.0`) | MIT | new in 6.0; not needed for the step |
| `@xterm/addon-attach` | *rejected* | MIT | WebSocket transport — we own the Channel path; adding this would be a second transport |
| `@xterm/addon-clipboard` | *rejected* | MIT | clipboard is the shell's job (`tauri-plugin-clipboard-manager`); the daemon/OSC 52 rule stays ours |
| `@xterm/addon-ligatures` | *rejected* | MIT | font-ligature shaping in the browser is a look/feel decision not on the step-9 gate; revisit with the font pipeline |
| `@xterm/addon-canvas` | **rejected, do not install** | MIT | **removed in 6.0** (#5105); the published `0.7.0` is from 2024 and still declares `peerDependencies: {"@xterm/xterm": "^5.0.0"}` — installing it produces a broken/misleading renderer (§4.7) |
| `@xterm/addon-unicode-graphemes` | **rejected** | MIT | npm's own description: "⚠️ This addon is currently experimental and may introduce unexpected and non-standard behavior"; Unicode 11 is enough for the gate, grapheme clustering is a recorded revisit |

**Tauri shell (already pinned by step 6, repeated here because step 9's byte path depends on it).**

| crate/package | pin | why step 9 cares |
| --- | --- | --- |
| `tauri` | `=2.13.0` | published 2026-11-28; contains the raw/fetch Channel delivery + the 2.13.0 channel-queue safety fixes step 9 relies on (§6.2) |
| `@tauri-apps/api` | `=2.13.0` | the JS `Channel` class with per-channel index ordering |
| `tokio` | `=1.54.1` | `src-tauri` already has it; the stream reader thread/dispatch uses it |

### 2.2 Evaluated and rejected (or deferred), with the reason in one line

| candidate | version(s) seen | licence | verdict | one-line reason |
| --- | --- | --- | --- | --- |
| **Ghostty `libghostty-vt`** as the VT model | `1.0.1` (2026-11-11); app 1.3.0 (2026-03-09), 1.4.0 released | MIT | rejected for step 9 | C ABI, **Zig 0.17.x build only** (no CMake/autotools), no official prebuilt binaries or npm package; would be a second VT model next to `alacritty_terminal` (daemon) and xterm.js; §4.2 has the nuance (Windows + WASM now exist) |
| **Ghostty app** as the terminal | 1.4.0 | MIT | rejected | the app itself still has **no Windows build** ("Support for Microsoft Windows is still not planned" — 1.3.0 notes `[PAIR]`); it is not a library we can embed |
| **`libghostty-vt` compiled to WASM** as the webview VT | 1.0.1, wasm32-freestanding builds exist (community) | MIT | rejected for step 9, recorded as revisit | real (≈1 MB WASM, `[PAIR]` devby + three independent vendored `ghostty-vt.wasm` provenance notes) but it re-implements **rendering/IME/a11y/selection/links/search** that xterm.js already ships; the daemon would have to become the renderer's grid or we run two grids; §4.3 |
| **`wezterm mux`** as the session layer | last GitHub release `20240203` (2024-02-03); default branch active to 2026-11-30 | MIT (project; GitHub API reports NOASSERTION) | rejected | a multiplexer server, not a VT/PTY library; **no stable release in 2.8 years**; adopting it means adopting wezterm's client/server protocol *and* wezterm's renderer stack or a second protocol translation — we already own a protocol and a proven daemon (§4.4) |
| **`alacritty_terminal` in the webview** (native grid fed to a canvas) | 0.26.0 | Apache-2.0 | rejected | needs a native view inside Tauri (a second windowing path), loses webview IME/a11y — the exact thing the UI decision bought; it remains correct **inside the daemon** |
| **own VT implementation** | — | — | rejected | the parser is easy, the grid semantics (wide chars, combining, reflow, alt-screen, mouse protocols, OSC) are years of bug reports; terminald's emulator is 37 KB of battle-tested code plus codedon's OSC 7501 additions |
| **`termwiz`** | wezterm tree | MIT | rejected | duplicate of the adopted stack with no required feature; `wezterm-bidi` remains a candidate if bidi reaches the terminal |
| **in-process `portable-pty`** as the primary path | 0.9.0 | MIT | kept only as the honest fallback | sessions die with the UI; the whole step exists to not do that. Keep the fallback + printed reason (§7.9) |
| **xterm.js `6.1.0-beta.340`** | beta since 2026-11-27 | MIT | rejected | 340 beta builds since 6.0; no stable 6.1; a renderer is not where a scaffold step takes a beta |
| **xterm.js `5.5.0`** | 5.5.0 (2024-04-05) | MIT | rejected | 6.0 is 11 months old and is the version with synchronized output (DEC 2026), OSC 52 in core, the reworked scrollbar/viewport and an ESM build; staying on 5.x means re-doing the upgrade in phase 2 |
| **`Channel<Vec<u8>>`** for bytes | Tauri 2.13.0 | — | rejected as a design | blanket `IpcResponse for T: Serialize` → JSON number array; see §6.2 |
| **JSON/NDJSON events for terminal bytes** | — | — | rejected | 1 byte becomes ~4–5 wire bytes and every frame is parsed on the UI thread; the step's own gate is 10 MB/s |
| **`@xterm/addon-attach` (WebSocket) as the primary transport** | 0.12.0 | MIT | rejected | adds a second listener and a second auth surface inside the app; kept as the *fallback* shape only if the Channel gate fails (§6.6) |
| **`interprocess` upgrade** | 2.4.11 is latest (2026-11-30) | MIT OR Apache-2.0 | keep the daemon's version | no newer; the same crate is the Windows transport |

### 2.3 What is *not* a version question

- **The protocol is a frozen external contract.** `PROTOCOL_VERSION = 67` lives in the vendored crate;
  the app never re-implements framing. Step 9 *adds* a minor-version negotiation and a `workspace`
  session tag as additive protocol changes (§7.2, E113) — both were already `[PLANNED]` in §5.3.
- **The daemon is not a persistence layer.** A daemon crash/reboot ends every session; "survives the
  UI" is the promise, "survives the host" is not (§7.4).
- **xterm.js is not the VT authority.** The daemon's `alacritty_terminal` grid owns snapshots,
  tracking and transcripts; the webview renders the byte stream.
- **The 10 MB/s / 60 fps target is a step-9 gate, not a measured fact** until G9-6 records it on both
  OSes.

---

## 3. The upstream problem: Orca's terminal daemon, `1d0dee0` → today

### 3.1 What upstream is, and what it is not

`stablyai/orca` is Orca, "the AI orchestrator" by Lovecast Inc. (`https://www.onorca.dev`); the
desktop app is at `https://github.com/stablyai/orca`, and the crate we adopted is
`native/orca-terminal-host` — a standalone Rust binary (`publish = false`, package version `0.1.0`,
edition 2021) that owns the app's PTYs out of process so quitting/crashing Orca leaves agents running
`[VERIFIED upstream Cargo.toml + README at 2026-12-02]`.

It is **not** a published crate, has no semantic version, no tags of its own and no release cadence
independent of the app: the app shipped **v1.4.287 at 2026-12-02T11:08Z** and the daemon changes ride
that train. Its dependencies are exactly `alacritty_terminal 0.26`, `portable-pty 0.9`, `serde 1`,
`serde_json 1`, `uuid 1` (`v4`), `libc 0.2` (unix), `interprocess 2` (windows), with a size-oriented
release profile (`opt-level = "z"`, LTO, `panic = "abort"`, `strip`). Its own
`tests/daemon_integration.rs` is 46,911 bytes at HEAD; upstream's commit history claims a
"10k+ property/fuzz" test pass for the VT wrap fix `[PAIR commit 2d0c767ccf message]`.

### 3.2 The measured delta from the vendored commit (E98)

The previous repository pins **`1d0dee0`** = `1d0dee03d8a2f95430de878661c0e7a4632d207b`,
**2026-12-01T23:05:01Z** (a whole-repo security commit; the daemon path was unchanged by it)
`[VERIFIED GitHub API commit lookup]`. Fetching `native/orca-terminal-host` at that SHA and at
`main` and running `git diff --no-index` gives the exact delta:

```
 10 files changed, 1285 insertions(+), 144 deletions(-)
 README.md                  |   5 +-
 src/cli.rs                 |  17 +-
 src/endpoint.rs            |   2 +
 src/macos_login_watch.rs   | 284 +++++++++++++  (new)
 src/main.rs                |  33 +-
 src/protocol.rs            |   4 +
 src/server.rs              | 598 ++++++++++++++++++++++++++++----
 src/session.rs             |  96 ++--
 src/spawn_admission.rs     | 297 +++++++++++++  (new)
 tests/daemon_integration.rs|  93 ++++
```

Read by commit, the six commits touching the crate after `1d0dee0` are (UTC):

| commit | time | what it changes in the crate |
| --- | --- | --- |
| `b3fe973b7b` | 12-01 23:34 | make Unix live handover export+retire atomic; never kill the sole PTY owner |
| `70ea3e3e9a` | 12-01 23:51 | hold the default-on rollout on macOS/Linux (rollout only) |
| `6d2418fc78` | 12-02 02:06 | platform durable-launch parity; adds `macos_login_watch.rs` + `spawn_admission.rs`, `cgroupUnit` pid-record field, `cancelAfterMs`, `--login-session-watch` / `--spawn-admission` / `--fresh-daemon-scope` |
| `b034bc1d9d` | 12-02 02:55 | launchd label isolation; harden Unix handover fences |
| `34dc2727fc` | 12-02 10:02 | **strip answered ConPTY startup queries** (a real behaviour fix: `session.rs` removes `scan_startup_queries` and replaces the answered-query suppression) + Rust host default-on on Windows |
| `bea9cdd3be` | 12-02 10:34 | resolve Rust daemon & standalone Bun release blockers |

The two new modules are Orca-hosting machinery, not terminal emulation: `spawn_admission.rs` is a
bounded admission controller (default **256 host terminals**, **4 concurrent spawns**, **40 ms burst
spacing**, env override, a cancelled-pending queue) and `macos_login_watch.rs` is a pure state machine
that retires a daemon when the macOS login session is dying (PAM probes, 3 consecutive rejections,
30 s span, sleep-gap reset). `server.rs` +598 is mostly their wiring plus `cancel_after_ms`. **None of
it changes the wire contract**: `PROTOCOL_VERSION` is `67` at both `1d0dee0` and `main`
`[VERIFIED raw protocol.rs at both refs]`. The only protocol.rs delta is two **optional, skipped**
fields: `DaemonPidRecord.cgroup_unit` and `CreateOrAttachPayload.cancel_after_ms`.

What the previous tree actually is: upstream@`1d0dee0` **plus codedon's additive adaptation** —
measured with the renames normalised (`codedon-terminald`→`orca-terminal-host`, `CODEDON_*`→`ORCA_*`):
`cli.rs` +212/−5, `emulator.rs` +193/−5 (OSC 7501, transcript recording), `session.rs` +219/−6,
`server.rs` +102/−16, `protocol.rs` +60/−1 (`Deserialize`, transcript/status types), `main.rs` +17/−38
(library split), `endpoint.rs` +27/−2 (`connect_endpoint`), and the new `lib.rs` + `src/bin/codedon-terminal.rs`
(56,944 bytes — the operator/agent CLI) plus a 52,514-byte integration suite (vs upstream's 46,911)
`[MEASURED local vs fetched @1d0dee0]`.

**Finding E98 — the previous vendor was already behind upstream on the day it shipped.** The delta is
not cosmetic (a ConPTY startup-query behaviour fix and handover fencing land the next morning), and
the wire version is unchanged, so the rebuild's cost of vendoring HEAD instead of re-using the old
copy is *the patch series*, not a protocol port. **Decision:** vendor `bea9cdd3be` (2026-12-02T10:34Z,
the newest commit touching the path at research time), record the SHA and the delta table above in
`vendor/terminald/PROVENANCE.md`, and re-apply codedon's six additive patches:

| patch | what | why it is ours, not upstream's |
| --- | --- | --- |
| P1 library facade | `src/lib.rs` re-exporting the modules + `read_linux_incarnation_evidence` | lets the daemon, the client crate and the shell share one protocol/framing implementation instead of copying it |
| P2 operator client | `src/bin/codedon-terminal.rs` (+ its 4 argv/exit-code unit tests) | the agent/CLI control surface; upstream has no client |
| P3 platform defaults | `src/cli.rs` data-dir/endpoint/token paths (`%LOCALAPPDATA%\codedon\terminald`, XDG state, `CODEDON_TERMINALD_*`) | product paths, not Orca's |
| P4 OSC 7501 | `emulator.rs` declared-status parsing + `SessionInfo.declaredStatus`/`statusSource` | codedon's needs-you inbox vocabulary; silence on unknown/neighbouring codes |
| P5 transcript | bounded 1 MiB recording, start/end facts, `getTranscript` | the honest "Save transcript…" |
| P6 endpoint helper | `endpoint::connect_endpoint`, `Deserialize` on the pid record | the shell and CLI find a daemon started with a custom socket |
| P7 (new) protocol | minor-version negotiation + `workspace` tag on sessions; optional upstream `cgroupUnit`/`cancelAfterMs` fields accepted but not required | §5.3 of the architecture already lists both as `[PLANNED]`; additive, still `major = 67` |

The upstream `spawn_admission` default caps (256 terminals / 4 concurrent spawns) are **adopted as
defaults but not enforced** until a product limit exists: the daemon's contract remains "no session
cap" (the app layer owns product limits, per the terminald doc §5.3), and enforcing a silent cap would
change a documented behaviour. It ships as a flag (`--spawn-admission enforce`) plus a unit test,
default off, and the step-9 record states that.

### 3.3 Licence and attribution (MIT, and exactly how)

Upstream is **MIT, Copyright (c) 2026 Lovecast Inc.** `[VERIFIED repo LICENSE + every source header]`.
The previous repository's rules — which the architecture inherits verbatim (§3.4, "vendored crates keep
their own LICENSE, README, upstream tests and a provenance note") — are:

- `vendor/terminald/LICENSE` = the upstream MIT text, unmodified, plus `LICENSES/orca-MIT.txt` at the
  repository root so the top-level licence bundle already names it.
- Every file copied from upstream keeps the header
  `// Adapted from Orca (MIT), native/orca-terminal-host, <commit>` and a `PROVENANCE.md` table
  (upstream path → vendored path → what changed) — the previous `THIRD_PARTY.md` row 119–152 is the
  template.
- The crate stays `publish = false`, package `codedon-terminald`, bin names `codedon-terminald` and
  `codedon-terminal`; env prefixes `ORCA_`→`CODEDON_`, thread names and log prefix renamed (the
  previous rename list is the patch to retain).
- `cargo deny` sees it as one more MIT crate in the graph; no exception is needed.

### 3.4 Test suite we inherit, and what it proves

The previous run recorded **26 tests** (20 lib — the 14 preserved upstream tests plus the OSC 7501
parser, the bounded transcript and the recording/alt-screen honesty — 4 client argv/exit-code tests,
2 Windows integration tests over the real named pipe), plus the 47-check `terminald-survive.ps1`
proof and a live smoke transcript `[PAIR terminald doc §11]`. Upstream's own suite is
`tests/daemon_integration.rs`: Unix lifecycle, a torture test and three-daemon live handover, and a
Windows named-pipe/ConPTY lifecycle test, gated `#[cfg(unix)]`/`#[cfg(windows)]`. At HEAD it grew by
93 lines (unix handover/fences) `[VERIFIED diff]`.

**What that buys step 9:** the daemon's behaviour is already pinned by tests we do not have to write —
spawn/attach, pending-output checkpoints, resize, stream framing, takeover, tombstones, Windows
ConPTY, Unix handover. What it does **not** pin (and step 9 must add): the two protocol additions
(minor negotiation, workspace tag), the client facade, the webview byte path, and the restore/paste
behaviour. G9-1/G9-2 (§10) are exactly that split.

### 3.5 Windows and macOS support: real, with two named holes

- **Windows:** named pipe (`\\.\pipe\codedon-terminald-<user>`, interprocess), ConPTY via
  `portable-pty`, `resizeModel: "conpty-viewport-v1"`, 2 Windows integration tests. Verified on
  Windows 11 by the previous run `[PAIR terminald doc §11]`.
- **macOS/Unix:** Unix socket `0o600` in a `0o700` dir, `openpty`, `SCM_RIGHTS` live-PTY handover with
  an atomic endpoint rebind, three Unix integration tests. Upstream now also ships the macOS
  launchd/login-session-watch and Linux `systemd-run --user --scope` staging described in its README
  (those are Orca's *launcher* mechanics; we do not need them, but their existence is evidence macOS
  is a first-class target upstream).
- **Hole 1 — Windows has no fd handover.** An upgrade cannot move live PTYs to a new daemon on
  Windows; the old daemon keeps running from its old image path until it exits. Step 9's packaging
  therefore installs the daemon **outside** the install directory and version-stages it (§7.10).
- **Hole 2 — protocol is an exact match.** Today a newer client refuses an older daemon outright.
  That is why §5.3's minor-version negotiation is part of *this* step, not phase 2: the updater and
  the daemon restart semantics (§7.10) depend on it.

---

## 4. Alternatives, each against the requirement it would have to meet

The requirement set step 9 inherits: durable out-of-process PTYs; exact reattach; bounded
backpressure; a renderer with IME and screen-reader support inside a WebView2/WKWebView; a licence on
`deny.toml`'s allow-list; buildable and testable on `windows-2025` **and** `macos-14` CI; and no
second VT model to keep in sync (§5.1 of the architecture).

### 4.1 The four layers people conflate

"Durable terminal" is four separable decisions. The architecture already chose per layer; this record
records the alternatives per layer so a later falsifier has a place to land:

| layer | chosen | the real alternatives |
| --- | --- | --- |
| PTY hosting (who owns the fd) | the daemon (`portable-pty`) | in-process (`portable-pty` in the shell), a remote/ssh host, tmux/zellij as a host |
| terminal model (who owns the grid) | daemon-side `alacritty_terminal` | xterm.js as the only grid; Ghostty `libghostty-vt` in the daemon; own VT |
| transport (how bytes reach the UI) | daemon protocol → shell → Tauri raw Channel → xterm.js | WebSocket inside the app; Unix/pipe → webview via custom scheme; `postMessage`/JSON events |
| renderer (what the user sees) | xterm.js 6 + WebGL addon | xterm.js DOM; Ghostty renderer (native view); libghostty-vt WASM + a custom renderer |

The decisions that actually cost money are 2 and 3; 1 and 4 were settled by the previous repository
and the UI decision respectively.

### 4.2 Ghostty / `libghostty-vt` (MIT, Zig) — correct on licence, wrong on build and on scope

What is true today `[VERIFIED Debian ITP #1154236 + ghostty release notes + three independent
`ghostty-vt.wasm` provenance notes]`:

- `libghostty-vt` is a **standalone C library** split out of Ghostty: `#include <ghostty/vt.h>`, C ABI
  independent of the GUI, SONAME `libghostty-vt.so.1`, distributed on its own release cycle with
  `vt-X.Y.Z` tags and signed tarballs. **1.0.0 was tagged 2026-11-06 and 1.0.1 on 2026-11-11** — the
  first stable C ABI is **three weeks old** at this record's date.
- It is built **exclusively with Zig** (0.17.x for this release; no CMake or autotools path). Zig is
  not yet in Debian; the C library is packaged in AUR/Fedora-Terra/FreeBSD Ports.
- The Ghostty **app** released 1.3.0 on 2026-03-09 and 1.4.0 later; 1.3.0's notes still say Windows
  support for the app "is still not planned", while **libghostty supports Windows**.
- A **WebAssembly build is real**: the creator's announcement describes Windows/Linux/macOS/Android/
  iOS **and browser via WebAssembly**, with a sub-1 MB browser build (roughly halvable by disabling
  features) `[PAIR devby.io]`; independent projects vendor a `ghostty-vt.wasm` built from the signed
  release source (wasm32-freestanding; kitty graphics compiled out) `[PAIR vaultite PROVENANCE,
  phux ADR 0025, t3code ghostty web terminal README]`.

So the architecture's summary ("no Windows build; Zig-0.17-only C ABI") is **half out of date**: the
Zig-only build constraint stands, the "no WASM" implication does not. Why it is still rejected for
step 9:

1. **Build reproducibility on our CI.** Adding a Zig 0.17 toolchain to `windows-2025` and `macos-14`
   for a scaffold step is a second compiler to pin, vendor and keep current; there is **no official
   prebuilt Windows/macOS binary and no npm package** for `libghostty-vt`, so "use it" means "build
   it from a signed tarball in our CI".
2. **Two models already, a third is a tax.** The daemon's `alacritty_terminal` grid is the
   authoritative one for snapshots/transcripts. Adding `libghostty-vt` in the daemon replaces that
   (a real migration of 37 KB of emulator plus codedon's OSC 7501 patch and 20 tests). Adding its
   WASM build in the webview replaces xterm.js — and with it IME, a11y, selection, links, search and
   the fit/scrollback machinery the UI decision explicitly bought. Either direction is a step of its
   own, not a substitution inside step 9.
3. **What it would buy is not on the gate.** The falsifier in the architecture is reflow-on-resize,
   kitty graphics or sixel. Reflow is **not** a step-9 requirement (ConPTY delivers wrapped viewport
   rows; the daemon's snapshot model is the documented trade-off); sixel/kitty raster has an xterm.js
   path (`@xterm/addon-image 0.9.0`, deferred). If two of {reflow, kitty graphics, sixel, 100k-line
   scrollback at TUI throughput} become requirements *and* a measured failure exists, the visual layer
   is replaced behind the same shell boundary — the daemon and protocol do not change.

**Revisit conditions (recorded, not vague):** (a) upstream ships signed Windows/macOS binaries or an
npm `@ghostty/vt` package; (b) xterm.js fails the sixel/kitty or reflow gate with a measured case;
(c) the daemon's grid becomes a liability (e.g. a conformance bug class); then re-evaluate
`libghostty-vt` **inside the daemon** first (it is a drop-in VT model behind the same protocol) and the
WASM renderer only with a rendering plan that covers IME/a11y.

### 4.3 libghostty-vt WASM as the renderer — a renderer project, not an integration

The WASM build is attractive (one VT implementation, upstream's conformance, Ghostty's Unicode 17
grapheme clustering) but it is a **VT engine, not a terminal UI**. A webview terminal still needs:
glyph atlas + GPU batching (xterm.js WebGL has it), IME composition handling (the UI decision's
explicit reason for choosing xterm.js), an accessibility tree with a live region, selection/copy,
bracketed paste, links, search, and the fit-to-grid math. Building that is the "native renderer"
rejection the UI decision already made, in WASM form. Recorded as a **revisit when** reflow/kitty/
sixel becomes a requirement *and* the team is willing to own renderer + a11y work; not a step-9
candidate. The one place a Ghostty WASM build could earn its keep earlier is a **conformance oracle**:
feed the same recorded byte streams to `ghostty-vt.wasm` and to the daemon/xterm.js in tests and diff
the grids — a test-only use with no shipping dependency (deferred; named in §14).

### 4.4 wezterm mux (MIT) — a multiplexer, and a stable-release risk

`wez/wezterm` is active (default branch pushed 2026-11-30) and MIT, but GitHub's **latest release is
`20240203-110809-5046fc22` from 2024-02-03** `[VERIFIED GitHub releases API]` — no stable release in
2.8 years; the project ships nightly tags only. Its mux is a client/server domain model
(Unix sockets/TLS/SSH; `default_mux_server_domain` config from its docs) for *wezterm's* panes. Using
it would mean: adopt a protocol we do not control, adopt or bridge wezterm's renderer stack, and take
a dependency whose stable channel is stale. Our daemon is smaller, tested on both OSes, and already
has the product-specific bits (OSC 7501, transcripts, pending-output checkpoints). **Rejected on
both architecture fit and maintenance evidence.**

### 4.5 PTY layer: `portable-pty` 0.9.0 is the right primitive, with a known age risk

`portable-pty` is MIT, from the wezterm project, and does exactly what the daemon needs:
`native_pty_system()` → `openpty`/ConPTY, a reader/writer pair, `resize`, child control; on Windows it
links `windows-sys` + `shared_library` + `winreg` features and on Unix `nix` + `serial2`
`[VERIFIED pty/Cargo.toml in the wezterm tree]`. It has had **no release since 0.9.0 (2025-02-11)**;
the git tree is the only place fixes land. Risk is bounded because it is inside the vendored daemon
whose dependency set is auditable in one lockfile, and the previous suite already exercises ConPTY and
Unix PTYs. Mitigation: re-check `cargo deny` advisories on every re-vendor; if a
CVE/OS-behaviour break appears, the fallback is a thin `CreatePseudoConsole`/`forkpty` wrapper inside
the vendored crate (the daemon's `session.rs` already isolates PTY handling behind one module).

What each OS actually gives us, stated because the doc must not hand-wave it:

| OS | mechanism | what it means for the product |
| --- | --- | --- |
| Windows 10 1809+ / 11 | **ConPTY** (`CreatePseudoConsole`) | console apps see a real console; a repainting TUI produces **viewport deltas**, and `portable-pty` reports resize as `conpty-viewport-v1`; no fd handover (`SCM_RIGHTS` has no analogue) |
| macOS / Linux | `openpty` (termios) | a byte stream like a real tty; `SCM_RIGHTS` lets a live PTY move between daemons during an upgrade; macOS has no ConPTY-equivalent reflow problem but also no fd-passing replacement for the daemon's own restart |
| both | resize via `TIOCSWINSZ` / ConPTY resize | the shell sends cols/rows on every pane layout change (§5.4); xterm.js gets `fit` + a `windowsPty` hint on Windows |

### 4.6 `alacritty_terminal` 0.26.0 (Apache-2.0) — keep it inside the daemon

`=0.26.0`, released 2026-04-06 `[VERIFIED crates.io]`. It is the latest stable; it gives `Term` with
`Config { scrolling_history, osc52: Osc52::OnlyCopy, .. }`, `TermMode`, a listener trait for OSC
events, and the ANSI snapshot/rehydrate behaviour the reattach depends on (`terminal_vt.rs` in the old
tree builds exactly that: `Term::new(config, &size, listener)`, an `OscScanner` for 7/9/52/133/777 and
7501, and an `Osc52::OnlyCopy` policy = writes allowed, **reads refused**). **Keep.** The alternative
(own grid) is rejected; the alternative (xterm.js as the only grid) would put the authoritative state
in a webview that can be reloaded, losing detached-session snapshots and transcripts.

### 4.7 xterm.js renderer choice inside 6.0: WebGL2 or DOM, never canvas

xterm.js 6.0.0's breaking changes include **"Remove the canvas renderer" (#5105)** — the release notes
say "this addon no longer exists and we recommend using either the DOM renderer or WebGL". The old
`@xterm/addon-canvas` package still exists on npm at `0.7.0` (published 2024-07-14) and its
`peerDependencies` still say `@xterm/xterm: ^5.0.0` `[VERIFIED npm + package.json]`. **Do not install
it**: with xterm 6 it is at best a no-op and at worst a misleading "GPU on" diagnostic.

So the renderer matrix is: **WebGL2 addon** (default; `addon-webgl 0.19.0` requires WebGL2) → **DOM
renderer** (core; always available, slower at 200×60) — and the difference must be **printed in
diagnostics**, matching the rule the architecture already set for fallbacks (§5.4: "the DOM renderer
is the fallback when WebGL is unavailable, with the difference stated in diagnostics"). WebGL context
loss is a real event (`webglcontextlost`); the handler disposes the addon, falls back to DOM, records
one diagnostic line and retries WebGL once on the next pane mount.

---

## 5. xterm.js 6 in the webview

### 5.1 Packages and composition (exact)

`apps/codedon/package.json` gains exactly these runtime pins (versions verified against the `6.0.0`
tag's own `addons/*/package.json`, §2.1):

```
"@xterm/xterm": "6.0.0",
"@xterm/addon-webgl": "0.19.0",
"@xterm/addon-fit": "0.11.0",
"@xterm/addon-search": "0.16.0",
"@xterm/addon-web-links": "0.12.0",
"@xterm/addon-serialize": "0.14.0",
"@xterm/addon-unicode11": "0.9.0"
```
and as a dev dependency `"@xterm/headless": "6.0.0"`. No meta-package; the addon imports are explicit
(the same rule step 7 used for CodeMirror: explicit composition, no kitchen-sink package).

Bundle impact is bounded and must be recorded in the step evidence (the repo already has a
`licenses:check` and a bundle-size convention from step 6). CSS: `@xterm/xterm/css/xterm.css` is
imported by the terminal component only (not global), because the pane must be able to mount in
tests without the app stylesheet.

### 5.2 What each piece owns (and does not)

| piece | owns | does not own |
| --- | --- | --- |
| `@xterm/xterm` | grid rendering, input encoding, mouse/focus reporting (1000/1002/1003/1006/1004), bracketed paste mode, scrollback viewport, selection, IME composition events, `screenReaderMode` live region | PTY, snapshots, search indexing, links policy, persistence |
| `addon-webgl` | GPU glyph atlas + batched rendering | anything else |
| `addon-fit` | suggest cols/rows from the container box | sending the resize (the shell does) |
| `addon-search` | in-buffer search + decorations | cross-session search (the daemon has no index) |
| `addon-web-links` | activation of OSC 8/`http(s)` links in cells | opening a URL (the shell's policy, §8.4) |
| `addon-serialize` | a VT document of the current buffer | restore (the daemon's snapshot is the restore) |
| `addon-unicode11` | width tables | grapheme clustering (experimental addon, rejected) |
| the **shell** (`src-tauri`) | spawn/attach, the byte stream, `write`/`resize`, kill vs detach, transcript, held token | rendering |
| the **daemon** | PTY, grid, snapshots, pending output, recording, exit codes, declared status | rendering, layout |

### 5.3 Options we set, and the ones we deliberately do not

Verified against `typings/xterm.d.ts` at tag `6.0.0`:

- `rows`/`cols` from `fit` + the pane geometry; **not** settable after construction (xterm throws), so
  a pane resize goes `fit → term.resize(cols, rows) → shell terminal_resize → daemon`.
- `scrollback: 10_000` (the previous renderer's default; the daemon's own history is configurable and
  is what transcripts use). At 200×60 a line is ~200 cells; 10k lines ≈ 4 MB of JS-side buffer —
  acceptable, and the profile is measured at step 9 (G9-7).
- `screenReaderMode: true` **when** the shell reports a screen reader / at the user's a11y setting; the
  UI decision chose xterm.js specifically for this. Note the known cost: `screenReaderMode` keeps an
  accessibility live region and is slower — it is a setting, not the default, and the diagnostics line
  states it.
- `allowProposedApi: false` in production. The only proposed API we need is `term.buffer` in
  **headless tests** and in the `addon-unicode11` registration path (`term.unicode.activeVersion`),
  which is behind the proposed-API flag — so the *test harness* sets it, the app sets it only if the
  Unicode11 addon requires it (verified at T9-8; if it does, the flag is enabled for the terminal
  component only and the reason is recorded). `[UNVERIFIED: exact flag requirement of unicode11 0.9.0]`
- `windowsPty: { backend: "conpty", buildNumber: <host build> }` on Windows only, from the shell's
  host info. This is the documented xterm workaround for ConPTY reflow/wrap quirks (introduced in
  5.2); it does not change the VT parser, only Windows-specific behaviours. On macOS the option is
  omitted.
- `smoothScrollDuration: 0` (terminal output must not animate; a mouse-wheel smooth scroll is a
  separate feel decision), `cursorBlink` from settings, `minimumContrastRatio` from the theme (the old
  renderer had a palette with contrast handling in `terminal_config.rs`; keep the same values).
- `overviewRuler` is **not** used in step 9; 6.0 moved `overviewRulerWidth` into `overviewRuler`
  (breaking change) and the reworked scrollbar/viewport is adopt-native (§5.4).

### 5.4 Scrollbar, synchronized output and the 6.0 breaking changes we must respect

xterm.js 6.0.0 (published **2025-12-22**; `[PAIR]` release notes) is a big release; the items that
touch this step:

- **Synchronized output (DEC mode 2026)** — added. A program can bracket a repaint so the renderer
  paints once. This is why a TUI at 200×60 can hit 60 fps even when the byte stream is bursty; the
  daemon does not need to know about it (it forwards bytes), but the **coalescing** design in the shell
  must not reorder or delay frames in a way that breaks the 2026 brackets (it forwards a contiguous
  byte prefix, so it cannot).
- **VS Code `base/` platform integration + a new scrollbar/viewport** — a *potential breaking change*
  for any app that styled or drove the viewport. Our rule: use the native scrollbar, do not fork its
  CSS; the shell's scroll-to-bottom on new output is `term.scrollToBottom()` only when the user was
  already at the bottom (xterm exposes `onScroll`/`buffer.active.viewportY` semantics); no custom
  scrollbar.
- **OSC 52 in core** — xterm 6 understands OSC 52 itself. Our policy stays the previous one: **writes
  allowed, reads refused** (`Osc52::OnlyCopy` in the daemon's grid; the webview's `onClipboard`/OSC 52
  path is handled by the shell with the same rule and the refusal is logged, §8.5). Two places parse
  OSC 52 now (daemon grid for snapshots/transcripts, xterm for the live view) and both must apply the
  same rule — a test asserts it.
- **ESM build via esbuild** — Vite 8.4.1 consumes it as ESM; the terminal component is dynamically
  imported so the renderer is not in the initial bundle (a 200×60 pane should not cost the first
  paint).
- `reflowCursorLine`, `resizeOverlappingGlyphs`, the progress addon, `onWriteParsed` — available; only
  `onWriteParsed` is used (it is the shell's "bytes consumed" hook for the throughput harness and for
  flushing the input echo latency measurement).

### 5.5 What xterm.js does *not* give us (build list)

- **Pane tree / layout / min sizes / resizing:** webview layout state, a view-model (Vitest-tested).
- **The byte path, reattach order, seq filtering, transcript:** shell + crate (§6, §7).
- **OSC 133 prompt marks and OSC 7 cwd inheritance:** a codedon addon/model over the byte stream (the
  daemon parses OSC 7/8/7501 in its grid; the live view needs its own small scanner — the old tree's
  `terminal_osc.rs` is the reference implementation, 40 KB including tests).
- **Paste guard:** view-model (§5.6).
- **Path links** (`src/foo.rs:12` → open in editor): `addon-web-links` only handles URIs; a second
  activation path maps file:line through the engine's workspace resolver.
- **A11y announcements for "output arrived while you were away":** our own polite live region, not
  xterm's char-by-char live region (which is for the focused pane).

### 5.6 Paste guard (the rule moves, it does not change)

The bracketed-paste judge is the opencode-rune rule already adopted (MIT, © Anomaly) and proven by 44
desktop tests in the previous tree: a multi-line/control paste asks before sending; the final line
break is stripped when the program did **not** request bracketed paste; a paste containing `ESC[201~`
always asks; a "permission/confirmation menu" is refused by the agent tool path (`agent_prompt_blocked`)
rather than typed into. Step 9 ports the **pure** rule to
`apps/codedon/src/lib/terminal/pasteGuard.ts` (Vitest, no DOM) and wires it to
`term.attachCustomKeyEventHandler`/the paste event; the Rust `codedon-terminal` crate keeps no paste
logic. This is the same split as step 7's "the rule did not change, the renderer did".

### 5.7 Measured: xterm.js 6.0.0 is not the throughput bottleneck (E99)

`[MEASURED 2026-12-02, this machine, Windows, Node v26.13.0, `@xterm/headless` 6.0.0]` — a
32 MiB stream of SGR-coloured 200-column lines (60 lines per write, scrollback 10,000) parsed through
`Terminal.write` with a completion callback, three runs:

```
runs_MBps: [71.64, 83.88, 80.76]      (200×60, 33.5 MB written in ~0.39–0.47 s each)
serializeMsPerSnapshot: 9.1           (2000 lines fed, 1000-line scrollback snapshot = 216,759 chars)
```

So the renderer's VT parse runs at **≈70–84 MB/s** — 7–8× the 10 MB/s gate — and a full 216 k-char
snapshot costs **9.1 ms** (fine on demand, never per frame). **The gate is therefore about the IPC hop,
not xterm.js** (E99): if the byte path delivers ≥10 MB/s the renderer can consume it with headroom, and
the 60 fps question becomes "does the shell coalesce into frame-sized chunks and does WebGL paint at
200×60", which G9-6/G9-7 measure. The harness lives in `tools/bench-terminal-{vt,ipc}/` and the numbers
are recorded in `docs/scaffold-step9-evidence.md`.

---

## 6. The byte path: Tauri IPC, raw Channel only

### 6.1 The two hops

```
daemon binary-v1 frame ──(named pipe / unix socket)──► src-tauri reader thread
      ──(coalesce; drop snapshot-old DATA frames)──► Channel<InvokeResponseBody>::send(Raw(bytes))
      ──(webview IPC: eval for ≤1 KiB, fetch() for >1 KiB)──► JS onmessage(Uint8Array)
      ──► term.write(bytes)
```

Hop 1 (daemon → shell) is the previous implementation's stream protocol: 5-byte big-endian header
(`u8` kind: 1 = JSON event, 2 = data; `u32` body length), data body = `u16` metadata length + JSON
metadata + raw UTF-8 `[PAIR terminald doc §5.2]`. It carries `seq` per session (`outputSequence`
watermark). The shell decodes it (a Rust port of `decode_stream_frame`, which already exists in the old
tree as a 45-line function with tests), and **must not** forward the metadata JSON to the webview.

Hop 2 is the new risk. It does not exist in the previous implementation (the GPUI client fed a native
`alacritty_terminal` grid directly from the socket `[PAIR terminald doc §8.1]`).

### 6.2 What Tauri 2.13.0 actually does with a Channel (E110)

Read from `crates/tauri/src/ipc/{channel,mod}.rs` at tag `tauri-v2.13.0` `[VERIFIED]`:

- `Channel<TSend>` requires `TSend: IpcResponse`. There is a **blanket** `impl<T: Serialize>
  IpcResponse for T` that produces `InvokeResponseBody::Json(serde_json::to_string(...))`. So
  `Channel<Vec<u8>>` sends **`[27,91,50,...]` as JSON** — one number per byte, parsed on the JS main
  thread. The raw types are `InvokeResponseBody` (which implements `IpcResponse` itself) and
  `ipc::Response`. **Use `Channel<InvokeResponseBody>` and `send(InvokeResponseBody::Raw(bytes))`.**
- Delivery thresholds, as constants in that file with measured comments:
  - JSON `< 8192` bytes → direct `eval("window.__TAURI_INTERNALS__.runCallback(id, <json>)")`
    ("8192 byte JSON payload runs roughly 2x faster through eval than through fetch on WebView2 v135").
  - Raw `< 1024` bytes → direct eval, but as `new Uint8Array([...]).buffer` (a JSON array literal).
  - Larger → the body is queued in `ChannelDataIpcQueue` and the JS gets
    `invoke('plugin:__TAURI_CHANNEL__|fetch', null, { headers: { 'Tauri-Channel-Id': <id> } })`, whose
    response is the raw bytes, then `runCallback` with `{ message, index }`.
- **Ordering is guaranteed per channel**: every message carries a monotonically increasing `index` and
  the JS `Channel` buffers out-of-order arrivals until the missing index arrives (`#pendingMessages`).
  So coalescing/chunking cannot reorder terminal bytes.
- 2.13.0 also fixed the queue's lifecycle: entries are **scoped per webview** and **purged when the
  webview closes**, and a throwing `onmessage` handler no longer stalls later messages
  `[PAIR tauri CHANGELOG 2.13.0 entries]`. That matters here: a pane that unmounts mid-flood must not
  leak queued bytes or wedge the rest of the channel.
- `Builder::channel_interceptor` exists (since the channel was introduced) and can replace delivery
  entirely — the documented escape hatch for the fallback in §6.6.

The practical consequence, and the second surprising decision: **the fetch path costs one `invoke()`
round trip per message**, so the number of messages matters as much as the bytes. Sending one message
per daemon frame (which can be ~40 bytes for a cursor blink) would spend most of the budget on IPC
plumbing. The shell coalesces (§6.3).

### 6.3 Coalescing and backpressure (the design step 9 must build)

- **Coalesce in the shell, per session**: accumulate bytes in a `Vec<u8>` (bounded, e.g. 64 KiB), flush
  when the buffer reaches the target chunk (16–64 KiB, tuned by G9-6) **or** when the stream is quiet
  for one frame (~4 ms) **or** when the pending queue is drained. A contiguous prefix is forwarded, so
  DEC 2026 synchronized-output brackets are preserved.
- **Ordering across sessions is not required**; per-session order is (Channel index + a per-session
  send queue ensures it). Each pane has its own `Channel` (the JS side passes one per pane in the
  attach command), so one chatty pane cannot starve another beyond the shared IPC loop.
- **Bounded, drop-with-gap-notice**: if the webview is slower than the daemon (a stuck main thread),
  the shell's pending queue is capped (e.g. 4 MiB/session). On overflow it drops the oldest pending
  bytes **and emits a gap event** (`{type:"gap", droppedBytes}`) which the pane paints as
  "output dropped" — never silent loss. This mirrors the pending-output checkpoint's honesty
  (`overflowed: true`) at the UI layer.
- **The daemon is already bounded**: 2 MiB / 4,096-record pending checkpoint per session and a
  512-frame per-client queue with a 5 s write timeout `[PAIR terminald doc §5.3]`; the shell must drain
  the stream promptly or the daemon drops the client (by design).
- **Never parse terminal bytes in the Shell/TS event layer.** The only structured events on the
  channel are control events (exit, background marker, gap), sent on a **separate** JSON channel per
  pane, not interleaved with the byte channel.

### 6.4 Input path (keystroke → PTY) and latency

- `term.onData(data)` → `invoke("terminal_write", {sessionId, data})`; the command returns immediately
  after writing the NDJSON `notify_` request to the daemon (fire-and-forget, no daemon round trip
  `[PAIR terminald doc §8.1]`). Typing never waits for an echo.
- The measurement is **keystroke → painted echo** p95, not invoke latency: the harness types a
  character into a `cat`-like child on a quiet 200×60 pane, samples
  `performance.now()` at `onData` and at the next rAF after the echoed byte is parsed
  (`term.onWriteParsed`), and reports p50/p95 over ≥200 keystrokes. Gate: p95 within one frame
  (16.7 ms) at 60 fps under a background flood of a *different* pane (G9-6c).
- Resize: `ResizeObserver` → `fit` → `term.resize` → `terminal_resize` (also fire-and-forget); the
  daemon clamps 1..=1000 and the PTY gets `TIOCSWINSZ`/ConPTY resize.

### 6.5 The throughput harness (G9-6, specified)

`tools/bench-terminal-ipc/` — one Rust harness (spawns a real `codedon-terminald`, creates a session
running a `yes`-like generator at a controlled rate, attaches as a stream client) plus one
TS/Playwright-driven run inside a **real Tauri app** so the Channel hop is the real one:

1. **Gate A (raw channel ceiling, no renderer)**: the app's test command subscribes a pane-sized
   channel and discards into a JS counter; report MB/s sustained over 10 s and p95 inter-message gap.
   Target ≥ 10 MB/s. Vary chunk size {4, 16, 64 KiB} and record which meets it (this is the tuning the
   architecture asked for: "chunking/coalescing first").
2. **Gate B (renderer at 200×60)**: the same flood through a mounted terminal with WebGL; count
   `requestAnimationFrame` frames (dropped/late) and `onWriteParsed` cadence for 10 s. Target 60 fps.
   Run twice: WebGL and DOM (DOM number recorded as the fallback's honest performance).
3. **Gate C (input under load)**: §6.4's p95 while Gate B's flood runs on another pane.
4. **Both OSes**: `windows-2025` (WebView2) and `macos-14` (WKWebView). The numbers are recorded in
   the step evidence with the machine, build profile and chunk size, exactly as step 3 recorded its
   binary sizes.

*Why not measure it now:* it needs application code (a Tauri app with a channel and a mounted
terminal), which this record is explicitly not allowed to write. What *is* measured here is the
renderer's ceiling (E99, §5.7) and the Tauri source's own thresholds (§6.2), which bound the design
before the app exists.

### 6.6 Fallback if Gate A fails: loopback WebSocket inside the app (and the better alternative first)

The architecture already names the fallback (§5.1/T1b): *"chunking/coalescing at the shell is tuned,
and if that fails, a loopback WebSocket inside the app replaces the Channel for terminal bytes only."*
Two corrections from this research:

1. **Try the custom-scheme stream before WebSockets.** Tauri's asset/custom protocol serves raw bytes
   to the webview without the IPC serializer; an independent benchmark found a custom scheme
   (`bench-img://`) delivered image bytes with **~zero JS main-thread cost**, while `Channel` paid
   per-chunk assembly in JS `[PAIR iceinvein/tauri-ipc-bench README]`. A `codedon-term://` custom
   protocol handler in the shell could stream chunks from the daemon with `register_asynchronous_uri_scheme_protocol`
   and `fetch()` on the JS side. Caveat: response streaming semantics/backpressure are ours to
   implement and this is *not* how Tauri intends long-lived streams, so it is a fallback of a fallback.
2. **The WebSocket fallback is a real listener and therefore a security surface**: it must bind
   `127.0.0.1:0` (ephemeral), require the session's token in the first frame or a header, accept only
   the app's own origin, and die with the window. That is a new local server inside the app that the
   Tauri architecture does not otherwise have; it is recorded as a last resort, and its threat model is
   in §8.6.

`channel_interceptor` (§6.2) is the cleanest seam for either fallback: the pane's JS contract
(`onmessage(Uint8Array)`) does not change; only the shell's delivery changes. **Design the pane
against a bytes callback, not against Tauri's Channel type**, so the fallback is a shell-only change
(E111).

---

## 7. Session lifecycle: durable ids, attach, restore, retention, recording, multi-client

### 7.1 Identity (E112) — durability and presentation are separate

The previous design used the *presentation* id (`<tabId>:<leaf>`) as the daemon `sessionId`; it worked
and produced documented restore limits (one-pane-deep reattach, argv+cwd heuristics)
`[PAIR terminald doc §8.3, §10]`. The rebuild rule (§5.2 of the architecture) is adopted exactly:

- `sessionId` = **`term-<ULID>`** — opaque, content-free, created by the client (the shell) with
  `codedon-model`'s id vocabulary extended by `TermSessionId` (`term-` prefix), never reused. ULID
  rather than UUIDv4 because it sorts by creation time for free (pane list order, debugging).
- The UI keeps `PaneTree { leaf -> sessionId }` plus `lastKnown {argv, cwd, title}` for display and
  *relaunch suggestions*. Losing the tree loses the layout, never the session.
- The engine addresses the same sessions by `sessionId` for the agent tool contract
  (`terminal_*`), which is how step 10's tools avoid a translation table.
- A workspace namespaces sessions by prefix in *its own* record (`ws/<id>/term/<ulid>`), so two
  windows on one daemon never collide. The daemon only requires id uniqueness while a session lives
  `[PAIR terminald doc §5.1]`; the tag is the daemon-side addition in §7.2.

**Why this is a real fix, not bookkeeping:** "reattach" becomes a lookup by id, so a session whose cwd
was deleted, whose argv changed, or that ran in a different workspace still reattaches; and when the
id is gone (daemon restarted, killed, over the retention bound) the UI **says so and offers relaunch**
instead of guessing. The old code's two documented restore limits disappear with the ids, and the
"split panes don't reattach" limit disappears because the tree maps every leaf's id, not just the
first.

### 7.2 The two additive daemon changes (E113)

Both were `[PLANNED]` in §5.3; step 9 implements them in the vendored crate (patch P7, §3.2):

1. **Minor-version negotiation.** Today `Hello` must carry exactly `PROTOCOL_VERSION` (67) and a
   mismatch is refused `[PAIR terminald doc §5]`. The rebuild changes the *client* rule to:
   `major` must equal 67 (a hard break stays a hard break); `minor` may be **≤** the daemon's minor
   for the fields the client needs. Concretely:
   - `PROTOCOL_VERSION` stays `67` as the wire generation; a new `PROTOCOL_MINOR: u32` (start `1`) is
     added to `Hello`/`HelloResponse` as an **optional** field (`serde(default)`), and the daemon
     records the client's minor for feature gating. A client that omits it is treated as minor `0`
     (today's exact-match behaviour) — old binaries keep working, which is the point of a negotiation
     during an upgrade window.
   - Features that arrive later are gated on `minor`: `workspace` tag (minor 2), `cancel_after_ms`
     (upstream's, minor 3 - optional), the CLI's `--for idle` details. The rule: **never require a
     higher minor than the minimum for the operation, and say which minor a feature needs in the
     error.** A test asserts a minor-0 client can still create/attach/read/resize/kill and gets a
     typed `unsupported_in_protocol_minor` for a newer-only request — not a silent degradation.
   - The `HelloResponse` gains `protocolMinor` and `features: [string]` (a small closed vocabulary:
     `workspace-tag`, `exit-retention`, `transcript`, `declared-status`), so the shell can print *why*
     a capability is missing instead of failing at the call site.
2. **`workspace` tag on sessions.** `createOrAttach` accepts `workspace: Option<String>` (opaque,
   bounded 128 chars, validated as `ws-<...>` shape), `SessionInfo`/`listSessions` returns it, and
   `listSessions` gains a filter (`{workspace: ...}`). It is **not** an authorization boundary (the
   daemon is single-user by construction, terminald doc §7); it is how the engine scopes its agent
   tools to the focused workspace without a client-side filter that a second window could confuse.
   Semantics are stated: a session with no tag is visible to workspace-scoped queries only with
   `includeUntagged: true` (default off) so a migration does not silently hide old sessions.

Both changes ship with protocol tests and a compatibility matrix in the step evidence: old client/new
daemon, new client/old daemon (old daemon = pinned previous build), new/new. The **old-daemon** case
is the one the updater needs (§7.10) and is why the field is optional rather than a version bump.

### 7.3 Attach / detach / replay (the exact order, and the one rule that must not be lost)

The shell's spawn-or-attach at startup: connect + Hello as `control` (`clientId = shell-<ulid>`), ping;
if nothing answers, spawn the daemon (argument parity with the CLI) and wait ≤10 s; on failure, the
in-process fallback with a printed reason (§7.9). Then per pane:

1. `createOrAttach {sessionId, cols, rows, cwd?, command?, env?, workspace?}`.
2. If `isNew:false` and `snapshot` is present, seed the renderer **in this exact order** (the previous
   client's rule, verified in `terminal_pty.rs`):
   - `rehydrateSequences` (modes first: bracketed paste, mouse, application cursor, alt screen…),
   - `snapshotAnsi` (the grid),
   - `frameRestoreAnsi` (frame/scroll state).
   All three are one contiguous `term.write` if possible (a single write keeps the parser in one pass
   and avoids a paint between them).
3. Open the `stream` connection (Hello role `stream`, same `clientId`, `streamFraming:"binary-v1"`)
   **before or while** seeding; buffer incoming DATA frames and drop any whose `seq <= snapshot.outputSequence`
   — the rule that the snapshot is never printed twice. Frames after the watermark are written in
   `seq` order (the channel index guarantees order upstream; the shell still asserts monotonicity per
   session and emits a gap event on a jump).
4. `takePendingOutput` is **not** used on the attach path (the snapshot + pending checkpoint overlap);
   it is the CLI's/agent's tool for "what did I miss without attaching", and the shell uses it only for
   diagnostics.
5. Exit: the `exit` event frame carries `{code, incarnationId}`; the pane shows the code and keeps its
   scrollback; the tab remains restorable as "exited".

**Detach** = drop this control/stream connection's reference (`detach` request) without killing the
session; **quit the app** detaches every attached session (the daemon keeps them); **close a tab**
calls `kill` (fenced with `expectedIncarnationId`) and ends the session. Three verbs, three outcomes —
the previous contract, kept.

### 7.4 Restore after the *app* (not the daemon) and after reboot

- **App restart:** the shell reads `listSessions {includeExited:true}` before offering the persisted
  layout, maps `PaneTree` leaf ids to live sessions (exact id; each claimed once), reattaches live ones
  and shows exited ones with their last output + exit code. The engine may have attached separately;
  the daemon's per-`clientId` takeover rules mean the shell's reattach closes its own previous stream,
  not the engine's control connection `[PAIR terminald doc §5/§8.4]`.
- **Reboot / daemon gone:** sessions are *not* persisted (daemon is not a persistence layer). The
  shell replays the **bounded raw tail** it saved per tab — ≤ 256 KiB/tab and ≤ 1 MiB total, per the
  architecture's restore design §5.3 — above a new shell, with the banner **"processes are gone"** and
  the restore record's start/end facts marked unknown. Alt-screen sessions are **not** replayed (the
  transcript honesty rule: raw bytes, not a faithful frame replay); the tab says so.
- The restore record shape is step 9's to define in `codedon-terminal` (id, argv, cwd, title, size,
  tail, saved viewport offset, read cursor, `ended: bool`, `exitCode?`) and to persist through the
  storage layer (the `terminal_layouts` table name already exists in `codedon-storage`).

### 7.5 Exit retention without guessing

The daemon retains up to 32 naturally exited sessions (grid + exit code) for a returning UI; an
explicit close drops the record immediately `[PAIR terminald doc §10]`. The UI treats an exited
retained session as a real row ("exited · code N", last output) and *never* auto-relaunches an agent:
plain shells may auto-reopen (new session, new id), agents offer Resume/Relaunch only where the CLI
documents it (step 10's contract), everything else offers Relaunch. A retained session that is over the
bound or killed is simply absent → "the session is gone; relaunch?" — the honest replacement for the
old heuristic match.

### 7.6 Recording and transcripts

The daemon keeps a bounded 1 MiB raw-output recording plus start/end facts and exit code;
`getTranscript` returns them; the shell writes
`codedon-transcript-<session>-<UTC timestamp>.txt` with a header naming session id, cwd, argv,
start/end, exit code, retained bytes and truncation `[PAIR terminald doc §8.5]`. Kept verbatim in
spirit: a truncated recording says the head was dropped; an alt-screen session says the transcript is
raw bytes, **not** a faithful replay. The UI's "Save transcript…" is the only writer; nothing uploads
it.

### 7.7 Multi-client roles (and why the agent tools need a second client)

The daemon's model is already what we need: any number of authenticated clients, `clientId`-keyed
takeover per role, sessions reference-counted by attached `(clientId, conn)` and outliving all of them
`[PAIR terminald doc §7]`. Step 9 uses exactly two roles in the app: **the shell** (spawn/attach/stream,
holds the token) and **the engine** (control-only: `listSessions`, `getSnapshot`,
`takePendingOutput`, `write`, `wait` for the `terminal_*` MCP tools; its own `clientId`, its own
connection, no stream takeover). The engine never renders; the shell never serves API routes. This
matters for step 10's tool contract (T3) and for the security discussion in §8.3.

### 7.8 CLI and MCP control (outside the app)

`codedon-terminal` (vendor P2) keeps the operator/agent surface: `daemon start|stop|status`, `list`,
`create`, `read`, `send`, `wait --for exit|idle|attention`, `close`, `--json` on every command, exit
codes 0/1/2/3/4 and the "a `wait` that timed out exits 4 and says `satisfied:false`" rule
`[PAIR terminald doc §6]`. Step 9 adds nothing to it except the workspace flag and the protocol minor,
and the shell must **not** duplicate it: `docs/terminald.md` stays the CLI's contract. `terminal_*` MCP
tools (step 10) keep the four verbs with the honesty rules (`input_accepted` never reported as
`turn_started`; a permission menu refused; `read` returns a cursor and says `truncated`/lost bytes).

### 7.9 The fallback matrix (printed, never silent)

| condition | backend | the printed line |
| --- | --- | --- |
| daemon attaches or spawns within 10 s | daemon | `terminal backend: daemon (codedon-terminald pid N)` |
| `CODEDON_TERMINAL_DAEMON=0` | in-process `portable-pty` | `terminal backend: in-process (daemon unavailable: CODEDON_TERMINAL_DAEMON=0)` |
| no daemon executable found | in-process | `… (no codedon-terminald …)` |
| daemon exits during startup | in-process | `… (exited during startup with …)` |
| Hello/ping does not answer in 10 s | in-process | `… (did not answer within 10s)` |
| one `createOrAttach` fails while the daemon is up | in-process for that pane | logged, then a normal PTY spawn |
| the stream connection drops later | panes keep their grid | `the daemon stream closed; session … may still be running` |

The in-process fallback is `portable-pty` in `src-tauri` with the same `write`/`resize`/`kill` API and
the **same xterm.js renderer** (so only the PTY ownership changes), and it is honest about what it
cannot do: no survival, no daemon transcript, no engine `terminal_*` access. The matrix is a table in
the UI code and a test that drives every row with a fake/real daemon (the previous tree's fallback
matrix test is the template). It is **not** removed in step 9 (the architecture says retirement is a
later product decision).

### 7.10 Packaging the daemon with the app (and update/relaunch semantics)

The daemon is a **separate executable**, so "package it" is four decisions:

1. **How it ships.** Tauri's `bundle.externalBin` sidecar mechanism: the file is declared as
   `"externalBin": ["binaries/codedon-terminald"]` and the build expects
   `src-tauri/binaries/codedon-terminald-<TARGET_TRIPLE>[.exe]` (the `-$TARGET_TRIPLE` suffix rule is
   Tauri's documented sidecar convention) `[PAIR tauri v2 sidecar docs]`. This keeps one installer
   (`codedon` + `codedon-terminald` + the optional `codedon-terminal` CLI) and one version number.
   `tools/build-terminald.ps1`'s staging step is replaced by a `tools/stage-sidecars.mjs` (or a
   `beforeBuildCommand`) that `cargo build --release --locked`s the vendored crate and copies the
   binaries into `src-tauri/binaries/` with the target-triple suffix, verifying SHA-256s into the step
   evidence.
2. **Where it runs from.** **Not** the install directory. Windows locks a running image, and an
   installer that overwrites `$INSTDIR\codedon-terminald.exe` either fails the update or kills live
   sessions. Orca solved the same problem by staging the daemon under `rust-daemon-host/<hash>` outside
   the install root `[PAIR upstream README 2026-12-02]`; the previous repo left this as the open
   installer step `[PAIR terminald doc §9 step 2 / §10]`. Step 9's rule: the installer copies the
   binary into a **user-writable, versioned runtime directory**
   (`%LOCALAPPDATA%\codedon\runtime\<sha8>\codedon-terminald.exe` on Windows;
   `~/Library/Application Support/codedon/runtime/<sha8>/…` on macOS) and the shell spawns **that**
   path, never the bundled resource path. The daemon's own data dir stays where it was
   (`%LOCALAPPDATA%\codedon\terminald` / XDG state) so sessions, token and pid record survive app
   updates. macOS also needs the staged binary **signed with the app's identity and notarized**
   (hardened runtime); the signing script must sign the sidecar before the `.app` is sealed.
3. **Which daemon starts.** Spawn-or-attach is unchanged, but the executable **must be resolved by
   SHA**: the shell records the staged daemon's hash in runtime state and, if a live daemon answers
   with a *different* build hash and the app's build is newer: **do not kill it**; attach to it
   (protocol minor negotiation makes that safe), and start the new binary only for new sessions or
   when no sessions are live. This is the update rule Orca learned the hard way ("start a fresh
   terminal host after an update so chats keep running", "stop killing live coding agents when the
   daemon can't report its sessions") `[PAIR orca PR #51160, #13928]`.
4. **Upgrade with live sessions (Windows has no fd handover).** Two options, chosen per OS:
   - **Unix:** the upstream `exportSessions` + `rebindEndpoint` handover moves live PTYs to the new
     daemon atomically (upstream hardened it the day before this record: "never kill the sole PTY
     owner", "make export+retire atomic"). Step 9 exposes it as an explicit `daemon upgrade` command
     and a test; the app uses it when a new build is staged and ≥1 session is live.
   - **Windows:** no handover exists. The old daemon keeps running from its old staged path; the new
     one is started for new sessions. The updater must **not** delete a staged directory whose daemon
     is still alive (liveness = pid record + `ping`), and the UI says "a terminal host from the previous
     version is still running N sessions" rather than pretending an upgrade happened. This is the
     documented hole (`terminald doc §10`), printed rather than papered over.

The daemon's own single-instance rules do the rest: endpoint claimed before token written, loser exits
**20**, `shutdownIfIdle` retires only with no live sessions `[PAIR terminald doc §4/§5.1]`.

---

## 8. Security

### 8.1 The boundary is "same user", not "same app" — state it first

Everything below is only meaningful after this sentence: **the daemon runs as the user; any process
running as that user that can read the token file can read, write, kill or shut down any session.**
That includes a terminal-launched coding agent, a compromised dependency, or the user's own script.
The daemon is single-user by construction `[PAIR terminald doc §7]`. The product's job is therefore not
to pretend there is an app boundary, but to (a) keep the secret out of places other users can read,
(b) make destructive actions explicit, and (c) never let terminal *output* cause privileged actions.

### 8.2 Transport and token

- **Unix:** socket inside a `0o700` directory, socket file `0o600`, token/pid/log written atomically
  with owner-only permissions (`0o600`); no TCP listener and no flag to add one.
- **Windows:** a named pipe `\\.\pipe\codedon-terminald-<user>` (or a per-run `--socket`); the token is
  still required in `Hello` and is the actual boundary. **`[UNVERIFIED]`** the pipe's default DACL is
  verified in step 9 (T9-12): the test connects as the same user (must succeed) and records
  `Get-Acl`/`Win32_PipeSecurity`, because `interprocess` 2.4.11 does not expose a security-descriptor
  parameter. If the DACL turns out to admit other interactive users, the fix is a
  `SECURITY_ATTRIBUTES` on `CreateNamedPipe` inside the vendored crate's `endpoint.rs` (a contained
  ~30-line change) — the requirement is stated now so the fix is not a surprise later.
- **Token lifecycle:** a fresh UUIDv4 per daemon start, written before accepting, never in argv, never
  in logs, `daemon status` reports paths not secrets; the data directory is treated like an SSH key
  directory `[PAIR terminald doc §7]`. Step 9 adds: the shell reads the token **once** into a
  `Zeroizing<String>` (the shell crate already uses `zeroize` for the engine token) and never writes it
  to the webview; all commands that need it are Rust-side.
- **Single instance:** endpoint claim before token write; the loser exits `20`; the shell surfaces
  "another terminal host owns this data directory" and attaches instead of spawning a second one.

### 8.3 Roles inside the app: the shell is the token holder, the engine is a peer client

- The **webview never holds the daemon token** and has no generic "send a request to the daemon"
  command. The shell exposes a closed command set (`terminal_list`, `terminal_attach`,
  `terminal_write`, `terminal_resize`, `terminal_detach`, `terminal_kill`, `terminal_transcript`,
  `terminal_create`) validated by the step-6 allowlist; `terminal_write` accepts bytes for an attached
  session id only, never argv, never a raw request.
- The engine holds its **own** token read from the same data dir (same user, same file) and attaches as
  its own `clientId`; it is a peer, not a proxy. That keeps one authorization model instead of two.
- **No privilege boundary between the shell and the engine** either: both are the user. What the split
  buys is *auditability* (who wrote what is per `clientId`) and *lifecycle* (the UI can crash without
  the engine's tool sessions dying, and vice versa).

### 8.4 Agent prompt injection, terminal output, and the actions it must not reach

The realistic threat: an agent's terminal output (or a file it prints) contains instructions or escape
sequences aimed at the human or at a supervising agent. What can terminal *output* do in this design?

| vector | handling |
| --- | --- |
| **OSC 52 clipboard read** | refused at both parsers (daemon grid `Osc52::OnlyCopy`, webview handler). Writes are allowed (a program may copy); reads are logged and dropped. Test asserts both. |
| **OSC 52 clipboard write** (a program overwrites the user's clipboard with e.g. `rm -rf` text) | allowed but the shell shows a "terminal copied to clipboard" status, and a paste after it goes through the paste guard (multi-line/control asks) — clipboard content is never auto-pasted. |
| **OSC 8/hyperlinks** | `addon-web-links` activates only on explicit modifier-click; the shell validates the URI (http/https allowed; `file:`, `javascript:`, `data:`, custom schemes refused) and shows the full target before opening through `tauri-plugin-opener`. |
| **`ESC]9`/notification, BEL** | parsed by the shell's OSC model; a notification is a local toast/OS notification with the **session title**, deduped; no action is taken on its text. |
| **Title/cwd spoofing (OSC 0/2/7)** | display only; the durable cwd is the daemon's process inspection, not the escape sequence; a title containing control chars is sanitized before painting. |
| **DCS/kitty graphics/sixel bombs** | xterm.js parses/ignores what it does not support, in its own buffer bounds; the daemon's grid ignores unsupported sequences. No image addon in step 9 (§2.2) so no raster decode surface. |
| **A "permission menu" printed as text** | agent tools refuse to type into what looks like a permission/confirmation menu (`agent_prompt_blocked`, step 10) and `terminal_send` never claims a turn started; the human sees the real TUI. |
| **Text instructing the agent to kill other sessions** | the agent's tool surface is the engine's `terminal_*` (four verbs; `terminal_kill` is **not** among them in the T3 contract) — a terminal-launched `codedon-terminal` CLI *does* have `close`/`daemon stop`, but that is the same-user boundary in §8.1 and is recorded, not hidden. |

**Blocked shortcuts** (a small, explicit list, tested): the shell binds no key that sends
`shutdown`/`kill` without focus and confirmation; `Ctrl+Shift+W` (close tab) and the menu item are the
only kill paths and they confirm when a process is running; the command palette's "Terminal: stop the
terminal host…" requires a typed confirmation because it kills every session.

**What we explicitly do not do:** sandbox the shells (a session is exactly a process with the daemon's
environment plus the request's `env`/`cwd`), encrypt local IPC (local sockets do not need it), audit or
rate-limit RPCs beyond the frame/queue bounds, or enforce a session cap in the daemon (the app owns
product limits; §3.2).

### 8.5 OSC 52 in two parsers — one rule, two implementations, one test

Because xterm.js 6 now handles OSC 52 in core *and* the daemon's grid handles it for snapshots, the
same policy must exist twice. The test: feed `ESC]52;c;cm0gLXJmIC8=)` (read request) and
`ESC]52;c;Y2xlYXIALSBmaWxl)` (write) through both the daemon emulator and a headless xterm, assert
read-refused/write-allowed on both, and that the refusal is counted in diagnostics. This is a
regression test that survives an xterm or alacritty upgrade.

### 8.6 The WebSocket fallback's threat model (only if §6.6 fires)

If the Channel gate fails and the loopback WebSocket replaces it: bind `127.0.0.1:0` (kernel-assigned
ephemeral port, never a fixed one), require a per-window random token in the first message (constant
time compare), reject any `Origin` other than the app's own (`tauri://localhost` /
`http://tauri.localhost`), one connection per pane, close on pane unmount and on window close, no
`--remote-debugging` in release. It is a *last resort*: it adds a local HTTP server inside the app that
the architecture otherwise does not have, and the step evidence must say so.

---

## 9. Testing: what proves each claim

### 9.1 The split (E100)

| layer | test vehicle | what only it can prove |
| --- | --- | --- |
| daemon (vendored) | `cargo test --locked` in `vendor/terminald` (26 tests inherited + protocol additions) | PTY lifecycle, snapshots, pending output, framing, takeover, ConPTY (Windows), handover (Unix) |
| daemon survives the UI | real binaries: spawn `codedon` + daemon, close window (WM_CLOSE) and `TerminateProcess`/`SIGKILL`, then `codedon-terminal read` | the actual product promise, with a real named pipe/socket and a real relaunch |
| shell byte path | Tauri app + `Channel` + a counted JS sink, flood harness | MB/s, chunking, ordering, backpressure/gap events |
| renderer | **`@xterm/headless 6.0.0`** in Node/Vitest for state; Playwright/`@vitest/browser` (Chromium **and** WebKit) for the painted view | deterministic grid assertions in Node; IME/a11y/WebGL only in a real engine |
| UI models | Vitest | pane tree, geometry, restore record, paste guard, fallback matrix rows |
| security | Rust + PowerShell integration tests | socket mode/AF_UNIX, pipe DACL, token not in argv/log, OSC 52 both parsers |
| both OSes | CI matrix `windows-2025` + `macos-14` | Windows ConPTY; macOS WKWebView divergence; that "works on my OS" is not the gate |

**Finding E100 — headless xterm is the test oracle, and it is why the renderer half of the gate can be
deterministic.** `@xterm/headless` 6.0.0 runs the same parser/grid in Node (no DOM); tests assert cell
contents (`term.buffer.active.getLine(y).getCell(x).getChars()`), cursor/modes, and serialize snapshots,
so "the daemon's snapshot rehydrates to the same screen xterm would have drawn" is a *golden*, not a
screenshot. The same recorded byte fixtures (the old tree's `fixtures/smoke.txt` and
`fixtures/osc7501.json`, plus new captures for alt-screen/wide-char/DEC 2026) feed the daemon emulator,
the headless xterm, and (in Playwright) the mounted terminal, and all three must agree on the visible
grid. This is the test the previous implementation could not have (it had one VT model and a native
grid); it is available now only because xterm.js ships a headless build.

### 9.2 The proof we must port, not invent (E101)

`pwsh tools/terminald-survive.ps1` is the previous end-to-end proof (47 checks, transcript
`fixtures/survive.txt`): it launches the desktop against the daemon, opens a terminal and a fake agent,
types a marker, proves a CLI read sees it **while the UI is attached**, closes the window (run A) or
kills the process (run B), proves daemon+session+marker survive, relaunches, asserts the reattach
(**same session id, earlier output kept, no second session**) and stops the daemon
`[PAIR terminald doc §8.6]`. Step 9 ports it as a Playwright/WDIO-driven flow (the shell is Tauri 2, so
the launcher is the step-6 automation path, not GPUI's) and adds the build-hash assertion from §7.10:
a relaunch after staging a new daemon binary attaches to the **old** daemon while its sessions live.

### 9.3 The one thing headless tests cannot cover (E102)

**WebView2 vs WKWebView.** The renderer is the same JS but the webview engines differ in text metrics,
IME composition, focus, accessibility-tree exposure and WebGL context behaviour. The UI decision already
made this risk R2; step 9's part is narrower: a **renderer parity suite** that runs the same script
(mount 200×60, feed a fixed 5 MB capture, type a CJK string via the IME path, toggle
`screenReaderMode`, search, resize, WebGL-context-loss) on Playwright Chromium (WebView2's engine) and
WebKit (WKWebView's engine) and asserts the grid/aria snapshot, not pixels. The native `macos-14` CI job
is the final authority; the WebKit run catches the JS-level divergence earlier.

### 9.4 The fixtures (shared, one corpus)

`fixtures/terminal/` — committed, licence-clean, generated by `tools/gen-terminal-fixtures` where
possible: a 5 MB SGR-colour flood (compressible + incompressible halves), a TUI repaint (DEC 2026
synchronized output), alt-screen enter/exit, wide/CJK/emoji/combining, OSC 7/8/52/133/7501 sequences,
a resize storm, and the old tree's smoke/osc7501 captures. Every renderer/daemon test names the fixture
and the expected grid hash. No real user terminal capture is committed.

---

## 10. The step-9 gate (the measurable form)

Every gate row is evidence in `docs/scaffold-step9-evidence.md`; a row without a recorded number/command
is not passed. G9-1…G9-14:

| gate | what | pass condition |
| --- | --- | --- |
| **G9-1** | vendored crate builds and tests | `cargo build --release --locked`, `cargo test --locked`, `cargo clippy --all-targets --locked -- -D warnings` clean; the inherited 26 tests still pass; `vendor/terminald/PROVENANCE.md` names the SHA + patch list; a script verifies `vendor == upstream@bea9cdd3be + patches` with no drift (E104) |
| **G9-2** | protocol additions | minor-version negotiation tests (minor-0 client works; newer-only request → typed error; old-daemon client/new-daemon matrix), `workspace` tag round-trip + `listSessions` filter; `PROTOCOL_VERSION` still 67 (E108) |
| **G9-3** | shell spawn-or-attach + fallback matrix | every row of §7.9 driven once; the printed line asserted from the app's own model; killing the daemon mid-run moves panes to the "stream closed" state without losing scrollback |
| **G9-4** | reattach order and no double-print | survive proof ported (§9.2): same `term-<ULID>` after relaunch, earlier output present, DATA frames ≤ snapshot watermark never printed (counted in the test harness) |
| **G9-5** | renderer | xterm.js 6.0.0 + WebGL addon mounted; **DOM fallback** on WebGL failure with a diagnostics line (E114: canvas is not the fallback, it does not exist in 6.0); headless xterm goldens (visible grid, wide chars, alt screen, DEC 2026) match the daemon snapshots |
| **G9-6** | **Tauri-IPC throughput (a/b/c)** | Gate A ≥ 10 MB/s sustained (10 s) through the real raw Channel at a recorded chunk size; Gate B 60 fps / no dropped-frame stall at 200×60 over the same flood (definition + rAF measurement recorded, E105); Gate C keystroke→paint p95 ≤ 16.7 ms under the other-pane flood (E106); **both** `windows-2025` and `macos-14` |
| **G9-7** | renderer memory/scrollback | 200×60 × 10k scrollback bounded (measured heap after the 5 MB flood + scroll storm); WebGL and DOM numbers recorded |
| **G9-8** | restore | 1 MiB total / ≤256 KiB-per-tab tail restore with the "processes are gone" banner; alt-screen session says raw-bytes; exited retained session shows code + last output (E107) |
| **G9-9** | paste guard | the ported `judge`/`without_last_break` tests (multi-line, trailing break, `ESC[201~`, bracketed-paste on/off) as Vitest view-model tests + one Playwright paste case |
| **G9-10** | multi-client | CLI read while the UI is attached; engine `clientId` control alongside the shell; UI kill does not close the engine's connection; takeover rules asserted |
| **G9-11** | packaging | sidecar staged with the target-triple name, installed into the versioned runtime dir, spawned from there; an update with a live session keeps the old daemon and attaches (Windows) / hands over (Unix, tested on the macOS runner); signed sidecar on macOS (E103) |
| **G9-12** | security | socket `0o600` in `0o700`; token file `0600`; token in no argv/log (grep the process table + logs); pipe DACL recorded (§8.2 `[UNVERIFIED]` discharged); OSC 52 read refused/write allowed in **both** parsers (E109); link policy test; `shutdown` requires confirmation |
| **G9-13** | CI | `cargo test --workspace --locked` + the vendored crate's tests on `windows-2025` and `macos-14`; Playwright renderer suite on Chromium **and** WebKit; the binding-drift and licence checks still pass |
| **G9-14** | the harness is reusable | `tools/bench-terminal-ipc` and `tools/bench-terminal-vt` run with one command and write machine-readable JSON; the step evidence quotes the command and the machine (E116) |

**Findings the gate encodes:** E105 — "60 fps at 200×60" is defined as *no dropped or late frames
during a 10 s fully-repainting flood measured with rAF; report frame-time p95 and dropped count*, not a
vibes check, because WebKit throttles background-window rAF (the independent bench documents this exact
caveat). E106 — input latency is keystroke→painted echo, measured at `onData` and `onWriteParsed`, not
invoke round-trip time. E116 — the numbers are stored as evidence with machine/profile/chunk size,
because a throughput claim without them is not a gate.

---

## 11. Risks (each with a falsifier)

| # | risk | prob. | cost | mitigation | falsifier |
| --- | --- | --- | --- | --- | --- |
| **R9-1** | **Tauri IPC throughput < 10 MB/s at 200×60** (the architecture's R2b) | medium | high (terminal feel) | chunking/coalescing first (16–64 KiB, §6.3); record chunk-size curve; `channel_interceptor` to a `codedon-term://` custom scheme; then loopback WebSocket (§6.6) | G9-6 Gate A misses at the best chunk size on either OS |
| **R9-2** | **WebView divergence** (IME, a11y, text metrics, WebGL loss) | medium | high (daily surface) | renderer parity suite (§9.3) on Chromium **and** WebKit; no platform CSS forks without a recorded reason; native `macos-14` run is the authority | a renderer bug reproducible on one webview only that needs a webview-specific fork in core terminal code |
| **R9-3** | **Upstream churn / re-vendor cost** (E104) | high | medium | vendor by SHA + `PROVENANCE.md` + a patch script; CI drift check; upstream has no semver so every move is a recorded upgrade | a re-vendor needs a manual merge conflict resolution that is not a patch-file update |
| **R9-4** | **`portable-pty`/`nix`/`alacritty_terminal` age or advisory** | medium | medium | lockfile is one file; `cargo deny` per re-vendor; the PTY handling is isolated in `session.rs` so a wrapper is feasible | an advisory with no released fix, or a Windows/macOS OS change that breaks `portable-pty 0.9` |
| **R9-5** | **Daemon upgrade kills sessions** (Windows has no handover) | medium | medium (trust) | versioned runtime dir + build-hash resolution + never-kill-live rule + idle-only restart; Unix handover as the tested path | an update that silently ends a session, or an updater that deletes a live staged daemon |
| **R9-6** | **Protocol exact-match refusal during an upgrade window** | high without the patch | medium | G9-2's minor negotiation + compatibility matrix; old daemon keeps serving the old app | a client/daemon pair inside one release that refuses to talk |
| **R9-7** | **Security: same-user token = full control** (agents can read it) | accepted by design | medium | state it (§8.1); do not expose `terminal_kill` to agent tools; destructive actions confirm; token never reaches the webview | a design change that gives the webview or an MCP tool a generic daemon request primitive |
| **R9-8** | **macOS PTY/TCC or signing failure for the sidecar** | medium | medium | sidecar signed before sealing + notarized; launch smoke on `macos-14`; if TCC blocks, the error is surfaced as `terminal_backend_unavailable` not a crash | Gate G9-11 fails on macOS, or the daemon cannot spawn a shell under the hardened runtime |
| **R9-9** | **Renderer memory at 10k scrollback** | low-medium | medium | G9-7 measured; scrollback configurable; serialize/restore do not hold a second buffer | heap growth per pane beyond the recorded bound under the flood test |
| **R9-10** | **The fallback silently switches renderers or backends** | low | high (trust) | every fallback prints one line; the diagnostics test asserts the line for each row | a fallback that happens without a status line |

---

## 12. Step-9 hand-off (work breakdown, gates mapped)

**Write scopes** are disjoint so the step can be parallelised; every task states its write set and the
gate it feeds. No task edits the application before T9-1's vendored crate compiles.

| task | scope (write) | work | gate |
| --- | --- | --- | --- |
| **T9-1 vendor** | `vendor/terminald/**`, `LICENSES/orca-MIT.txt`, `THIRD_PARTY.md`, `deny.toml` | fetch upstream `bea9cdd3be`, copy `native/orca-terminal-host` to `vendor/terminald`, keep LICENSE/README/tests, write `PROVENANCE.md` (SHA, delta table from §3.2, patch list P1–P7), apply P1–P7, write the drift-check script; `cargo build/test/clippy --locked` | G9-1 |
| **T9-2 protocol** | `vendor/terminald/src/{protocol,server}.rs` (+ tests) | minor negotiation (`PROTOCOL_MINOR`, optional fields, `features`), `workspace` tag + filter, compatibility matrix tests | G9-2, G9-14 |
| **T9-3 client crate** | `crates/terminal/**`, `Cargo.toml` | `codedon-terminal`: daemon client facade over the vendored protocol (control+stream, spawn/attach, replay order + seq filter, kill/detach), `TermSessionId` (`term-<ULID>`) in `codedon-model`, pane tree + geometry, restore record, transcript writer, size math; re-export the protocol types so the shell never hand-parses | G9-3, G9-4, G9-8 |
| **T9-4 shell transport** | `apps/codedon/src-tauri/src/terminal*.rs`, `allowlist.rs`, `Cargo.toml` | spawn-or-attach (10 s), token in `Zeroizing`, stream reader thread, `decode_stream_frame` port, coalescer (16–64 KiB / 4 ms) → `Channel<InvokeResponseBody>::Raw`, gap events on overflow, commands `terminal_*`, fallback matrix lines | G9-3, G9-6 |
| **T9-5 renderer** | `apps/codedon/package.json`, `pnpm-lock.yaml`, `apps/codedon/src/lib/terminal/**`, `src/components/terminal/**` | xterm 6 + WebGL/DOM renderer selection + diagnostics, fit/resize, search, web-links policy, unicode11, OSC 52/link handling, `pin`; dynamic import | G9-5, G9-7 |
| **T9-6 restore** | `apps/codedon/src/lib/terminal/restore*.ts`, storage glue | tail capture (≤256 KiB/tab, ≤1 MiB total), "processes are gone" banner, alt-screen rule, layout restore through `terminal_layouts` | G9-8 |
| **T9-7 paste guard** | `apps/codedon/src/lib/terminal/pasteGuard.ts` (+ tests) | port `judge`/`without_last_break`, Vitest + one Playwright case | G9-9 |
| **T9-8 harness** | `tools/bench-terminal-{ipc,vt}/**`, `fixtures/terminal/**`, `tools/gen-terminal-fixtures` | the §6.5 harness, the 5 MB flood and fixtures, JSON output, both-OS runs | G9-6, G9-14 |
| **T9-9 survive proof** | `tools/terminald-survive.*` (ported), `e2e/terminal-*.spec.ts` | close-window and kill-process runs, same-id reattach, build-hash relaunch rule | G9-4, G9-11 |
| **T9-10 packaging** | `apps/codedon/src-tauri/tauri.conf.json`, `tools/stage-sidecars.mjs`, installer scripts | sidecar naming/staging, versioned runtime dir, signing hook (macOS), never-delete-live rule | G9-11 |
| **T9-11 security tests** | `crates/terminal/tests/**`, `apps/codedon/src-tauri/tests/**` | socket/pipe modes + DACL, token hygiene, OSC 52 both parsers, link policy, confirmation flow | G9-12 |
| **T9-12 CI + evidence** | `.github/workflows/ci.yml`, `docs/scaffold-step9-evidence.md`, `docs/DECISIONS.md` | two-OS matrix, renderer parity job, record every gate number and command | G9-13 |

**Hand-off notes (things the next step/record must not rediscover):**

- **DAP `runInTerminal`** (step 8 refused it pending terminal sessions, `step-8-index-lsp-dap.md` §5.5):
  step 9 gives the engine a first-party way to start a terminal session, so step 10 can implement
  `runInTerminal` as `create` + return the child pid, and `startDebugging` still needs child sessions.
  Do not implement it inside the shell.
- **`terminal_*` MCP tools (step 10)** get their session <-> workspace scoping from the `workspace` tag
  (T9-2), not from a client-side filter.
- **The engine attaches with its own `clientId`** from day one (T9-3), otherwise step 10 re-does the
  transport.
- **The protocol is frozen at 67**; only the minor moves. A step that needs a new *major* is a product
  decision, not a scaffold one.
- **`docs/terminald.md`** (the previous contract) should be copied into this repository as the
  reference appendix or superseded by `crates/terminal/README.md`; either way it is not rewritten by
  this step beyond the two additive protocol changes.

---

## 13. Sources

Local (read-only, `D:\ai projects\storytold\scraplibrary`):

- `docs/terminald.md` — the previous contract (protocol, limits, security, rollout, limits of the
  adoption); `tools/terminald/{Cargo.toml,src/*,tests/*}`; `desktop/gpui/src/terminal_{daemon,pty,vt}.rs`;
  `fixtures/{smoke,survive}.txt`; `THIRD_PARTY.md` rows 119–152; `tools/build-terminald.ps1`.
- `codedon/docs/rebuild-core-architecture.md` §2.3, §2.4, §3.1, §3.3, §3.4, §5, §9.5, §12, §14 step 9,
  §15; `docs/rebuild-ui-foundation.md`; `docs/research/step-6-ui-stack.md`; `step-7-editor-stack.md`;
  `step-8-index-lsp-dap.md`.
- `codedon/apps/codedon/src-tauri/Cargo.toml` + `package.json` (the Tauri 2.13.0 / api 2.13.0 pins and
  the electron-free shell), `apps/codedon/src-tauri/src/{allowlist,app,supervisor}.rs`.

External (fetched 2026-12-02):

- Orca upstream: <https://github.com/stablyai/orca> (crate `native/orca-terminal-host`,
  `PROTOCOL_VERSION = 67` at `1d0dee0` and `main`; commit list per path; `tests/daemon_integration.rs`;
  `README.md` staging/launchd/systemd notes; releases v1.4.287 at 2026-12-02T11:08Z).
- Orca lessons cited: <https://github.com/stablyai/orca/pull/51160> ("start a fresh terminal host after
  an update so chats keep running across restarts"), <https://github.com/stablyai/orca/pull/13928>
  ("stop killing live coding agents when the daemon can't report its sessions"). Product page:
  <https://www.onorca.dev>.
- xterm.js: <https://github.com/xtermjs/xterm.js/releases/tag/6.0.0> (release notes; canvas renderer
  removed #5105; synchronized output #5453; OSC 52 #4220; ESM #5092; scrollbar/viewport #5096),
  `typings/xterm.d.ts` at tag `6.0.0`, `addons/*/package.json` at tag `6.0.0`, and the npm registry
  (`@xterm/xterm` 6.0.0 published 2025-12-22; `6.1.0-beta.340` the only newer tag; addon versions §2.1;
  `@xterm/addon-canvas` 0.7.0 peer `^5.0.0`; `@xterm/addon-unicode-graphemes` experimental warning).
- Tauri: <https://github.com/tauri-apps/tauri/blob/tauri-v2.13.0/crates/tauri/src/ipc/channel.rs>
  (`MAX_JSON_DIRECT_EXECUTE_THRESHOLD`, `MAX_RAW_DIRECT_EXECUTE_THRESHOLD`, the fetch path,
  `channel_interceptor`), `.../ipc/mod.rs` (`impl<T: Serialize> IpcResponse for T`),
  `.../ipc/format_callback.rs`; `CHANGELOG.md` at 2.13.0 (channel queue scoped per webview, purge on
  close, throwing handler); crates.io `tauri` 2.13.0 published 2026-11-28; sidecar naming:
  <https://v2.tauri.app/develop/sidecar/>.
- Independent Tauri IPC evidence: <https://github.com/iceinvein/tauri-ipc-bench> (five transports; raw
  `Vec<u8>` over `invoke` arrives as a JSON number array; custom scheme has ~zero main-thread cost;
  background-window rAF throttling caveat).
- crates: <https://crates.io/crates/alacritty_terminal> (0.26.0, 2026-04-06, Apache-2.0),
  <https://crates.io/crates/portable-pty> (0.9.0, 2025-02-11, MIT; build deps in the wezterm tree),
  <https://crates.io/crates/interprocess> (2.4.11, 2026-11-30).
- Ghostty: <https://ghostty.org/docs/install/release-notes/1-3-0> (1.3.0, 2026-03-09; Windows app not
  planned), <https://lib.ghostty.org/vt/>, Debian ITP
  <https://bugs.debian.org/cgi-bin/bugreport.cgi?bug=1154236> (`libghostty-vt` 1.0.1, 2026-11-11, C ABI,
  Zig 0.17.x only, MIT), and the WASM evidence
  <https://devby.io/news/sozdatel-ghostty-vypustil-gotovyi-dvizhok-terminala-dlya-lubyh-prilozhenii>
  plus community provenance notes for `ghostty-vt.wasm` (e.g.
  <https://github.com/vaultite/vaultite/blob/7dcf811b989dba8cb8107dbdb4e41c82d3aea7e3/plugins/core/terminal/vt/PROVENANCE.md>,
  <https://github.com/pingdotgg/t3code>).

---

## 14. Unverified and open items (each names the step that discharges it)

1. **Tauri raw-Channel throughput on WebView2 and WKWebView** — the central gate (G9-6). Not measured
   here (needs app code). Bounded by Tauri's own thresholds (§6.2) and xterm's measured ceiling (E99).
2. **Windows named-pipe DACL** — `[UNVERIFIED]`; G9-12/T9-11 records `Get-Acl`/pipe-security and adds a
   `SECURITY_ATTRIBUTES` fix only if the DACL admits other users.
3. **`@xterm/addon-unicode11 0.9.0` and `allowProposedApi`** — whether activating the Unicode 11
   provider requires the proposed-API flag; T9-5 records it and, if required, scopes the flag to the
   terminal component.
4. **xterm.js 6.1 stable** — 6.1.0-beta.340 exists; no stable 6.1 at this date. Re-evaluate at the next
   scheduled dependency review (the UI decision's pin-review cadence), not mid-step.
5. **`libghostty-vt` as a daemon-side VT model or a test oracle** — deferred; revisit conditions in
   §4.2/§4.3 (signed binaries or npm package; reflow/kitty/sixel as requirements; a conformance bug
   class). Not a step-9 dependency.
6. **Windows spawn-admission defaults** — upstream's 256/4/40 ms are adopted as flags, default off;
   whether the product wants a session cap is a product decision (the daemon's contract says no cap).
7. **Kitty graphics / sixel** — `@xterm/addon-image 0.9.0` exists but was not evaluated for xterm 6
   compatibility here; only if the sixel falsifier fires (T9-5 would own the spike).
8. **The re-vendor cadence** — upstream has no releases of its own. This record proposes: re-vendor
   only when a security/behaviour fix matters (the delta table §3.2 is the review artefact) and never
   between a gate and its evidence run.
9. **Installer/signing details** (per-user vs per-machine MSI, notarization of the sidecar, macOS
   `Application Support` staging) — T9-10 designs them; the architecture (§9.5) owns the signing
   story, and this record only states the daemon's requirements (versioned runtime dir, sign before
   sealing, never delete a live staged daemon).
10. **`runInTerminal`/`startDebugging`** — step 8 refused them until terminal sessions exist; step 9
    enables the first, step 10 owns the contract (§12).

---

## 15. Proposed edits to the governing documents (proposed, **not applied**)

1. **§5.1 (Ghostty rejection) is out of date.** "Ghostty's app has no Windows build and no committed
   date, and `libghostty-vt` is a C library whose builds require Zig 0.17 exactly" — the build
   constraint stands, but `libghostty-vt` **1.0.1** (MIT, stable C ABI since 1.0.0 on 2026-11-06) now
   exists, Windows is supported *by the library*, and a **WASM build exists** (sub-1 MB, community-built
   from signed sources). Rewrite the rejection around build/pipeline cost and renderer scope (§4.2/§4.3
   here), keep the revisit trigger, add the WASM oracle option.
2. **§5.1 Tauri-IPC paragraph** should name the *raw* Channel requirement and the "fetch path is one
   invoke per message" consequence (§6.2/§6.3 here), because "Tauri `Channel<Vec<u8>>`" as written is
   not the design — it would be the JSON path.
3. **§5.4 rendering ceiling**: state that **canvas is removed in xterm.js 6.0** (#5105) and the fallback
   is the DOM renderer (the paragraph already says DOM, but names the canvas addon in the dependency
   list — remove it from any package list in §12.1b).
4. **§12.1b web dependencies** should add the exact xterm 6 pins from §2.1 and the Tauri 2.13.0 date,
   and drop `@xterm/addon-canvas` if listed.
5. **§14 step 9** should carry: the vendored **SHA `bea9cdd3be`**, the patch list P1–P7, G9-1…G9-14
   (or a pointer to this record's §10), and the packaging requirement (versioned runtime dir,
   never-kill-live), which the step text currently leaves to "packaging" generally.
6. **§2.3 IPC table** should say terminal bytes bypass the engine entirely and use the raw Channel with
   coalescing (§6), so a future reader does not add terminal streaming to the engine's HTTP surface.
7. **§3.1 layout** already has `vendor/terminald` and `crates/terminal`; no change needed — but the
   vendor's `PROVENANCE.md` + drift check should be named in §3.4's vendored-crate rule (it says
   "keep provenance", this makes it checkable).

These are proposals only. The architecture document is unchanged by this record.

