# gaps-real-dap — the debugger driven by real DAP adapters (installer → session)

*Closes the follow-up named in [`gaps-dap.md`](gaps-dap.md) §4 item 5 (adapters are installable but
the real-adapter job had only ever run debugpy) and [`gaps-debug-attach.md`](gaps-debug-attach.md) §6
item 6 (real lldb-dap attach shape config-tested only). The DAP gate had only ever driven the
first-party fake adapter; this round **installs the four pinned adapters through the real digest
installer**, drives real sessions through the real `codedond` engine and the real `/v1/dap/*` routes,
and fixes the incompatibilities only real adapters expose.*

**Contract:** no route, wire type, `VERSION`, golden, `SCHEMA_REVISION` or `ErrorCode` change. The
fixes normalise existing shapes the engine already owned: detection probes, the managed-install
record's environment, the launch `program` the adapter receives, the native workspace path,
`Variable.presentationHint`, `setExceptionBreakpoints` capability gating and `restart` arguments.

---

## 1. Adapters installed (through the existing installer, never bundled)

| adapter | version | licence | artifact (Windows x86_64) | SHA-256 (verified by the installer) |
| --- | --- | --- | --- | --- |
| Python (`debugpy`) | **1.8.22** | MIT | pinned universal wheel via `pip --target` | `a9e9d355…bd913947` |
| Rust/C/C++ (`codelldb`) | **1.12.3** | MIT (LLDB: Apache-2.0 WITH LLVM-exception) | `codelldb-win32-x64.vsix` | `a916e509…e8f51a` |
| Go (`dlv`) | **1.27.2** | MIT | `dlv_1.27.2_windows_amd64.zip` | `630b5b9b…05dbd6` |
| .NET (`netcoredbg`) | **3.2.0-1092** | MIT | `netcoredbg-win64.zip` | `3c410a45…6b9274a` |
| LLVM (`lldb-dap`) | LLVM 23.1.7 | Apache-2.0 WITH LLVM-exception | **detection-only** — no standalone artifact | — |

Nothing is added to the repository, `vendor/` or the bundle. The install used the product's own
pipeline: `Installer::new(<root>).install_archive(...)` / `install_pip(...)` — the same code the
Settings → Adapters command calls — which downloads, verifies the pinned SHA-256 **before**
extracting, extracts traversal/symlink/expanded guarded, commits atomically and writes
`install.json`. The root was outside the tree:
`%LOCALAPPDATA%\codedon-real-dap\data\dap\adapters` (removed after the run; re-create with the
command in §2).

Version lines observed from the installed programs (the managed-install probe is what reports them):

```text
debugpy     python -c "import debugpy; print(debugpy.__version__)" -> 1.8.22
codelldb    --help exits 0 (CodeLLDB has no --version; managed record supplies 1.12.3)
dlv         dlv version -> "Delve Debugger" / "Version: 1.27.2" / "Build: d116177…"
netcoredbg  --version -> "NET Core debugger 3.2.0-1 (9744e1f, Release)"
lldb-dap    SKIP: detection-only (no_standalone_artifact)
```

## 2. Exact runners

```text
# once, with the network on (installer test writes CODEDON_TEST_DAP_INSTALL_ROOT):
$env:CODEDON_TEST_DAP_INSTALL_ROOT = "$env:LOCALAPPDATA\codedon-real-dap\data\dap\adapters"
cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml --test dap_install_real \
  --features custom-protocol -- --ignored --nocapture

# real adapters at the protocol boundary (detection + initialize; debugpy full session):
$env:PATH = "$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;" + $env:PATH
cargo test -p codedon-dap --test real_adapters --offline -- --ignored --nocapture --test-threads=1

# real adapters through the real engine/wire (5 tests):
cargo test -p codedond --test dap_real --offline -- --ignored --nocapture --test-threads=1
```

The three files are `#[ignore]`d, so the normal suite and CI stay deterministic; CI can add one
opt-in job with the install step. Each engine test copies only the adapter tree it needs from
`CODEDON_TEST_DAP_INSTALL_ROOT` into its throw-away data directory, so the **managed-install
detection path** is what spawns it.

## 3. Fixtures (built by the tests, never committed)

- **Rust** — a two-function `rust-sample` crate (`add`, a loop, a `--wait` sleep mode for attach),
  built by the test with `cargo build --offline` (skipped loudly when `cargo` is not on PATH).
- **Python** — one `main.py` with `def add(a, b)` and a call.
- **C#** — a framework-dependent `net8.0` `ConsoleApp` (explicit project file and `-o out`, because
  the test workspace is a forward-slash temp path), skipped when `dotnet` is absent.
