# Provenance — `vendor/terminald`

The durable terminal daemon is a **vendored** adaptation of Orca's `native/orca-terminal-host`
(MIT, Copyright (c) 2026 Lovecast Inc.), pinned to an exact upstream commit. This file is the audit
trail required by `docs/rebuild-core-architecture.md` §3.4 ("vendored crates keep their own
LICENSE, README, upstream tests and a provenance note") and by step-9 research §3.2/§3.3.

## Pin

| fact | value |
| --- | --- |
| upstream repository | <https://github.com/stablyai/orca> |
| upstream path | `native/orca-terminal-host` |
| upstream commit | **`bea9cdd3be`** (`bea9cdd3be…`, 2026-12-02T10:34Z — the newest commit touching the path at research time) |
| wire protocol | `PROTOCOL_VERSION = 67` (unchanged from the previously vendored `1d0dee0`) |
| upstream licence | MIT, Copyright (c) 2026 Lovecast Inc. → [`LICENSE`](LICENSE) and [`../../LICENSES/orca-MIT.txt`](../../LICENSES/orca-MIT.txt) |
| vendored package | `codedon-terminald` (lib `codedon_terminald`), binaries `codedon-terminald` and `codedon-terminal` |
| build | standalone crate with its own `Cargo.lock`; **not** a member of the root workspace |

### Why a newer commit than the previous repository used

The previous tree vendored `1d0dee03d8` (2026-12-01T23:05:01Z). Between that commit and `bea9cdd3be`
the upstream crate gained real fixes and two new modules, while the wire version stayed `67`:

| commit | what changed inside the crate |
| --- | --- |
| `b3fe973b7b` | Unix live handover export+retire is atomic; the sole PTY owner is never killed |
| `70ea3e3e9a` | default-on rollout held on macOS/Linux (launcher only) |
| `6d2418fc78` | platform durable-launch parity: `macos_login_watch.rs`, `spawn_admission.rs`, `cgroupUnit` pid-record field, `cancelAfterMs`, three launcher flags |
| `b034bc1d9d` | launchd label isolation; hardened Unix handover fences |
| `34dc2727fc` | **strip answered ConPTY startup queries** (a real behaviour fix in `session.rs`) |
| `bea9cdd3be` | Rust daemon/standalone-Bun release blockers |

Measured delta `git diff --no-index` at the two refs (crate only):

```
 10 files changed, 1285 insertions(+), 144 deletions(-)
 README.md                  |   5 +-
 src/cli.rs                 |  17 +-
 src/endpoint.rs            |   2 +
 src/macos_login_watch.rs   | 284 +++++ (new)
 src/main.rs                |  33 +-
 src/protocol.rs            |   4 +
 src/server.rs              | 598 ++++++++++++++++++++++----
 src/session.rs             |  96 ++--
 src/spawn_admission.rs     | 297 +++++ (new)
 tests/daemon_integration.rs|  93 ++++
```

## codedon patches re-applied on top (P1–P7)

The vendored tree is upstream@`bea9cdd3be` **plus** the previous repository's additive coding
patches, re-applied by a three-way merge against `1d0dee0` and then extended:

| patch | files | what and why it is codedon's |
| --- | --- | --- |
| **P1** library facade | `src/lib.rs`, `src/main.rs` | The upstream crate is binary-only. The library target exists so the daemon, the operator client (`src/bin/codedon-terminal.rs`), `crates/terminal` and the shell share **one** implementation of endpoint, framing and protocol. `main.rs` now uses `codedon_terminald::*` instead of private `mod`s. |
| **P2** operator client | `src/bin/codedon-terminal.rs` (+4 unit tests) | The operator/agent CLI (`daemon start|stop|status`, `list`, `create`, `read`, `send`, `wait`, `close`, `--json`). Upstream has no client; this is the surface `docs/terminald.md` §6 describes. |
| **P3** platform defaults | `src/cli.rs` | `--data-dir`, `$CODEDON_TERMINALD_HOME`, `%LOCALAPPDATA%\codedon\terminald`, XDG state, `terminald.token|pid.json|log`, and `$CODEDON_TERMINALD_SOCKET`. Upstream requires every path on argv because Orca's app always named them. |
| **P4** OSC 7501 | `src/emulator.rs`, `src/protocol.rs` (+3 tests, `fixtures/osc7501.json`) | The agent self-declared status (`working`/`blocked`/`idle`/`done`), `SessionInfo.declaredStatus`/`statusSource`, and the "unknown is silence, never a guess" rule. |
| **P5** transcript | `src/session.rs`, `src/protocol.rs`, `src/server.rs` (+2 tests) | Bounded 1 MiB raw recording with start/end facts and `getTranscript`; `altScreenSeen` is the fidelity caveat. |
| **P6** endpoint helper | `src/endpoint.rs`, `src/protocol.rs`, `src/main.rs` | `connect_endpoint`, `Deserialize` on the pid record, and the record's `endpoint`/`tokenPath` so a client that knows only the data directory finds a daemon started with non-default paths. |
| **P7** protocol minor + workspace tag | `src/protocol.rs`, `src/server.rs`, `src/session.rs`, `src/bin/codedon-terminal.rs` (+7 tests) | **New in the rebuild.** `PROTOCOL_MINOR = 3` (generation stays 67), optional `protocolMinor` on Hello/HelloResponse, a closed feature vocabulary (`exit-retention`, `transcript`, `declared-status`, `workspace-tag`, `cancel-after-ms`), typed `unsupported_in_protocol_minor` errors, and the `workspace: ws-…` session tag with a `listSessions` filter (`includeUntagged` defaults off). |

The upstream `spawn_admission` defaults (256 host terminals / 4 concurrent spawns / 40 ms burst) are
**adopted as flags, default off**: the daemon's documented contract is "no session cap in the
daemon; the app layer owns product limits", so enforcing a silent cap would be a behaviour change.
`--spawn-admission enforce` turns it on.

### Renames applied to the vendored copy

`orca-terminal-host` → `codedon-terminald`, `ORCA_*` → `CODEDON_*`, thread names
`codedon-terminald-*`, `orca.dev`/`Orca Test Title` in fixtures → codedon equivalents. Every copied
file carries the header `// Adapted from Orca (MIT), native/orca-terminal-host, commit bea9cdd3be.`
and the copyright line, except the files that upstream never had (which carry the same header).

## Upstream files kept verbatim

- `tests/daemon_integration.rs` — upstream's Unix lifecycle/torture/handover tests and the Windows
  named-pipe/ConPTY tests, plus codedon's added protocol-minor/workspace test. 3 Windows tests run
  here; the Unix tests are `#[cfg(unix)]` and run in the macOS CI job.
- `README.md` — rewritten for codedon (the upstream one describes Orca's launcher staging); the
  upstream file is preserved in the commit this crate was taken from.
- `.cargo/config.toml` — the upstream static-CRT / `DEPENDENTLOADFLAG` MSVC release hardening.

## Drift check

`tools/verify-terminald-vendor.ps1` verifies that the pinned upstream tree (fetched from GitHub at
`bea9cdd3be`) plus the P1–P7 patch set produces this directory, ignoring the vendored-copy renames
and this file set. A re-vendor is an explicit act: fetch the new SHA, re-run the script, record the
delta table above, and re-run every gate in `docs/scaffold-step9-evidence.md`.

## Licences in the dependency closure

The crate's own graph (`Cargo.lock`) is dominated by MIT / Apache-2.0: `alacritty_terminal` 0.26
(Apache-2.0), `portable-pty` 0.9 (MIT), `interprocess` 2.4 (MIT OR Apache-2.0, Windows),
`serde`/`serde_json`/`uuid`/`libc`/`nix`/`signal-hook`/`serial2`/`filedescriptor`/`base64`/
`unicode-width` (all MIT or Apache-2.0). The crate is deliberately a standalone workspace so this
set is auditable in one lockfile and cannot drift with the root workspace's pins. `cargo deny`
covers it when run inside `vendor/terminald`; the root gate covers the copy `crates/terminal`
links.
