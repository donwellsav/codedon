# Scaffold phase B7 evidence — packaging, signing, notarization, updater, crash reporting, release

*2026-12-02. Phase B7 of [`PARITY.md`](PARITY.md): the packaging and update row (`NSIS/MSI,
notarized DMG, signed updater, first-run permissions`). Design input:
[`research/phase-b7-packaging.md`](research/phase-b7-packaging.md). Operator checklist:
[`RELEASE.md`](RELEASE.md); user-facing install/update/uninstall:
[`installer.md`](installer.md); feed/trust/publish order: [`DISTRIBUTION.md`](DISTRIBUTION.md).*

The rule this phase is judged against is the one the research record sets: **the honest unsigned
state must stay honest rather than become a fake claim.** No certificate, Apple account or updater
key was fabricated. The artifacts below are unsigned, their signatures are reported as
`NotSigned`, and the pipeline refuses to publish them to `stable`.

---

## 1. What B7 fixed and shipped

| item | state | where |
| --- | --- | --- |
| `tauri build` produced *no installer* (`failed to find main binary`) | **fixed**: `default-run = "codedon"`; five `externalBin` entries; per-target-triple staging script | `apps/codedon/src-tauri/Cargo.toml`, `tauri.conf.json`, `tools/stage-sidecars.ps1` |
| `codedond` and `codedon-mcp` were not shipped; the engine ran from the install tree | **fixed**: all of `codedond`, `codedon-mcp`, `codedon-terminald`, `codedon-terminal` and `codedon-crashmon` ship; all but the shell are staged into `runtime/<sha8>/` (MCP at the stable `bin/` path) and spawned from there | `src/runtime.rs`, `src/app.rs` |
| install dir = data dir; the NSIS delete-app-data checkbox deleted a directory nothing wrote | **fixed**: mutable root is Tauri's identifier-named local data directory; a lossless one-time migration from `%LOCALAPPDATA%\codedon`; the installer checkbox now deletes the real directory | `src/paths.rs`, `crates/engine/src/data_dir.rs` |
| no updater surface | **implemented**: `tauri-plugin-updater` 2.14.1 + minisign + platform signature + staged rollout + idle-gated install + honest `UpdateStatus` | `src/update/`, `src/commands/update.rs`, `crates/osverify` |
| no crash path | **implemented**: `codedon-crashmon` sidecar + `crash-handler`/`minidumper` client; local `crash/1` records; retention; doctor row | `src/crash/`, `src/crashmon.rs`, `src/commands/crash.rs` |
| no release pipeline | **implemented**: `.github/workflows/release.yml` (windows-2025, macos-15, macos-26-intel), manifest/claims/publish-gate tooling, installer/upgrade/DMG proofs | `.github/workflows/release.yml`, `tools/release.py`, `tools/verify-*.ps1`, `tools/verify-dmg.sh` |

### 1.1 Defects found while producing real bytes (fixed)

