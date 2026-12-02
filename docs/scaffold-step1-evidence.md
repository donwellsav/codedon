# Scaffold step 1 evidence — repository skeleton, workspace, gates

Status: **complete locally, 2026-12-02.** The implementation is commit
`scaffold step 1: Rust workspace, crate skeleton, licence and DAG gates` on `main` (the hash is
recorded in the hand-off; it cannot contain its own hash).

This record covers §14 step 1 of [`rebuild-core-architecture.md`](rebuild-core-architecture.md):
`Cargo.toml` workspace (resolver 3), `rust-toolchain.toml`, `[workspace.lints]` (§3.4),
`deny.toml`, `LICENSES/`, `THIRD_PARTY.md`, `.github/workflows/ci.yml`, and `docs/DECISIONS.md`
pointing at the decisions.

Gate from §14: *CI green on `windows-2025` and `macos-14`; a fixture crate that depends on an
AGPL crate fails `cargo deny`; the DAG check rejects a deliberate `codedon-api → codedon-core`
edge.* The fixture gates are proven below; CI is configured and locally replicated but, with no
remote and no push (explicitly out of scope), **CI execution itself has not been observed**.
That is the one open gate in this record (see "Open items").

## Environment

| | |
| --- | --- |
| Host | Windows 11 Home, `Microsoft Windows NT 10.0.26200.0` |
| Toolchain | `cargo 1.99.0 (5f94df478 2026-08-27)`, `rustc 1.99.0 (b940084d7 2026-09-28)` |
| Toolchain path | `C:\Users\dwell\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin` (cargo is **not** on `PATH` by default; the path below is prepended for every command) |
| `cargo-deny` | **installed locally** with `cargo install cargo-deny --locked --version 0.22.2` → `C:\Users\dwell\.cargo\bin\cargo-deny.exe` (cargo-deny 0.22.2). The licence gate and the deny check therefore ran here, not only in CI. |
| Python | 3.12.10 (`python`) |
| Base commit | `b4fea10 docs: record the rebuild foundations` (on top of `82088b7`) |

Reproduction preamble (PowerShell):

```powershell
cd "D:\ai projects\storytold\codedon"
$toolchain = "C:\Users\dwell\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin"
$env:PATH = "C:\Users\dwell\.cargo\bin;$toolchain;$env:PATH"
$cargo = Join-Path $toolchain 'cargo.exe'
```

## Delivered

| Deliverable | File(s) |
| --- | --- |
| Workspace skeleton | `Cargo.toml` (`[workspace]`, `resolver = "3"`, edition 2024, `rust-version = "1.99"`, `license = "MIT OR Apache-2.0"`, `[workspace.lints]`, release/profiling/dev profiles), `rust-toolchain.toml` (1.99.0 + rustfmt + clippy) |
| Crate skeleton (first chain only) | `crates/model` (`codedon-model`), `crates/api` (`codedon-api` → model), `crates/core` (`codedon-core` → model); each has crate docs + one tested function; `crates/README.md` records that the other planned crates arrive with their steps |
| Licence gate | `deny.toml` (allow-list + bans + sources + graph targets), `LICENSES/README.md`, `THIRD_PARTY.md` (empty table + policy), `tools/check-licence-gate.ps1` |
| DAG gate | `tools/check_dag.py` (`cargo metadata --no-deps`, §3.2 rules, `--self-test`) |
| CI | `.github/workflows/ci.yml` — `windows-2025` + `macos-14`, fmt, clippy `-D warnings`, test `--locked`, `cargo deny check`, DAG self-test + gate, licence-gate fixture, cargo cache, pinned `cargo-deny` action, job summary |
| Lockfile | `Cargo.lock` committed (3 workspace crates, zero external Rust dependencies) |
| Docs | this file; `README.md` status; `docs/DECISIONS.md` implementation pointer |

No Tauri/app/UI files, no `apps/`, no `vendor/`, no other crates.

## Local gate results (Windows)

All commands are the CI commands, run exactly:

| # | Command | Exit | Result |
| --- | --- | --- | --- |
| 1 | `cargo fmt --all --check` | 0 | clean |
| 2 | `cargo clippy --workspace --all-targets --locked -- -D warnings` | 0 | `Finished dev profile`; no warnings |
| 3 | `cargo test --workspace --locked` | 0 | 6 unit tests (2 per crate), 0 failed; 3 doc-test suites, 0 tests |
| 4 | `cargo deny check` | 0 | `advisories ok, bans ok, licenses ok, sources ok` |
| 5 | `python tools/check_dag.py --cargo <toolchain>\bin\cargo.exe` | 0 | 3 crates; `api → model`, `core → model`, `model → (none)`; every edge down |
| 6 | `python tools/check_dag.py --self-test` | 0 | 6 checks passed |
| 7 | `pwsh -NoProfile -File tools/check-licence-gate.ps1 -Cargo <toolchain>\bin\cargo.exe` | 0 | AGPL-3.0-only fixture **rejected** (cargo-deny exit code 4) |

