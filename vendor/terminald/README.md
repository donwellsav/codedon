# `codedon-terminald` — the durable terminal daemon (vendored)

Persistent, out-of-process PTY sessions with a headless VT grid and an authenticated local IPC
protocol. This crate is codedon's adaptation of Orca's `native/orca-terminal-host` (MIT, Copyright
(c) 2026 Lovecast Inc.) at commit **`bea9cdd3be`**.

**Read [`PROVENANCE.md`](PROVENANCE.md) first** — it records the exact SHA, the measured upstream
delta, the seven codedon patches (P1–P7) and why the crate is a standalone workspace with its own
`Cargo.lock`.

## What it is

- Session identity is opaque and chosen by the caller: codedon uses `term-<ULID>`.
- Each session owns a real PTY (`portable-pty`: ConPTY on Windows, `openpty` on Unix) and an
  authoritative `alacritty_terminal` grid that can serialize itself (`snapshotAnsi`,
  `scrollbackAnsi`, `rehydrateSequences`, `frameRestoreAnsi`) so a client that was away can
  rehydrate exactly.
- Transport is local only: a `0o600` Unix domain socket in a `0o700` directory, or a per-user
  Windows named pipe. Every connection presents a per-start UUID token from `<data-dir>/terminald.token`.
- Clients: `control` (NDJSON RPC) + `stream` (`binary-v1` push frames), keyed by `clientId`;
  sessions are reference-counted by attachment and outlive every client.
- Bounded by design: 16 MiB frame cap, 512-frame per-client queue with a 5 s write timeout, a
  2 MiB / 4,096-record pending-output checkpoint, a 1 MiB raw transcript recording, 32 retained
  natural exits and 1,000 exit tombstones. **No session cap in the daemon** (the app owns product
  limits).

## Binaries and library

| target | what |
| --- | --- |
| `codedon-terminald` | the daemon |
| `codedon-terminal` | the operator/agent CLI (`daemon start|stop|status`, `list`, `create`, `read`, `send`, `wait`, `close`, `--json`, exit codes 0/1/2/3/4) |
| `codedon_terminald` (lib) | the one implementation of `endpoint`, `framing` and `protocol` that the CLI, `crates/terminal` and the shell import |

## Data directory (P3)

`--data-dir <dir>` → `$CODEDON_TERMINALD_HOME` → platform default
(`%LOCALAPPDATA%\codedon\terminald` on Windows, XDG state on Unix). Endpoint:
`<data-dir>/terminald.sock` (Unix) or `\\.\pipe\codedon-terminald-<user>` (Windows, stable per user;
`$CODEDON_TERMINALD_SOCKET` or `--socket` overrides it for tests/profiles). Token, pid record and log
live beside it.

## Build, test, package

```pwsh
# from this directory
cargo build --release --locked
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo fmt --check

# from the repository root — the packaging step stages this binary into the Tauri sidecar dir
pwsh -NoProfile -File tools/stage-sidecars.ps1
```

The release profile is upstream's: `opt-level = "z"`, fat LTO, one codegen unit, `panic = "abort"`,
stripped. The MSVC release build uses the static CRT so the daemon needs no VC++ redistributable
(`.cargo/config.toml`).

## Protocol

Generation **67** is frozen; `PROTOCOL_MINOR` (3 at this pin) is additive and negotiated. See
`src/protocol.rs` for the exhaustive wire types and `docs/terminald.md` in the previous repository
for the full contract narrative. P7 adds:

- optional `protocolMinor` on `Hello`/`HelloResponse`, `features: [string]` on the response, and
  typed `unsupported_in_protocol_minor` errors for newer-only requests;
- `createOrAttach.workspace` (`ws-…`, ≤128 chars), `SessionInfo.workspace`, and a
  `listSessions {workspace, includeUntagged}` filter. It is a scope label, not an authorization
  boundary (the daemon is single-user by construction).

## Security model (short)

The daemon runs as the user; any process that can read the token file can read, write, kill or shut
down every session. That is the boundary — stated, not hidden. The endpoint is never a TCP socket,
the token never appears in argv or logs, the socket is `0o600` inside a `0o700` directory, Unix
token files are written owner-only, and OSC 52 clipboard reads are refused at the grid
(`Osc52::OnlyCopy`). The daemon does not sandbox shells, encrypt local IPC or enforce a session cap.

## Licence

MIT. [`LICENSE`](LICENSE) is the upstream text unmodified; the repository root also carries
[`../../LICENSES/orca-MIT.txt`](../../LICENSES/orca-MIT.txt) and the attribution row in
[`../../THIRD_PARTY.md`](../../THIRD_PARTY.md).