- **Go** — the `dlv` adapter is installed and detected; there is no Go toolchain on this host, so
  no Go debuggee was compiled (honest limit, §7).

## 4. What ran (real adapters, real engine)

### 4.1 Installer gate — `apps/codedon/src-tauri/tests/dap_install_real.rs` (1 PASS)

```text
INSTALLED python 1.8.22 sha256=a9e9d355… root=…\python\1.8.22 program=…\python3.exe pythonpath=…\python\1.8.22\site
INSTALLED codelldb 1.12.3 sha256=a916e509… root=…\codelldb\1.12.3 program=…\extension/adapter/codelldb.exe version-line="Usage: codelldb.exe [OPTIONS]"
INSTALLED go 1.27.2 sha256=630b5b9b… program=…\dlv.exe
INSTALLED dotnet 3.2.0-1092 sha256=3c410a45… program=…\netcoredbg/netcoredbg.exe version-line="NET Core debugger 3.2.0-1 (9744e1f, Release)"
SKIP lldb-dap: detection-only (no_standalone_artifact)
test result: ok. 1 passed
```

The pip record's `PYTHONPATH` is asserted to name the **post-commit** `<install>/site` and the
installed debugpy is imported from it; every archive program is run with its record after commit.

### 4.2 Protocol gate — `crates/dap/tests/real_adapters.rs` (1 PASS)

Detects all four adapters (with `CODEDON_TEST_DAP_INSTALL_ROOT` in the probe chain), spawns each
with its detected argv **and the managed record's environment**, completes a real `initialize`, and
runs the debugpy launch/breakpoint/stop/stack/scopes/variables/setVariable/exception-filter/
evaluate/continue/exit-0 session. `lldb-dap` is a reported skip (not installed).

```text
python:  managed_install 1.8.22  argv=[…\python3.exe, -m, debugpy.adapter]
         stopped at main.py:2 (add); locals a=1 b=2; setVariable a=40; setExceptionBreakpoints raised; evaluate a + b -> 42; PASS 4.7 s
codelldb: managed_install 1.12.3 stdio initialize PASS 0.7 s
go:       managed_install 1.27.2 tcp (ListenLine: dlv dap --listen 127.0.0.1:0; initialize over the announced loopback socket) PASS 0.4 s
dotnet:   managed_install 3.2.0-1092 stdio initialize PASS 0.05 s
lldb-dap: SKIP not_installed (detect-only row)
```

The Go row is the real proof that `dlv`'s **TCP listen-line transport** works against the installed
binary: the adapter announces `DAP server listening at: 127.0.0.1:<port>`, the engine connects to
that loopback port and the DAP `initialize` round-trips.

### 4.3 Engine gate — `crates/engine/tests/dap_real.rs` (5 PASS)

```text
managed_installs_are_detected_with_their_pinned_versions_and_digests ... ok
  python:    managed_install version="1.8.22"
  codelldb:  managed_install version="1.12.3"
  go:        managed_install version="Version: 1.27.2"
  dotnet:    managed_install version="NET Core debugger 3.2.0-1 (9744e1f, Release)"
  (every row reports its pinned digest; lldb-dap has none)

a_real_codelldb_session_launches_breaks_steps_evaluates_and_restarts ... ok
  stopped: reason=breakpoint thread=…; frame rust_sample::main src/main.rs:14
  scopes ["Local","Static","Global","Registers"]; variables total=0, iter={start:1, end:3}, i=0
  setVariable(total, "40") -> 40; evaluate "total + 2" (watch) -> 42
  exception filters ["rust_panic"]; next -> stopped (reason=step)
  conditional breakpoint (line 14, i == 2) -> stopped at 14
  run-to-cursor line 16 -> verified_line=16, real stop at 16
  restart accepted; close -> disconnected

a_real_debugpy_session_runs_from_the_managed_install ... ok
  locals a=1 b=2; setVariable(a,"40") -> 40; evaluate "a + b" -> 42
  exception filters ["raised","uncaught","userUnhandled"] accepted over the wire
  continue -> exited 0, terminated; launch config stored and read back

a_real_netcoredbg_session_debugs_a_dotnet_assembly ... ok
  stopped at Program.Add() Program.cs:7; scopes ["Locals"]; variables a=0 b=0 sum=0
  evaluate "a + b" -> 0; clear the point; continue -> exited 0, terminated

a_real_codelldb_attach_pauses_and_inspects_a_running_process ... ok (see §5.12)
```