Raw log for 1–6 (verbatim):

```text
### toolchain: cargo
> cargo --version
cargo 1.99.0 (5f94df478 2026-08-27)
[exit code: 0]

### toolchain: rustc
> rustc --version
rustc 1.99.0 (b940084d7 2026-09-28)
[exit code: 0]

### format
> cargo fmt --all --check
[exit code: 0]

### clippy
> cargo clippy --workspace --all-targets --locked -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.10s
[exit code: 0]

### tests
> cargo test --workspace --locked
    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.10s
     Running unittests src\lib.rs (target\debug\deps\codedon_api-…)
running 2 tests
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
     Running unittests src\lib.rs (target\debug\deps\codedon_core-…)
running 2 tests
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
     Running unittests src\lib.rs (target\debug\deps\codedon_model-…)
running 2 tests
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
   Doc-tests codedon_api: 0 tests, ok
   Doc-tests codedon_core: 0 tests, ok
   Doc-tests codedon_model: 0 tests, ok
[exit code: 0]

### cargo deny
> cargo deny check
advisories ok, bans ok, licenses ok, sources ok
[exit code: 0]

### dag gate
> python tools/check_dag.py --cargo C:\Users\dwell\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin\cargo.exe
workspace dependency edges:
  codedon-api -> codedon-model
  codedon-core -> codedon-model
  codedon-model -> (none)

DAG GATE PASSED: 3 workspace crates, every edge points down (3.2).
[exit code: 0]

### dag self-test
> python tools/check_dag.py --self-test
  ok    step-1 workspace (model <- api, model <- core) is accepted
  ok    deliberate codedon-api -> codedon-core edge is rejected -> codedon-api -> codedon-core: a client must not link the server (3.2 rule 3); API types the UI needs belong in codedon-api, not codedon-core
  ok    upward codedon-core -> codedon-api edge is rejected -> codedon-core -> codedon-api: dependencies point down only (3.2): core is below api and must not depend upward
  ok    codedon-model depending on any workspace crate is rejected -> codedon-model -> codedon-api: not an allowed workspace dependency (allowed: no workspace crate)
  ok    a crate missing from the rule table is rejected -> codedon-surprise: workspace crate is not covered by the DAG rule table in tools/check_dag.py; add its rules in the same change that adds the crate

DAG SELF-TEST PASSED: 6 checks.
[exit code: 0]
```

## Gate 2: the licence gate bites (AGPL fixture)

`tools/check-licence-gate.ps1` created a throw-away fixture crate with
`license = "AGPL-3.0-only"` (and `publish = false`, with `[licenses.private] ignore = false`, so
the private crate is still checked), copied the repository `deny.toml` into it, and ran
`cargo-deny check licenses`. Output:

```text
==> cargo:      C:\Users\dwell\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin\cargo.exe
==> cargo-deny: C:\Users\dwell\.cargo\bin\cargo-deny.exe (cargo-deny 0.22.2)
==> deny.toml:  D:\ai projects\storytold\codedon\deny.toml
==> fixture:    C:\Users\dwell\AppData\Local\Temp\codedon-licence-gate-207b039a98cf4951b3ee3fcd8f818516 (license = AGPL-3.0-only)
==> running: cargo-deny check licenses (must fail)

PASS: cargo-deny rejected the AGPL-3.0-only fixture (exit code 4).
Evidence:
    error[rejected]: failed to satisfy license requirements
    7 │ license = "AGPL-3.0-only"
      ├ AGPL-3.0-only - GNU Affero General Public License v3.0 only:
```

The **"not run" branch** was verified too: with `cargo-deny` removed from `PATH`/`CARGO_HOME`,
the script printed the `cargo install cargo-deny --locked --version 0.22.2` command, an explicit
`LICENCE GATE: NOT RUN` message and exited 0 — so a tool-less local run can never be mistaken
for a pass. CI installs the tool, so CI cannot take that branch.

## Gate 3: the DAG gate rejects an api → core edge

The self-test synthesises `cargo metadata`-shaped graphs; the deliberate edge
`codedon-api → codedon-core` is rejected and the violation names both crates and the reason
(§3.2 rule 3). See step 6 above. The self-test also covers `core → api`, `model → api` and an
unplanned workspace crate, so the gate cannot pass by silently ignoring a new edge.

## Deviations from the step-1 brief and from the architecture document

Recorded honestly; none of these weakens a gate.

1. **`confidence = "threshold"` is not a cargo-deny option.** The brief asked for
   `confidence = "threshold"`. cargo-deny 0.22.2 (the pinned release) rejects that key:
   `error[unexpected-keys] … expected: [ …, "confidence-threshold", … ]`. Its only confidence
   control is the numeric `confidence-threshold` (0.0–1.0), which *is* the threshold mode; the
   config uses `confidence-threshold = 0.8` with a comment. Verified with a throw-away config:
   `confidence = "threshold"` → exit 1, `error[unexpected-keys]`.