- **The MSI contained the shell package's helper binaries twice.** Tauri's bundler installs every
  enabled `[[bin]]` of the app package *and* every `externalBin`. The shell's `codedon-crashmon` bin
  therefore collided with the `codedon-crashmon` sidecar (WiX ICE30: "installed by two different
  components"), and the test-only `codedon-fake-engine` would have shipped in the installer. Both
  bins are now excluded with `required-features` (`crash-monitor`, `fake-engine`), which the Tauri
  CLI documents as the way to exclude a bin; the staging script enables `crash-monitor` for its
  build, and `tauri build` enables neither. The rebuilt MSI/NSIS list no helper binaries.
- **`installerTarget: "amd64-unicode"` aborted**: Tauri's bundled NSIS 3.13 ships only x86 stubs.
  The target is `x86-unicode` (a 32-bit bootstrap installing the 64-bit app).
- **The updater plugin's rustls feature unification panicked every reqwest client**: the shell's
  loopback HTTP/1.1 client does not use TLS, but reqwest requires a process-wide crypto provider once
  `rustls-no-provider` is in the graph. `platform::install_crypto_provider()` (ring) runs at startup
  and before the engine client is built; the shell supervisor tests were the reproducer.
- **`--bundles nsis,msi` is not accepted by the CLI on Windows** (it reads a single value); the build
  uses `--bundles nsis --bundles msi`, and `tools/stage-sidecars.ps1` is the documented path.

## 2. Built artifacts (Windows, this host)

Everything below was produced by the commands quoted, on this host, from the working tree. **None
of it is signed**: no Authenticode certificate and no Apple identity exists in this repository.

| artifact | command | size | sha256 |
| --- | --- | --- | --- |
| NSIS installer `codedon_0.1.0_x64-setup.exe` | `pnpm build && pnpm tauri build --bundles nsis --bundles msi --ci` | 34,474,971 B | `a2e5c273fdf6573ad888d36227403ee6c13730a7098c72986b245de395494434` |
| MSI `codedon_0.1.0_x64_en-US.msi` | same command | 50,003,968 B | `c34158f760e1813dff085e26924428230e38ab5fa8e4c682ad2566f0eeab1ad5` |
| shell `codedon.exe` (release) | same command (bundle payload) | 43,169,792 B | `4e59088fc7cf6d2b84efab5c358e5b732c27cf184f4121d2c02bfd0f0cbee441` |
| `codedond` sidecar | `tools/stage-sidecars.ps1` | 100,083,712 B | `711a21a0a43277fbbfccfb7a6e54a3f1d45c5b4384d1e37fbc30dea8e0ba0b68` |
| `codedon-mcp` sidecar | `tools/stage-sidecars.ps1` | 3,452,928 B | `ee373722164d7074b9ed4f9b2d25d35bd19135da74de370c6b1c037f3ec16492` |
| `codedon-terminald` sidecar | `tools/stage-sidecars.ps1` | 549,888 B | `bf008a95e3493dbd822a9544ab27b51da72577a3197455e2bab0c552a5f276ab` |
| `codedon-terminal` sidecar | `tools/stage-sidecars.ps1` | 373,760 B | `b519213beb33e86443d3944896a7621665d5328fa5a5a73b6880fce20eedac1f` |
| `codedon-crashmon` sidecar | `tools/stage-sidecars.ps1` | 653,824 B | `bfcfbe5d15ce80cab7689ffb745d17e9f7ef6e3c90f1231b30686bce58ef3927` |

Signature state (measured with `Get-AuthenticodeSignature`): **`NotSigned`** on the NSIS installer, the MSI and every executable. The installed payload is 237,583,213 B (compressed installer 34,474,971 B).\n\n`installerTarget` is **`x86-unicode`**, not `amd64-unicode`: Tauri's bundled NSIS 3.13 ships only x86 stubs (`zlib-amd64-unicode` is absent), and `amd64-unicode` aborts with "adequate stub not found". The installer is a 32-bit bootstrap that installs the 64-bit app; recorded rather than hidden.

## 3. The mutable root and the sidecar staging rule

`app_local_data_dir()` → `%LOCALAPPDATA%\dev.codedon.desktop` (Windows) /
`~/Library/Application Support/dev.codedon.desktop` (macOS), with:

```
data/          engine --data-dir (DB, settings.json, keymap.json, sessions, receipts, drafts, backups, logs)
terminald/     daemon token/pid/log (shell passes --data-dir)
runtime/<sha8>/  staged codedond, codedon-terminald, codedon-terminal, codedon-crashmon (+ current.json)
bin/           stable codedon-mcp[.exe] (third-party agent configs reference this path)
crashes/       local crash records (crash.json, dump.dmp, manifest.json)
update/        downloaded artifacts, verification temp, previous.json audit record
run/           shell lock, update cohort/cadence, crash-monitor socket
```

- The migration (`migrate_legacy`) copies the known data files/dirs into the new layout, skips
  executables and unknown installer files (after a B7 install the legacy path **is** `$INSTDIR`),
  never deletes the old tree, and writes `.layout.json` last so a crash mid-copy reruns.
- Staging is content-addressed and verified: the copy's SHA-256 is recomputed and compared before
  it is used; a mismatch deletes the bad copy and reports a typed error.
- The MCP server is replaced by temp-write → rename-old-aside → rename-in, so a live MCP server
  keeps running from the renamed file and agent configs never point at a missing path.
- `runtime::sweep` keeps the marker's builds, the live daemon's build (from `ping` + status), one
  most-recent build for rollback, and anything younger than 24 h; removal failures are retried next
  launch. The installer never deletes `runtime/`.

## 4. Updater: status machine, trust roots, rollout

`UpdateStatus` is the B6 type filled in: `unconfigured | idle | available | downloading | ready |
failed`; `unconfigured` renders the reason and **no control**, every other state has a real
action (check / download / restart / try again), and an install refused by the idle gate names what
would be interrupted and offers the explicit force as a second confirmation.

Verification is two independent roots:

1. **minisign** — the plugin verifies the artifact on download; the shell re-verifies it (same
   `allow_legacy` semantics as the plugin) and enforces the signed-version binding from the trusted
   comment (`update_signed_version_mismatch`).
2. **platform** — `codedon-osverify`: Windows `WinVerifyTrust(WINTRUST_ACTION_GENERIC_VERIFY_V2)` +
   expected Authenticode subject CN + reported certificate SHA-256; macOS
   `SecStaticCodeCheckValidity` with the Developer ID anchor requirement and pinned Team ID, then
   `xcrun stapler validate` + `spctl`. A failed check deletes the bytes and reports a stable code.

The feed is a static JSON per channel (`channel`, `rollout`, `min_supported_version`,
`artifact_sha256`, `platform_signature`, and both bundle-qualified **and** plain platform keys). The
cohort is a locally generated 0–99 bucket stored in `run/update.json`, never sent; a manual check
bypasses the rollout. `allowDowngrades` is `false` in the plugin and in the NSIS installer; the
single-update rollback is "discard the downloaded bytes" (done on failure) plus the macOS bundle
restore inside the plugin; product rollback for a bad release is a forward fix plus the feed's
`rollout: 0` / `min_supported_version` kill switches.

## 5. Crash reporting

`codedon-crashmon` is a sidecar staged like the daemons and spawned once per launch; the shell
installs `crash-handler` (the only `unsafe` in the shell, confined to `crash::install_hook`) with a
hook that copies pre-serialised metadata, sends pid/thread/exception facts and requests a minidump.
The monitor outlives the shell and writes:

```
crashes/<unix-ms>-<pid>/{crash.json, dump.dmp, manifest.json}
```

`crash.json` excludes tokens, prompts, scrollback, file contents and absolute workspace paths **by
construction** (the shell never hands them over). The manifest is written last, so its presence
means the record is complete; retention keeps the newest 5 / 30 days / 50 MiB. Nothing is uploaded:
the monitor has no network client and there is no upload path in the module.

## 6. Tests and gates run

Commands (all on this host, Windows 11 26200, toolchain 1.99.0):

| gate | command | result |
| --- | --- | --- |
| build blockers | `cargo check --manifest-path apps/codedon/src-tauri/Cargo.toml --all-targets` | passed; both bundles built |
| `osverify` real positive+negative | `cargo test -p codedon-osverify` | 5 passed (unsigned rejected, tampered copy rejected, a real embedded-signed system binary verifies, wrong publisher reported) |
| version sync | `python tools/check_versions.py` + `--self-test` | passed (tauri.conf = workspace = shell = package.json = 0.1.0; contract stamp parsed) |
| release plumbing | `python tools/test_release_plumbing.py` | passed (manifest both key shapes, unsigned stable refused, nightly allowed) |
| shell crate | `cargo fmt --check`, `cargo clippy --all-targets --features custom-protocol,fake-engine,crash-monitor -D warnings`, `cargo test` with the same features | passed: fmt/clippy clean; 121 lib + 7 supervisor + 4 bindings + 3 event-view + 1 real-crash tests |
| crash record (real crash) | `codedon.exe --crash-demo --data-dir <tmp>` then read `crashes/*/manifest.json` | passed: crash/1 + crash-manifest/1, self-verifying file hashes, pid/exception recorded, pid file present |
| install/uninstall/delete-data | `tools/verify-installer.ps1` against the final NSIS installer | **passed**: 5 sidecars, per-user ARP 0.1.0, data outside `$INSTDIR`, uninstall keeps data, `/DELETEAPPDATA` removes `%LOCALAPPDATA%\\dev.codedon.desktop`, Start Menu shortcut removed |
| upgrade N→N+1 | `tools/verify-upgrade.ps1` with a 0.0.9 installer built from the same tree | **passed**: 0.0.9 -> 0.1.0 installer-over-installer, data preserved, a live staged `codedon-terminald` (pid recorded) survived and still answered after the install tree was replaced |
| workspace gates | `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo test --workspace --locked`, `check_dag.py`, licence gate, THIRD_PARTY drift, UI suite | passed: root clippy 0, root tests 0; DAG 18 crates + 20-check self-test; licence gate rejects the AGPL fixture; THIRD_PARTY drift passes; Vitest 331/331; Playwright not run in this change |

## 7. Signing and notarization: exactly what is unsigned

Measured on this host: **every artifact is unsigned.**

| what | expected signature | observed |
| --- | --- | --- |
| `codedon.exe` (shell) | Authenticode, subject CN `codedon contributors` | `NotSigned` |
| `codedond`, `codedon-mcp`, `codedon-terminald`, `codedon-terminal`, `codedon-crashmon` | Authenticode, same identity | `NotSigned` |
| NSIS installer / MSI | Authenticode | `NotSigned` |
| macOS `.app` / DMG | Developer ID + hardened runtime + notarization + stapled ticket | not built (no macOS host, no Apple credentials) |
| updater artifacts | minisign `.sig` + platform signature | no `.sig` produced; `TAURI_SIGNING_PRIVATE_KEY` absent. The committed public key is a **B7 dev key**; its private key is not in the repository and must be provisioned/rotated before the first release (RELEASE.md §0). |

No thumbprint, Team ID, notarization submission id or `signed: true` has been written anywhere as a
fact. `tools/release.py gate` refuses a `stable` channel with these claims; only `nightly`/`dev` may
publish unsigned, and the release notes must say so. The committed updater **public** key
(`tauri.release.conf.json`) was generated for B7; its private key is deliberately **not in the
repository** and the release job requires `TAURI_SIGNING_PRIVATE_KEY` (see `RELEASE.md` §0).

## 8. Gaps and limits (no-cut ledger)

1. **No signed or notarized artifact exists.** No certificate, Apple account or update key material
   is present. The pipeline paths are written and self-tested; the signatures are `[UNVERIFIED]`.
2. **No macOS command was run on this host.** No `codesign`, `notarytool`, `stapler`, `hdiutil`, no
   DMG build, no universal sidecar (`lipo`), no macOS app launch. Everything macOS is source-read
   and CI-written; the first `macos-15` run discharges it.
3. **No real end-to-end update** (previous → published, relaunch, both signatures). It needs a
   signed feed and credentials; gate G-B7-20, first signed release.
4. **No installed-build clean-VM first run** (G-B7-12) on a machine without a checkout: the launch
   smoke proves the installed app in CI, but the "no Node/Rust/Python, system PATH only" proof is
   still owed by real hardware.
5. **The WebView2 floor** stays at the existing `110.0.1587.0`; it was not re-measured against a
   pinned runtime image.
6. **NSIS MSI coexistence** is not blocked (two different install families); the docs say choose
   one and doctor's two-installation detection is written into the plan but the UI row is not yet
   wired to a registry scan.
7. **Upgrade N→N+1** requires a previous installer artifact. If none is supplied, the CI step is
   skipped with a warning; the first release has no N-1 by definition.
8. **Crash symbolication** (`minidump-stackwalk` resolves a known frame) is not measured; symbols
   are collected as release artifacts in CI, but the gate that proves a shipped dump symbolicates
   is unwired (needs PDB/dSYM staging + a deliberate crash build in the release job).
9. **Successful-install auto-update with a live daemon** is covered by design (staging + attach) and
   by the runtime/staging tests, but the installer-over-live-process proof on a machine with a live
   agent session needs the upgrade artifact + a real feed; recorded, not claimed.
10. **Support bundles** ("Save support bundle" with a shown file list) are deferred; crash records
    are local files and there is no upload path to bundle for.
11. **Linux packaging** stays out of scope (as the research record decided).

## 9. Files added or changed

- `crates/osverify/` (new): platform signature verification; only FFI in the product.
- `apps/codedon/src-tauri/src/{paths,runtime}.rs`, `src/update/{mod,feed,verify}.rs`,
  `src/crash/mod.rs`, `src/crashmon.rs`, `src/commands/{update,crash}.rs` (new);
  `src/{app,lib,platform}.rs`, `src/commands/{mod,allowlist,diagnostics}.rs`,
  `src/terminal/mod.rs`, `Cargo.toml`, `tauri.conf.json`, `tauri.release.conf.json`, `update.json`,
  `capabilities/main.json` (changed).
- `crates/engine/src/data_dir.rs` (identifier root + `data/` child).
- `tools/stage-sidecars.ps1` (five binaries, universal support), `tools/check_versions.py`,
  `tools/release.py`, `tools/test_release_plumbing.py`, `tools/verify-installer.ps1`,
  `tools/verify-upgrade.ps1`, `tools/verify-dmg.sh`, `tools/check_dag.py` (rule).
- `.github/workflows/release.yml` (new), `.github/workflows/ci.yml` (B7 gates + bundle job).
- `LICENSE-NOTICE.txt`; `docs/{RELEASE,installer,DISTRIBUTION}.md`; `docs/PARITY.md`, `README.md`.
- UI: `lib/api/generated/{UpdateStatus,CrashStatus,CrashRecordView,CrashAcknowledgeRequest}.ts`,
  `lib/api/commands.ts`, `lib/model/{updateStatus,doctor,commandsRuntime}.ts`,
  `components/settings/SettingsView.tsx`, tests.

## 10. Reproduce the Windows evidence

```pwsh
$env:PATH = "<rustup toolchain bin>;<cargo bin>;$env:PATH"
pwsh -NoProfile -File tools/stage-sidecars.ps1
cd apps/codedon
pnpm build
pnpm tauri build --bundles nsis,msi --ci
cd ../..
pwsh -NoProfile -File tools/verify-installer.ps1 -Installer apps/codedon/src-tauri/target/release/bundle/nsis/*-setup.exe
python tools/check_versions.py
python tools/test_release_plumbing.py
Get-FileHash apps/codedon/src-tauri/target/release/bundle/nsis/*-setup.exe -Algorithm SHA256
Get-AuthenticodeSignature apps/codedon/src-tauri/target/release/bundle/nsis/*-setup.exe
```