The "source pane" is the frame's workspace-relative `src/main.rs` (the engine maps the adapter's
native absolute path) read through the ordinary bounded `GET /v1/files/read` route; the Debug dock
renders that same frame/path. Inline values are **not** exercised here: debugpy, CodeLLDB and
netcoredbg do not advertise `supportsInlineValues`, so the route's typed capability refusal is the
honest real-adapter answer (the fake adapter still covers the flattening/rendering, §6).

## 5. Real-adapter incompatibilities found and fixed

Every one of these was invisible to the fake adapter and to the pre-install digest checks.

### 5.1 CodeLLDB has no `--version`; detection reported `probe_failed` (blocking)

`codelldb --version` is `error: unexpected argument found` (exit 2). A managed CodeLLDB install was
therefore detected as `probe_failed` and could never be spawned, even though the installer had
verified and extracted it. Fix (`crates/dap/src/detect.rs`): a typed `ProbeKind::HelpFlag` runs
`--help` (exit 0) and takes the version from the managed record (help text is usage, not a version;
a VSIX/PATH install honestly reports `version: null`). Unit test:
`codelldb_is_probed_with_help_because_it_has_no_version_flag`.

### 5.2 `dlv --version` is an unknown-flag error that exits 0 (silent bad version)

Delve exits **0** for `--version` while printing `Error: unknown flag: --version`; the old probe
therefore reported that error line as the adapter version. Fix: `ProbeKind::VersionSubcommand` runs
`dlv version` and answers the `Version: 1.27.2` line. Unit test:
`dlv_is_probed_with_the_version_subcommand`.

### 5.3 The managed debugpy record's `PYTHONPATH` named the staging directory (blocking for a clean machine)

The pip install wrote `PYTHONPATH=<root>/<id>/.staging-…/site` into the record, then renamed the
staging tree to `<root>/<id>/<version>` — so the recorded path no longer existed and the managed
debugpy only worked because a system-wide debugpy happened to be installed. Fix
(`apps/codedon/src-tauri/src/dap_adapters/install.rs`): record the post-commit
`<root>/<id>/<version>/site`. Unit test asserts the recorded path equals the installed site and
exists; the real-network installer test asserts the installed interpreter imports from it.

### 5.4 The pinned pip requirements file put `--hash` on its own line — pip refused the wheel (blocking)

`pip install --require-hashes -r requirements.txt` read

```text
<wheel-url>
    --hash=sha256:<pin>
```

as a requirement-less option (`ERROR: Hashes are required in --require-hashes mode…`) and the
debugpy install failed on the real network; the fake pip seam never parsed the file. Fix: one logical
requirement line `<wheel-url> --hash=sha256:<pin>`. Unit test:
`the_pip_requirements_line_keeps_the_hash_on_the_requirement_line`; the real installer now installs
the wheel.

### 5.5 The CodeLLDB VSIX extraction dropped `extension/lang_support/` (Rust support)

The pinned member list was only `extension/adapter/` + `extension/lldb/`, so the adapter's Rust
pretty-printer import failed on every launch (`module importing failed: invalid pathname …
extension/lang_support`); Rust values rendered without LLDB's formatters. Fix: the manifest's five
platform rows also extract `extension/lang_support/` (the digest and artifact bytes are unchanged).
Evidence: the warning is gone and §4.3's variables/evaluate render through the real adapter.

### 5.6 Managed debugpy got `-m debugpy.adapter` twice (blocking)

The install record's `args` and the registry row's `argv_suffix` both name the adapter suffix; the
managed-install probe appended both, so the spawn was
`python -m debugpy.adapter -m debugpy.adapter` → `unrecognized arguments` and an immediate adapter
exit. Fix: `append_suffix_once` only appends a suffix the recorded argv does not already end with.
Unit test: `an_adapter_argv_suffix_is_never_appended_twice`.

### 5.7 `Variable.presentationHint` was modelled as a string (blocking for `variables`)

CodeLLDB answers `"presentationHint": {"attributes": ["readOnly"]}` (a DAP object); the typed
`Variable.presentation_hint: Option<String>` made **every** `variables` response fail to parse
("invalid type: map, expected a string"), so locals/watch were empty against CodeLLDB. Fix: typed
`VariablePresentationHint { kind, attributes, visibility, lazy }` in `crates/dap/src/types.rs`.
Unit test: `a_variable_presentation_hint_is_the_dap_object_real_adapters_send`.