2. **An explicit `[licenses] deny` list cannot be expressed either.** The brief asked to *deny*
   AGPL/GPL/LGPL/FSL/SSPL "not just unlisted". cargo-deny removed `licenses.deny` in 0.18.4;
   0.22.2 rejects it: `error[deprecated]: this key has been removed`. Denial is now
   deny-by-default: every licence is an error unless it appears in `allow`, so the banned
   families are hard failures, and the AGPL fixture proves the failure. The banned IDs are
   listed normatively in `deny.toml`'s comment, and known offending *crates* are banned by name
   in `[bans]`.
3. **MSRV vs the pinned toolchain.** The brief specified `rust-version = "1.99"`, which is
   implemented. §3.4 of the architecture says the MSRV is "current stable minus 1 release",
   which would be 1.98. The two decisions disagree; the explicit step-1 instruction wins for
   now. Step 2 should either set the MSRV to stable−1 and add the CI check, or amend §3.4.
   **Resolved in scaffold step 2:** `rust-version = "1.98"` (stable−1) with the build toolchain
   still pinned at 1.99.0, and a CI `msrv` job runs `cargo +1.98.0 check --workspace
   --all-targets --locked`. See `scaffold-step2-evidence.md` §"MSRV decision".
4. **Allow-list scope.** The brief listed seven licences (implemented exactly). §12's policy
   also names `CC0-1.0`, `Unlicense`, `BSL-1.0`, and a written MPL-2.0 exception for unmodified
   dependencies. Those are not in the step-1 allow-list; they must be added with the step that
   needs them — notably `ignore` (`Unlicense OR MIT`, step 8) and `notify` (`CC0-1.0`), and any
   MPL-2.0 exception needs its written record in `THIRD_PARTY.md` first.
   **Partially resolved in scaffold step 2:** the first dependencies needed `MIT`,
   `Apache-2.0` and `Unicode-3.0`, whose texts are now in `LICENSES/`; `CC0-1.0`, `Unlicense`
   and `BSL-1.0` are still not allow-listed and stay owned by the steps that need them.
5. **Three crates, not sixteen.** Deliberate and instructed: only the first dependency chain
   exists. `crates/README.md` records which crate arrives with which step; `tools/check_dag.py`
   fails on a workspace crate that has no rule, so a crate cannot be added without updating the
   gate deliberately.
6. **CI has not been observed running.** The repository has no remote and the brief forbids
   pushing. `.github/workflows/ci.yml` is committed with pinned action SHAs
   (`actions/checkout` v4.2.2, `Swatinem/rust-cache` v2, `taiki-e/install-action` v2.90.12) and
   mirrors the commands proven locally, but §14's "CI green on `windows-2025` **and**
   `macos-14`" is unverified until the repo is pushed. This is the one gate that must be closed
   by the first CI run.
7. **Lockfile-drift CI job (§3.4)** is not part of step 1's brief and is not implemented; it
   belongs to the step that first adds an external dependency (`Cargo.lock` has nothing to drift
   yet).

## How to re-run everything

```powershell
cd "D:\ai projects\storytold\codedon"
$toolchain = "C:\Users\dwell\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin"
$env:PATH = "C:\Users\dwell\.cargo\bin;$toolchain;$env:PATH"

cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny check
python tools/check_dag.py --self-test
python tools/check_dag.py
pwsh -NoProfile -File tools/check-licence-gate.ps1
```

If `cargo-deny` is missing: `cargo install cargo-deny --locked --version 0.22.2` (≈2 min on the
reference machine). The licence-gate script also prints this when the tool is absent.

## Step 2 starting point

Step 2 is `codedon-model` + `codedon-api` (§14 step 2):

- ids (`ws-`, `sess-`, `rcpt_`, `job-`), path algebra (absolute / root-relative / URI / display,
  normalisation, Windows drive/case/UNC rules, POSIX symlinks), error-code vocabulary, event
  envelope, and `/v1` request/response types for `health`, `workspaces`, `files`, `events`;
- a `contract/` fixture directory with a version stamp, serde round-trip goldens and a
  schema-diff test that fails on an unannounced breaking change;
- no features yet; add the dependency each type actually needs (serde/serde_json, uuid) to
  `codedon-model` only, then extend `ALLOWED_WORKSPACE_DEPS` in `tools/check_dag.py` in the same
  change (the gate already fails on unplanned crates);
- decide/open item #3 (MSRV) and add the licence ids from item #4 as needed;
- re-run the seven commands above; the first push must show CI green on both runners.

**Delivered by scaffold step 2:** `codedon-model` and `codedon-api` are now the real vocabulary
and `/v1` contract, with `contract/v1/` as the version stamp + golden set and the schema-diff gate.
The step-1 open items above (#3 MSRV, #4 licence texts) were resolved there; #6 (CI never observed)
and #7 (lockfile-drift job) remain open. See
[`scaffold-step2-evidence.md`](scaffold-step2-evidence.md).