### 5.8 A plain `setExceptionBreakpoints` was refused unless the adapter advertised filter *options*

The live exception-filter route refused **any** request when `supportsExceptionFilterOptions` was
absent, including the plain filter-id request the UI sends when the user toggles a filter. debugpy
(real) advertises three filters but not the 1.60 filter-options refinement, so every toggle was a
`502 dap_request_failed`; the fake adapter advertises the capability. Fix
(`crates/engine/src/dap.rs`): the capability is only required when a **condition** is carried.
Unit test: `exception_filter_options_must_name_an_enabled_filter` now also proves the plain request
passes without the capability.

### 5.9 `restart` must carry the launch/attach configuration (blocking for CodeLLDB restart)

CodeLLDB's `RestartRequestArguments` deserializes `arguments` as the original launch/attach config
and requires the key; DAP's `RestartArguments` is exactly `{arguments?: launch|attach}`. The engine
sent `restart` with no body (and an empty `{}` panicked the adapter: `Malformed message` / unwrap
failure). Fix (`crates/dap/src/session.rs`, `crates/engine/src/dap.rs`): `DapSession::restart` takes
the session's launch arguments and sends `{"arguments": <config>}`; the engine passes the stored
`launch_arguments`. Evidence: §4.3 restart accepted and the session closes cleanly.

### 5.10 The adapter received a **relative** `program`; netcoredbg requires the resolved path

The engine validated/joined `program` for its own metadata but passed the config through unchanged.
debugpy/CodeLLDB resolve a relative program against `cwd`; netcoredbg runs `dotnet <program>` and a
relative `bin/Debug/.../ConsoleApp.dll` never launches (debuggee exit 1, no stop). Fix
(`crates/engine/src/dap.rs`): the launch/attach arguments the adapter receives replace `program`
with the resolved absolute path (only when the config had a `program` key; attach configs are
untouched). Unit test: `the_adapter_receives_the_resolved_absolute_program`.

### 5.11 Workspace paths were forward-slash; netcoredbg breakpoints never resolved

The contract's `AbsolutePath` is `C:/…`; a `setBreakpoints` source sent in that spelling does not
match netcoredbg's PDB document path (`C:\…`), so the breakpoint stayed pending and the debuggee ran
through it; LLDB frames (native backslashes) then failed the engine's `strip_prefix` mapping back to
a workspace-relative path. Fix: `native_workspace_root` converts the root to the native OS spelling
once per session (internal only). Unit test:
`the_workspace_root_is_the_native_path_the_adapters_compare`; evidence: netcoredbg stops at
`Program.cs:7`, the frame maps to the workspace-relative path, and CodeLLDB frames still map to
`src/main.rs`.

### 5.12 Attach with the adapter's own spelling, for real

The attach test spawns the Rust fixture with `--wait`, creates an `attach` session with `"pid"`
(CodeLLDB/lldb-dap spelling; the fake-only test used `processId`), sees the attached session go
live, asks for `pause`, gets a real `stopped`, reads threads, and closes. This is the first real
attach in the product's evidence.

## 6. New deterministic coverage (normal suite stays green)

The real jobs are opt-in; the parts assertable without an adapter are unit tests now:

- `crates/dap/src/detect.rs`: `--help` probe + record version, `version` subcommand probe, one
  managed-install suffix, native/already-prefixed argv behaviour.
- `crates/dap/src/types.rs`: the real `variables` body shape with `presentationHint` objects.
- `crates/engine/src/dap.rs`: plain exception filters without the filter-options capability, the
  resolved absolute `program`, the native workspace root.
- The fake matrix (`crates/dap/tests/fake_matrix.rs`, 25 tests) and the fake engine gate
  (`crates/engine/tests/dap.rs`) are unchanged and green.

## 7. Remaining (named, not hidden)

1. **No Go debuggee on this host**: `dlv` is installed, detected (managed install, version, digest)
   and handshake-tested, but there is no Go toolchain to compile a fixture, so a real Go
   launch/step session did not run. Add the toolchain and the `go` arm of `dap_real` follows.
2. **`lldb-dap` is not installed and has no standalone artifact** (registry decision unchanged):
   detection-only row with the exact manual instruction; its real attach shape stays config-tested
   only, as recorded in `gaps-debug-attach.md` §6.
3. **Inline values remain fake-only**: debugpy, CodeLLDB 1.12.3 and netcoredbg 3.2.0-1092 do not
   advertise `supportsInlineValues`; against them the route is the typed capability refusal, which
   is the honest answer. The flattening/rendering of the three DAP forms stays covered by
   `fake_matrix`.
4. **CodeLLDB's debug console is LLDB command mode**: `context: "repl"` evaluates LLDB commands
   (expressions need a `?` prefix), exactly like the vendor's VS Code extension. The engine relays
   the context unchanged (no silent rewriting); the engine test evaluates with `context: "watch"`,
   and this is a per-adapter interaction fact, not a codedon bug.
5. **UI e2e still runs against the deterministic bridge**, not real adapters: this round changes no
   UI code and stops at the engine HTTP boundary the Tauri shell calls. The Debug dock assertions
   for the same surfaces (source pane, variables, filters, restart/close) remain the existing
   `e2e/debug.spec.ts` with the fake adapter.
6. **The tree's `target` directory builds are shared** with other workstreams; the real jobs were
   run sequentially (`--test-threads=1`) so each adapter's child processes belong to one test.
7. **The installed adapter root is outside the repository and was removed after the run**; the
   installer test recreates it deterministically from the committed pins.

## 8. Files

- `crates/dap/src/detect.rs` — help/version-subcommand probes, suffix dedupe, unit tests.
- `crates/dap/src/types.rs` — `VariablePresentationHint` object + parse test.
- `crates/dap/src/session.rs` — restart arguments.
- `contract/dap/shapes.json` + `crates/dap/tests/fixtures/bodies.json` — the new first-party DAP
  shape entry (the crate's own shape contract, not the HTTP golden set; no route/type/revision
  change).
- `crates/dap/tests/real_adapters.rs` — managed-install detection + real initialize (debugpy full).
- `crates/engine/src/dap.rs` — native root, resolved program, filter-options gate, restart
  arguments, unit tests.
- `crates/engine/tests/dap_real.rs` — **new** opt-in real-adapter engine gate (5 tests).
- `apps/codedon/src-tauri/src/dap_adapters/install.rs` — post-commit `PYTHONPATH`, one-line
  requirements, unit tests.
- `apps/codedon/src-tauri/dap-adapters.json` — `extension/lang_support/` members.
- `apps/codedon/src-tauri/tests/dap_install_real.rs` — **new** opt-in install-and-run gate.
- docs: this file, [`gaps-adapter-install.md`](gaps-adapter-install.md) §2/§3 members,
  [`PARITY-GAPS.md`](PARITY-GAPS.md) row 9 update.

## 9. Gates run for this round (this host, 2026-12-03)

| gate | command | result |
| --- | --- | --- |
| real installer | `cargo test --test dap_install_real --features custom-protocol -- --ignored` | **1 passed** (four adapters installed, digests/versions verified, programs run) |
| real protocol | `cargo test -p codedon-dap --test real_adapters -- --ignored` | **1 passed** (all present adapters detected + initialized; debugpy full session) |
| real engine | `cargo test -p codedond --test dap_real -- --ignored --test-threads=1` | **5 passed** (§4.3) |
| DAP crate | `cargo test -p codedon-dap --locked` | **49 unit + 4 conformance (1 ignored) + 25 fake matrix** passed |
| fake engine gate | `cargo test -p codedond --test dap --locked` | **12 passed, 1 ignored** (unchanged) |
| shell installer | `cargo test --lib dap_adapters --features custom-protocol -- --test-threads=1` + `--test dap_install_http` | **32 + 3 passed** |
| DAP clippy | `cargo clippy -p codedon-dap --all-targets --locked -- -D warnings` | **green** |
| shell clippy | `cargo clippy --all-targets --features custom-protocol,fake-engine,crash-monitor -- -D warnings` | **green** |
| fmt | `rustfmt --edition 2024 --check` on every changed Rust file | **green** |
| deny / licence | `cargo deny check` (root), `tools/check-licence-gate.ps1` | **green** (advisories/bans/licenses/sources ok; AGPL fixture rejected) |
| DAG / THIRD_PARTY / versions | `python tools/check_dag.py [--self-test]`, `gen_third_party.py --check`, `check_versions.py` | **green** (20 self-test checks, 19 crates) |
| UI | `pnpm test`, `pnpm typecheck`, `pnpm lint` (no UI code changed) | **534 passed**, typecheck and lint green |

`cargo clippy --workspace` on the **shared working tree** was blocked by a concurrently edited
sibling file (`crates/engine/src/git_jobs.rs`, another workstream's uncommitted change: a
`clippy::question_mark` hit); that file is not part of this round and the DAP crate plus the shell
crate are clippy-clean. The adapter install root, its child processes and the throw-away probe
scripts were removed after the run.

