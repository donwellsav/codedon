# Phase B7 stack research — packaging, signing, notarization, update and crash reporting

*Research record. Written 2026-12-02. Scope: **Phase B7** of [`../PARITY.md`](../PARITY.md) — the packaging
and update row (`NSIS/MSI, notarized DMG, signed updater, first-run permissions`), the old product's
Windows installer and release process (`scraplibrary/docs/installer.md`,
`scraplibrary/docs/distribution.md`, read-only), and the five things a shipped desktop app needs that
the scaffold phases deliberately left unbuilt: a Tauri bundle configuration that actually produces
installers, a signing/notarization order, a signed updater with daemon-session semantics, a crash
reporter, and a first-run/uninstall story.*

Governing decisions are [`../rebuild-core-architecture.md`](../rebuild-core-architecture.md) §9.5
(packaging, signing, updates), §9.6 (crash reporting), §9.7 L1–L4 (platform ADRs), §2.4 (crash and
restart semantics), §8.1 (files on disk), §12 (licences), §15 (R1 macOS is never actually run, R13
signing procurement); [`../DECISIONS.md`](../DECISIONS.md) 1 and 2; the step-6 shell record
([`../scaffold-step6-evidence.md`](../scaffold-step6-evidence.md)), the step-9 terminal record
([`../scaffold-step9-evidence.md`](../scaffold-step9-evidence.md), §9 G9-11 packaging) and the B6
settings record's update seam ([`phase-b6-settings.md`](phase-b6-settings.md) §9.3). PARITY's no-cut
gate applies: the old `MSI 1.1.0, installer tests, signing plan` capability must land in the new app,
and the honest unsigned state must stay honest rather than become a fake claim.

**This document changes no application code and no governing document.** It is a decision input:
recommendation, exact pins, verified facts, measured defects, risks, B7 gates, and a numbered list of
proposed edits to PARITY / architecture / DECISIONS / `tauri.conf.json` (proposed, **not applied**).

Evidence tags are the architecture document's own: `[VERIFIED]` = checked against published metadata,
a source file or a spec, and the check is named; `[MEASURED]` = a number produced by a command on
this machine and quoted with the method; `[PAIR]` = read from a source document or code path, cited;
`[INFERENCE]` = engineering judgement from the evidence; `[PLANNED]` = decided but not yet true of
code; `[UNVERIFIED]` = assumed and must be discharged at the B7 gate named.

**Reference convention.** An unqualified `§n.m` is `docs/rebuild-core-architecture.md` (and `§n.m` of
this record is written "this record §n.m" when the sentence would otherwise be ambiguous; the two
numberings coincide often enough that the sentence's subject is the disambiguator). "Old repo"
means `D:\ai projects\storytold\scraplibrary` (read-only; it is the working product until parity).
"New repo" is `D:\ai projects\storytold\codedon` at scaffold steps 1–10 + B1–B4 (working tree).
New-repo paths are cited as `crates/…`, `apps/codedon/…`, `contract/…`, `docs/…`. Crate sources
quoted below were fetched from crates.io on 2026-12-02 into `target/b7-src/` (git-ignored build
output; the pins are what matter, the extraction is reproducible).

---

## 0. The stack in one page

| layer | chosen | version (2026-12-02) | licence | why in one line |
| --- | --- | --- | --- | --- |
| **bundler** | Tauri CLI `tauri build` with the Tauri 2.13 bundler | `@tauri-apps/cli =2.13.0`, `tauri-cli =2.13.0`, `tauri-bundler =2.11.0` (the CLI pins it) | MIT OR Apache-2.0 | the shell is already Tauri 2.13; the bundler is the only tool that knows the externalBin, sidecar-signing and updater-artifact rules; §4 |
| **Windows primary** | **NSIS per-user installer** (`installMode: "currentUser"`, no elevation) | NSIS **3.13** + `nsis_tauri_utils` **0.6.1**, downloaded and SHA1/SHA256-verified by the bundler | zlib/libpng (NSIS), MIT (plugin) | `%LOCALAPPDATA%\codedon`, Restart-Manager-close, `/UPDATE` reinstall, and the exact artifact `tauri-plugin-updater` installs natively; §4.2 |
| **Windows secondary** | **MSI (WiX 3.14.1)** for managed/enterprise deployment | WiX **3.14.1** (`wix314-binaries`, downloaded by the bundler) | MS-RL (WiX 3) | PARITY names the MSI; Tauri's WiX template is per-machine, so it is an enterprise artifact, not the default install; §4.3 |
| **macOS** | **universal `.app` in a signed, notarized, stapled DMG** + `.app.tar.gz` updater artifact | bundler 2.11 DMG via `create-dmg`'s `bundle_dmg.sh`; codesign/notarytool from Xcode | — | one download for both architectures; the DMG is what a human drags, the tar.gz is what the updater swaps; §4.4 |
| **sidecars** | `bundle.externalBin` for **`codedond`, `codedon-mcp`, `codedon-terminald`, `codedon-terminal`** (all target-triple-suffixed) | bundler rule (see §4.6) | ours | the engine and MCP server are currently *not shipped at all*; the daemons must never be spawned from the install tree; §4.6, §7 |
| **mutable root** | **Tauri's identifier-named local data dir** (`%LOCALAPPDATA%\dev.codedon.desktop`, `~/Library/Application Support/dev.codedon.desktop`), holding engine data, daemon data, `runtime/<sha8>/` staged executables, `bin/` stable MCP path, `crashes/`, `update/` | Tauri `app_local_data_dir()` rule (`dirs::data_local_dir()/identifier`) | ours | today `%LOCALAPPDATA%\codedon` is **both** the NSIS `$INSTDIR` and the engine data dir, and the NSIS "delete app data" checkbox deletes `%LOCALAPPDATA%\<identifier>` — the two must be separated before any release; §7.1 |
| **Windows signing** | **Azure Artifact Signing** (renamed from Trusted Signing in 2026) through `bundle.windows.signCommand = artifact-signing-cli … %1`; fallback: OV/EV cert + `certificateThumbprint` | `artifact-signing-cli` (crate), Windows SDK `signtool` | Apache-2.0 (CLI) | no private key ever touches the repo or the runner disk; Tauri signs inside-out and then the installer; §5.1 |
| **macOS signing** | **Developer ID Application** + hardened runtime + `notarytool submit --wait` + `stapler staple`, app **and** DMG | `tauri-macos-sign =2.5.0` (pinned by the CLI) | — | the bundler notarizes the `.app` but only *codesigns* the DMG (verified in source), so the DMG step is ours; §5.2 |
| **updater** | `tauri-plugin-updater =2.14.1` + minisign key + **platform-signature verification in our shell** | plugin **2.14.1** (2026-10-28), `minisign =0.10.0`, `minisign-verify =0.3.0` (already in the tree via B2) | MIT OR Apache-2.0 / MIT | minisign proves the manifest artifact, the OS proves the publisher; Tauri verifies only the former, so we add `WinVerifyTrust` / `SecStaticCodeCheckValidity` before install; §6 |
| **rollout** | **static feed + client-side cohort gate**, `rollout` read from `Update.raw_json`; `requireSignedVersion: true`; installer `allowDowngrades: false` | plugin 2.14.1 features (verified in source) | — | staged rollout without an update server or an identifier: the cohort is a locally generated bucket, not a user id; §6.3 |
| **crash reporting** | **`codedon-crashmon` sidecar** (out-of-process server) + `crash-handler =0.8.1` client in the shell; local minidump, **never uploaded** | `crash-handler =0.8.1`, `minidumper =0.11.0`, `minidump-writer =0.13.0` (transitive) | MIT OR Apache-2.0 (all three) | a crash hook in the crashing process cannot write a reliable dump; the monitor must outlive it; privacy is local-first by construction; §8 |
| **CI** | hand-written `.github/workflows/release.yml` on `windows-2025` + `macos-15` + `macos-26-intel`, pinned actions, SHA256SUMS, CycloneDX SBOM, licence bundle, artifact attestations, publish gate | see §9.1 (actions pinned at 2026-12-02) | — | the existing `ci.yml` has no release job and `pnpm tauri build` **fails today** (measured, §3.3 D1); the release job must be explicit and refuse unsigned stable releases; §9 |
| **version source** | `tauri.conf.json` `version` is canonical for installer/updater; every other version asserts equality | — | ours | four versions exist today (root workspace, shell crate, `package.json`, `tauri.conf.json`); the bundler and updater read only the last one; §9.4 |

**The six findings that change decisions rather than confirm them** (expanded in §3.3, §5, §6, §7):

1. **The tree cannot produce an installer today, and the first build attempt proves it.** `pnpm exec
   tauri build --bundles nsis --ci` fails after the Vite build with
   `failed to find main binary, make sure you have a 'package > default-run' in the Cargo.toml file`
   because `apps/codedon/src-tauri/Cargo.toml` declares two `[[bin]]` targets and no `default-run`
   `[MEASURED 2026-12-02, this host, tauri-cli 2.13.0]`. Packaging is therefore not "configure and
   ship": the first B7 gate is a build that produces bytes.
2. **`%LOCALAPPDATA%\codedon` is both the NSIS install directory and the engine data directory, and
   the NSIS "delete app data" checkbox deletes a *third* directory that nothing writes.** The NSIS
   template's per-user `$INSTDIR` default is `$LOCALAPPDATA\${PRODUCTNAME}` and its delete-app-data
   path removes `$LOCALAPPDATA\${BUNDLEID}` / `$APPDATA\${BUNDLEID}` (verified in
   `tauri-bundler` 2.11.0 `installer.nsi:348-351, 647-663`), while `crates/engine/src/data_dir.rs`
   and `apps/codedon/src-tauri/src/engine/data_dir.rs` both default to `%LOCALAPPDATA%\codedon`.
   Tauri's own convention is `dirs::data_local_dir()/<identifier>` (`tauri` 2.13.0 `path/desktop.rs`
   and `android.rs` docs). B7 must move every mutable path to the identifier-named directory **and**
   stage every shipped executable outside `$INSTDIR`; §7.1–§7.3.
3. **The engine and the MCP server are not shipped.** `bundle.externalBin` lists only
   `binaries/codedon-terminald` (`tauri.conf.json:61`); `codedond` is discovered as a sibling of the
   app binary or a dev build (`engine/binary.rs:6-17, 96-117`), and `codedon-mcp` is "next to
   `codedond`" (`crates/engine/src/mcp.rs:37-181`). A packaged app would start with no engine at
   all. Worse, a packaged `codedon-mcp` in the install tree is spawned by *agent CLIs* that outlive
   the app: on Windows the running image locks the file and the next NSIS upgrade fails. §7.3 solves
   it with a stable, atomically replaced `bin/codedon-mcp.exe` and hashed staging for the daemons.
4. **Tauri verifies the minisign signature and nothing else, and it does not notarize the DMG.** The
   plugin's `install`/`download` path verifies bytes against the configured minisign pubkey
   (`tauri-plugin-updater` 2.14.1 `updater.rs:896-940`); it never calls `WinVerifyTrust` or
   `SecStaticCodeCheckValidity`. The macOS bundler signs the DMG after creating it but its
   notarization call happens only for the `.app` (`tauri-bundler` 2.11.0 `macos/app.rs:115-151`,
   `macos/dmg/mod.rs:211-227`). Architecture L3 ("framework manifest signature **and** platform
   signature") is therefore ours to implement and ours to prove; §5.4, §5.2.
5. **`requireSignedVersion` (plugin 2.14.1) closes the downgrade hole that the manifest cannot.** The
   endpoint JSON is fetched over TLS but is not signed; the Tauri CLI 2.13.0 now embeds
   `version:<v>` in the minisign trusted comment (`tauri-cli` 2.13.0
   `helpers/updater_signature.rs:120-182`), and the plugin rejects an artifact whose signed version
   differs from the announced version (`config.rs:117-135`). That, plus `allowDowngrades: false` at
   both updater and NSIS levels, is the three-layer downgrade defence; §6.3, §6.4.
6. **Crash reporting is a process design, not a crate choice.** A `crash-handler` closure runs in a
   compromised context and cannot reliably write a multi-megabyte dump; `minidumper` exists because
   the dump must be written by a **monitor process** (verified in `minidumper` 0.11.0 `README.md` and
   `src/{client,server}.rs`). On macOS the crash context carries the crashed task's own `task_t`
   (`crash-context` 0.8.0 `src/mac.rs`), which is why a same-team monitor can dump without
   `task_for_pid` privileges — but the monitor still has to be spawned and outlive the shell; §8.2.

---

## 1. Method

1. Read the governing B7 text first: §9.5 (artifacts, signing order, update manifest, rollback),
   §9.6 (crash reporting, the honesty rule), §9.7 L1–L4, §2.4 (crash/restart semantics and the
   idle gate), §8.1 (files on disk), §12 (licences), §15 R1/R13, and the B6 update seam
   (`phase-b6-settings.md` §9.3) so the `UpdateStatus` shape is fixed before the plugin is wired.
2. Read the **old product**, read-only, for the behaviour and the honesty rules B7 must inherit:
   `scraplibrary/docs/installer.md` (the real per-user WiX 5 MSI: 5,083 files / 172.6 MiB,
   unsigned, ICE 7,424 errors explained, real silent install/uninstall receipts) and
   `scraplibrary/docs/distribution.md` (release/signing/hosting/trust: `release.ps1`,
   `sign-release.ps1` refusing to fabricate a signature, SmartScreen reality, feed order, rollback).
3. Read the **new repo's actual code** where B7 must extend or replace it:
   `apps/codedon/src-tauri/{tauri.conf.json,build.rs,Cargo.toml}`,
   `src/{app.rs,lib.rs,main.rs,menu.rs,smoke.rs}`, `src/commands/{app.rs,allowlist.rs}`,
   `src/engine/{binary.rs,data_dir.rs,supervisor.rs,record.rs}`, `src/terminal/mod.rs`;
   `crates/terminal/src/runtime.rs`; `crates/engine/src/{data_dir.rs,mcp.rs}`;
   `tools/{stage-sidecars.ps1,terminald-survive.ps1,check-licence-gate.ps1}`; `.github/workflows/ci.yml`;
   `deny.toml`, `LICENSES/`, `THIRD_PARTY.md`; `apps/codedon/{package.json,pnpm-lock.yaml}`.
4. Fetched the **published sources** on 2026-12-02 and read the parts that decide behaviour, rather
   than blog posts about them: crates.io metadata for every crate in §2 and the pinned dependency
   graph; and the actual crate sources for `tauri` 2.13.0, `tauri-cli` 2.13.0, `tauri-bundler` 2.11.0,
   `tauri-plugin-updater` 2.14.1, `tauri-macos-sign` 2.5.0, `tauri-utils` 2.11.0, `crash-handler`
   0.8.1, `minidumper` 0.11.0, `minidump-writer` 0.13.0, `crash-context` 0.8.0, `minisign-verify`
   0.3.0, `security-framework` 3.7.0, `windows-sys` 0.61.2. The NSIS/WiX/notarization facts in §4–§5
   are quoted from the code that runs, not from the documentation pages (which lag: the docs still
   say `tauri-action@v1` for one page and `@v0` for another).
5. Read the official Tauri v2 documentation pages for Windows installer, sidecar, DMG, macOS app
   bundle, Windows/macOS signing and the updater (fetched 2026-12-02) and cross-checked every claim
   against the pinned source; where the docs and the source disagree the source wins and the
   discrepancy is noted (e.g. docs say the endpoint variables are `target`/`arch`, the 2.14.1 source
   also searches `{os}-{arch}-{bundle_type}` targets).
6. Checked the **external services** in the critical path: Azure Artifact Signing (formerly Azure
   Trusted Signing; renamed during 2026, docs now at `/azure/artifact-signing/`, CLI
   `artifact-signing-cli`, Tauri docs updated accordingly), Microsoft's SmartScreen reputation
   documentation (EV no longer bypasses SmartScreen; OV and EV behave identically on first
   download), Apple notarization documentation (disk images are a notarizable deliverable), and the
   GitHub-hosted runner image list (macOS 26 arm64 / macOS 26 intel / windows-2025).
7. **Measured the environment and the one cheap load-bearing build**: this host's Windows version,
   WebView2 runtime version, the exact `pnpm tauri build` failure, the shipped-binary sizes, the
   authenticode state of the built artifacts, and the absence of every signing credential
   (`§3.1`). Numbers are `[MEASURED 2026-12-02, PowerShell + pnpm, this host]` and are quoted with
   the command. No macOS command, no signing, no installer was run — those are recorded as
   `[UNVERIFIED]` with the gate that discharges them.
8. Checked the B1–B4 records and the B6 seam for contradictions that change B7's plan. Found three:
   the update type was designed but not implemented (§3.3 D6); the data-dir name is reused as the
   install dir (§7.1); and the step-9 packaging record already requires an updater that "must not
   delete a staged directory whose daemon still answers `ping`" (`scaffold-step9-evidence.md:193-197`)
   — which no code implements yet (§7.4).

---

## 2. Version table (registries and sources read 2026-12-02)

### 2.1 Chosen

| crate / package / tool | pin | published | licence | role |
| --- | --- | --- | --- | --- |
| `tauri` | `=2.13.0` (already pinned) | 2026-11-28 | MIT OR Apache-2.0 | shell SDK; supplies `app_local_data_dir`, `resource_dir`, `restart` |
| `tauri-build` | `=2.8.0` (already pinned) | 2026-11-28 | MIT OR Apache-2.0 | build script; command allowlist + config embedding |
| `@tauri-apps/cli` / `tauri-cli` | `=2.13.0` (already installed) | 2026-11-28 | Apache-2.0 OR MIT | `tauri build`, `signer generate`, `signer sign --app-version` |
| `tauri-bundler` | `=2.11.0` (pinned **by** the CLI) | 2026-11-28 | MIT OR Apache-2.0 | NSIS/WiX/DMG/app bundling, updater artifacts, sidecar signing |
| NSIS toolchain | **3.13** + `nsis_tauri_utils` **0.6.1** | downloaded by the bundler | zlib/libpng; MIT | the installer compiler; SHA1/SHA256-verified (`nsis/mod.rs:120-153`) |
| WiX toolchain | **3.14.1** (`wix314-binaries`) | downloaded by the bundler | MS-RL | MSI only (`msi/mod.rs:38-52`) |
| `tauri-plugin-updater` | `=2.14.1` | 2026-10-28 | MIT OR Apache-2.0 | update check/download/install; minisign verification; `requireSignedVersion` |
| `tauri-plugin-process` | **not adopted** (`2.4.0` exists) | 2026-09-26 | MIT OR Apache-2.0 | `app.restart()` needs no plugin; fewer permissions |
| `minisign` | `=0.10.0` (already in the root lock) | 2026-09-25 | MIT | local key generation/backup tooling and the B2 receipt path |
| `minisign-verify` | `=0.3.0` (already in the root lock; plugin uses it) | 2026-09-25 | MIT | signature verification (updater + receipts) |
| `windows-sys` | `=0.61.2`, features `Win32_Security_WinTrust`, `Win32_Security_Cryptography_Certificates` | 2026-11-30 (0.101 windows crate is separate) | MIT OR Apache-2.0 | `WinVerifyTrust` + signer identity for the Windows platform check |
| `security-framework` | `=3.7.0`, feature `os::macos::code_signing` | 2026-02-20 | MIT OR Apache-2.0 | `SecStaticCode`/`SecStaticCodeCheckValidity` for the macOS platform check |
| `crash-handler` | `=0.8.1` | 2026-09-25 | MIT OR Apache-2.0 | in-process crash event hook (Windows SEH, macOS exception ports) |
| `minidumper` | `=0.11.0` | 2026-07-20 | MIT OR Apache-2.0 | client/server IPC + `MinidumpBinary`; pulls `minidump-writer` 0.13 |
| `minidump-writer` | `0.13.0` (transitive) | 2026-07-20 | MIT | writes the dump; `README` support table: windows-msvc ✅, apple-darwin x86_64 + aarch64 ✅ |
| `cargo-cyclonedx` | `=0.5.10` | 2026-11-06 | Apache-2.0 | Rust SBOM (CycloneDX 1.6) for the release |
| `@cyclonedx/cyclonedx-npm` | `=7.0.1` | (npm latest) | Apache-2.0 | web-app SBOM |
| `minidump-stackwalk` | `0.27.0` | 2026-08-11 | MIT | CI proof that a dump symbolicates (crash gate) |
| `dump_syms` | `2.3.9` | 2026-08-14 | MIT OR Apache-2.0 | macOS symbols in Breakpad format if we publish them |
| `artifact-signing-cli` | current crate release | — | Apache-2.0 | Windows signing via Azure Artifact Signing (Tauri's documented `signCommand`) |
| GitHub Actions | see §9.1 | 2026-12-02 | — | release pipeline, pinned by commit as the repo already does |

### 2.2 Evaluated and rejected, or explicitly deferred

| candidate | version | licence | decision |
| --- | --- | --- | --- |
| `tauri-apps/tauri-action` | `action-v1.0.0` (2026-06-29) | MIT | **rejected for v1.** It builds, uploads and generates `latest.json` (options: `uploadUpdaterJson`, `updaterJsonPreferNsis`, `uploadUpdaterSignatures`), which is convenient but owns the release shape. B7's feed needs extra fields (`channel`, `rollout`, `min_supported_version`, artifact SHA-256 and platform-signature hashes) and a publish gate that the action hides inside one step. A hand-written job keeps the repo's existing explicit-CI style and one manifest generator. Evaluate again if the matrix grows. |
| `apple-codesign` (`rcodesign`) | `0.29.0` (2024-11-29) | **MPL-2.0** | **rejected.** MPL is only tolerated as a written per-crate exception for unmodified *transitive* crates (`deny.toml:105-161`); a direct build-time dependency would need a new exception for no capability we lack (Tauri already signs; `security-framework` verifies at runtime). |
| `authenticode` crate | `0.6.0` | MIT OR Apache-2.0 | **rejected.** Its README states it does not verify signatures (data structures only). Verification is `WinVerifyTrust` through `windows-sys`. |
| `winverifytrust` crate | not found on crates.io | — | **rejected** (does not exist); `windows-sys` 0.61.2 has the API. |
| Electron / squirrel / custom NSIS | — | — | **rejected with the UI decision** (§9.5 L2): the shell is Tauri and the updater installs Tauri's NSIS natively. |
| `cargo-dist` MSI | — | — | **rejected** (architecture §9.5): WiX 3, machine-wide `%ProgramFiles%`, binaries-only — not our artifact shape. |
| `tauri-plugin-log` | `2.10.2` | MIT OR Apache-2.0 | **not adopted in B7.** The shell already has Rust-side `tracing`; logs stay files under the data root, written by the shell/engine, not by a JS-accessible plugin (the webview has no log API by design, §9.4). |
| In-app "download and update now" without a platform-signature check | — | — | **rejected by L3.** Trusting the minisign signature alone means a second trust root that no OS validates. |
| Notarizing the app only, shipping an unsigned DMG | — | — | **rejected.** A downloaded DMG is quarantined; the DMG should carry a ticket so `spctl -a -t open` and `stapler validate` pass, and the architecture's proof list names the DMG explicitly (§9.5). |
| Machine-wide install as the default | — | — | **rejected** (§9.5 L2): device-wide MSI requires elevation and fights developer permissions; it exists only for managed deployment. |
| Auto-upload of crash dumps | — | — | **rejected by §9.6 and §12.3.** A minidump is a memory snapshot; local-first, explicit bundle, never silent. |

### 2.3 What is *not* a version question

- **NSIS per-user semantics, the `$LOCALAPPDATA` default, Restart Manager, `/UPDATE`,
  `/DELETEAPPDATA`** — these are the template's behaviour (`installer.nsi`, `includes/process.nsh`),
  not a dependency choice. §4.2 describes them; changing them means forking the template.
- **Windows MSI is per-machine in Tauri's WiX template** (no per-user install mode exists in
  `WixSettings`), so the old repo's per-user WiX 5 recipe is *not* portable to Tauri without a custom
  template. That is a product decision, not a version.
- **The macOS minimum system version** is a product policy (currently `15.0` in `tauri.conf.json:77`),
  and the CLI feeds it to the compiler as `MACOSX_DEPLOYMENT_TARGET`
  (`tauri-cli` 2.13.0 `build.rs:117-119`); Tauri's default is `10.13`. §4.4.
- **The Windows signing identity** (organization vs individual, Azure tenant, OV vs EV) is
  procurement, tracked as R13 in the architecture; it gates the release, not the code.
- **The updater feed host** (GitHub Releases vs static host) is a hosting decision; the feed format
  and verification are the code.

---

## 3. What exists today, and what B7 has to change

### 3.1 Baseline (honest, measured)

| fact | value | evidence |
| --- | --- | --- |
| bundle config exists but was never exercised | `bundle.targets: ["nsis","msi","app","dmg"]`, `externalBin: ["binaries/codedon-terminald"]`, `windows.webviewInstallMode: downloadBootstrapper`, `nsis.installMode: currentUser`, `macOS.minimumSystemVersion: "15.0"`, `hardenedRuntime: true`, DMG layout | `apps/codedon/src-tauri/tauri.conf.json:44-86` |
| `pnpm tauri build` result | **fails** after the Vite build: `failed to find main binary, make sure you have a 'package > default-run' in the Cargo.toml file` | `[MEASURED 2026-12-02]` `pnpm exec tauri build --bundles nsis --ci` (this host, tauri-cli 2.13.0); log at `target/b7-tauri-build.log` |
| shell binaries | two `[[bin]]` targets (`codedon`, `codedon-fake-engine`), no `default-run`; `tauri-build =2.8.0`, `tauri =2.13.0`, 9 plugins pinned; release profile `lto=thin, codegen-units=1, strip=symbols, panic=unwind` | `apps/codedon/src-tauri/Cargo.toml:19-29, 40-56, 102-106` |
| engine/daemon binaries | `codedond` release **7.44 MiB**, `codedon-terminald` release **2.62 MiB**, `codedon-terminal` CLI **1.21 MiB**, shell **debug** 38.11 MiB (no shell release built yet) | `[MEASURED]` file sizes in `target/release`, `src-tauri/binaries`, `src-tauri/target/debug` |
| signature state | every built exe is `NotSigned`; no `~/.tauri` key, no `APPLE_*`/`TAURI_SIGNING_*`/`AZURE_*` env; `signtool` and `makensis` are not on PATH. Tauri downloads NSIS/WiX on demand; a stale **NSIS 3.11** cache (created 2026-06-22, not the 3.13 the 2.13 bundler wants) exists under `%LOCALAPPDATA%\tauri`, and no `WixTools`/`NSIS-3.13` cache exists yet (the failed build never reached the tool download) | `[MEASURED]` `Get-AuthenticodeSignature`, `Get-Command`, env scan, `%LOCALAPPDATA%\tauri` inventory |
| host | Windows 11 26200, WebView2 **158.0.4370.45**, Node 26.13.0, pnpm 12.9.1, tauri-cli 2.13.0, rustup 1.29.1 with toolchain 1.99.0 (cargo/rustc not on the default PATH of this shell) | `[MEASURED]` `pnpm exec tauri info`, OS query |
| CI today | 6 jobs: MSRV, scaffold gates (windows-2025 + macos-14), terminal daemon + survive proof, UI + shell gates, launch smoke (Windows), opt-in real LSP. **No release job, no bundling, no signing, no artifact upload.** The UI job stages the sidecar before `tauri-build` runs | `.github/workflows/ci.yml:21-306, 308-443, 445-523, 525-550`; sidecar staging `:387-391` |
| runtime staging | `stage_sidecar` (+`current.json` marker + SHA-256 verification) exists for `codedon-terminald`; the shell attaches to a live older daemon instead of killing it; **no sweep/cleanup function exists** | `crates/terminal/src/runtime.rs:1-20, 135-176, 229-300`; grep for `sweep|cleanup|retain|prune` finds none |
| engine discovery | explicit → `CODEDON_ENGINE_BIN` → sibling `codedond.exe` / macOS `../Resources` → dev `target/{debug,release}`; **`PATH` deliberately not searched** | `apps/codedon/src-tauri/src/engine/binary.rs:6-17, 96-134` |
| data dirs | engine: `%LOCALAPPDATA%\codedon` / `~/Library/Application Support/codedon`; terminald: `%LOCALAPPDATA%\codedon\terminald` (vendored default) or explicit; runtime: `…\codedon\runtime\<sha8>`; architecture §8.1 documents the same root | `crates/engine/src/data_dir.rs:28,130`; `crates/terminal/src/runtime.rs:137-176`; `§8.1` |
| update seam | B6 specifies `UpdateStatus` and returns `unconfigured`; **no updater plugin, command or config exists** | `phase-b6-settings.md:1246-1264`; `apps/codedon/src-tauri/src/commands/allowlist.rs` has no `update_*` |
| crash reporting | absent; `CRASH`-related code is only the engine's catch-panic layer and the supervisor restart banner | `crates/engine` (CatchPanicLayer), `src/engine/supervisor.rs:1-23`; architecture §9.6 plans it |

### 3.2 The old product's B7 inventory (the parity source) and its disposition

| old capability | old evidence | B7 disposition |
| --- | --- | --- |
| per-user MSI 1.1.0 (WiX 5), no elevation, `%LOCALAPPDATA%\codedon` | `installer.md:24-26, 282-341` — 5,083 files / 172.6 MiB; real silent install + uninstall receipts; ARP row + Start Menu + desktop shortcut; user data untouched | **replaced by NSIS per-user as primary**, MSI kept as a signed per-machine enterprise artifact (§4.2–§4.3). The *checks* are ported: install receipt, no-elevation, data retained, ARP row, shortcuts |
| ICE validation recorded even when not clean | `installer.md:55-62, 368-386` (ICE38/91/64/60/61 explained, not suppressed) | **retained as a rule**: any MSI warning we do not fix is recorded with its meaning (§4.3) |
| update manifest + checker (`update.json`, `check-updates.ps1`) | `installer.md:413-444`; `distribution.md:272-306` | **replaced** by the Tauri manifest + plugin (§6), with the old honesty rules kept: feed published last, SHA-256 recorded, version pinning/rollback documented (§6.6, §9.6) |
| signing plan with no fabricated signature | `installer.md:397-411`; `distribution.md:163-266` (`sign-release.ps1 -WhatIf` prints "no certificate configured - artefacts remain unsigned") | **ported**: the release job prints `::warning::` and refuses a signed-required channel; no signature, thumbprint or claim is ever invented (§5.5, §9.7) |
| release packaging + `SHA256SUMS` + `release.json` + immutability | `distribution.md:28-162, 417-451` | **ported** into the release job: checksums, SBOM, licence bundle, attestations, publishing order (§9.3, §9.6) |
| SmartScreen/hosting/trust model documented | `distribution.md:247-266, 435-451` | **ported** to the user-facing docs and the About dialog; the first-download warning is stated, not hidden (§5.1, §10.1) |
| first-run prerequisites (no Python, stripped PATH proof) | `installer.md:342-366` (16/16 checks with Python removed) | **replaced by WebView2 + our own binaries**; the analogous new proof is "installed app starts and connects with no checkout present" (§10.1, G-B7-12) |
| uninstall leaves `%APPDATA%` state | `installer.md:335-338` | **kept and made honest**: data retention is the default, deletion is an explicit checkbox, and the checkbox actually deletes our data dir (today it would not) (§7.7) |
| MSI upgrade/repair not exercised (recorded gap) | `installer.md:497-522` ("Repair and upgrade were not exercised") | **B7 must exercise them**, or record the same gap again: upgrade N→N+1 and uninstall on both installers are gates (§12) |

### 3.3 Defects and gaps in the shipped path (each becomes a B7 gate)

- **D1 — no bundle can be produced (P0, measured).** Two bins and no `default-run` make `tauri build`
  abort. Fix: `default-run = "codedon"` in `apps/codedon/src-tauri/Cargo.toml` **and** an explicit
  `--bin codedon`/`--no-default-features` story for the test double (the fake engine must never be a
  bundle candidate). Gate G-B7-1.
- **D2 — `codedond` and `codedon-mcp` are not in `externalBin`.** A packaged app has no engine; the
  MCP server is missing for every agent config. Fix: add all four binaries to `externalBin` and stage
  them per target triple (including `-universal-apple-darwin` for the macOS universal build). Gate
  G-B7-2.
- **D3 — install dir and data dir collide; the "delete app data" checkbox is a lie.** §7.1. Gate
  G-B7-6 (install/uninstall + delete-app-data test).
- **D4 — the engine runs from `$INSTDIR`.** Even with the daemons staged, `codedond` is spawned as a
  sibling of the app (`engine/binary.rs:96-117`), so an installer upgrade can hit a locked
  `codedond.exe` on Windows. Fix: stage the engine like the daemons (§7.3). Gate G-B7-8.
- **D5 — no cleanup for staged runtime dirs.** Every update adds `<data>/runtime/<sha8>/` (~11 MiB
  total for daemon+CLI, more once the engine is staged) and nothing prunes it; step-9's own rule
  forbids deleting a dir whose daemon is alive. Fix: a sweep with an explicit keep-set (§7.4). Gate
  G-B7-9.
- **D6 — the update surface does not exist.** No `tauri-plugin-updater`, no `plugins.updater` config,
  no `update_status` command, no menu item. The B6 type is the contract (§6.2). Gate G-B7-13.
- **D7 — no release pipeline, no version gate.** Four version fields exist (root workspace
  `[workspace.package] version`, shell crate `[package] version`, `package.json`, `tauri.conf.json`);
  only the last one drives the installer/updater. Gate G-B7-15.
- **D8 — no crash path.** A shell crash today shows the supervisor's diagnostics dialog for an
  *engine* crash and nothing for itself; no dump, no report, no support bundle. Gate G-B7-16.
- **D9 — the shell's release profile strips symbols**, so a shipped dump would resolve to
  module+offset only; symbols are a release artifact question, not a build preference. Gate G-B7-17.
- **D10 — the About panel's "check for updates" must not become a dead control.** B6's rule (no dead
  controls) means `unconfigured` has no button; once configured, the row has Check/Download/Restart.
  Gate G-B7-14.

### 3.4 What B7 does **not** have to build

- **No new engine routes.** Updates and crashes are shell-local (the shell owns the OS). The only
  engine-visible change is the crash event the engine already writes to its own log/ring; B7 records
  it, the supervisor's restart banner already explains it. If the support bundle needs engine facts it
  reuses `/v1/health` and `doctor` (B6). No contract revision is proposed.
- **No auto-update of `terminald` in place.** The daemon is versioned and attached, not upgraded in
  place (§7.5); the Unix handover (pinned in step 9) stays an explicit action. Windows has no
  handover; that hole is entered in the parity/limitations record, not papered over.
- **No Linux packaging.** x64 Windows and arm64+x86_64 macOS only. Linux asks for `.deb`/`.rpm`/AppImage
  and a different updater trust story; out of scope here.
- **No MSI-based updater path.** The updater uses NSIS on Windows by design (§9.5); the MSI is for
  first install by a managed-deployment tool. `createUpdaterArtifacts` will still sign the MSI if it
  is built, but the feed points at the NSIS artifact (`updaterJsonPreferNsis` equivalent in our own
  manifest generator).
- **No telemetry.** Not in the updater, not in the crash reporter, not at first run.
- **No portable zip in B7.** The architecture lists a portable zip as an optional artifact; it is
  deferred because a zip has no installer, no uninstaller and no upgrade story, and it would need its
  own "run the staged daemons from this folder" mode. NSIS + MSI + DMG cover the parity requirement;
  the zip returns only if a user needs a no-install copy.

---

## 4. Tauri bundler 2.13: artifacts, config, and the exact toolchain it downloads

### 4.1 What the pinned bundler actually does

All of the following is read from `tauri-bundler` **2.11.0** (the version `tauri-cli` 2.13.0 pins with
`=2.11.0`) and `tauri-utils` 2.11.0's config schema:

| fact | value | source |
| --- | --- | --- |
| NSIS compiler | **NSIS 3.13** from `tauri-apps/binary-releases`, cache dir `NSIS-3.13`, zip SHA1 `DB14F8AF…`, `NSIS.exe` SHA1 `6D45D4E8…`; env override `NSIS_PATH` | `src/bundle/windows/nsis/mod.rs:50-71, 142-153` |
| NSIS plugin | `nsis_tauri_utils` **0.6.1**, SHA256-verified, copied into the output for signing | `nsis/mod.rs:120-125, 254-277` |
| WiX | **WiX 3.14.1** zip from `wixtoolset/wix3` release `wix3141rtm`, SHA256 `6ac824e1…`, required files `candle.exe`, `light.exe`, `wix.dll`, `WixUIExtension.dll`, `WixUtilExtension.dll`; cache dir `WixTools-3.14.1` | `msi/mod.rs:38-74` |
| WebView2 | bootstrapper URL `https://go.microsoft.com/fwlink/p/?LinkId=2124703`; fixed-runtime guidance; offline installers for x86/x64 are discovered by following the Microsoft fwlink and parsing the final URL | `windows/util.rs:19-73` |
| tools dir | `target/.tauri` (or the platform cache dir); a warning explains the WOW64 problem when the project lives under `C:\Windows`; `bundle.useLocalToolsDir: true` forces the local dir | `windows/util.rs:248-320`; `tauri-utils` config `use_local_tools_dir` |
| artifact names | NSIS `{productName}_{version}_{arch}-setup.exe`; MSI `{productName}_{version}_{arch}_{language}.msi`; DMG `{productName}_{version}_{arch}.dmg` (`x64` / `aarch64` / `universal`); macOS app `{productName}.app`; updater: macOS `{productName}.app.tar.gz`, Windows reuses the installer itself with `.sig` (v2 mode) | `nsis/mod.rs:761-776`; `msi/mod.rs:238-254`; `dmg/mod.rs:52-68`; `updater_bundle.rs:48-78`; `bundle.rs:227-266` |
| updater artifacts | `createUpdaterArtifacts: true` → macOS app is always archived to `.app.tar.gz`; NSIS/MSI are self-contained and only get `.sig`; `"v1Compatible"` additionally zips installers (`.msi.zip`, `-setup.exe.zip`) | `bundle.rs:227-266`; `tauri-utils` `config.rs:1843-1868` |
| `createUpdaterArtifacts` default | `false` | `tauri-utils` `config.rs:1855-1859` |
| binary patching | the bundler patches the main executable with the bundle type unless `--no-binary-patching`; patching invalidates a pre-existing signature, so **Tauri must be the signer**, not a pre-sign step | `tauri-cli` `bundle.rs:150-165`, CLI help for `--no-binary-patching` |
| macOS deployment target | `minimumSystemVersion` is exported to cargo as `MACOSX_DEPLOYMENT_TARGET` | `tauri-cli` 2.13.0 `build.rs:117-119` |
| DMG bundler | `create-dmg`'s `bundle_dmg.sh`, Finder-driven via AppleScript; in CI it appends `--skip-jenkins`; `TAURI_BUNDLER_DMG_IGNORE_CI=true` bypasses; a Finder-authorisation failure (-1743) has a named hint | `macos/dmg/mod.rs:87-209, 236-243` |
| DMG signing | `codesign` the DMG after creation; **no notarization call** | `macos/dmg/mod.rs:211-227` |
| app signing | skip with `--no-sign` (warn); otherwise sign frameworks + external binaries + app inside-out, then `notarize`/`notarize_without_stapling` | `macos/app.rs:100-151` |
| Windows signing | `certificateThumbprint`/`digestAlgorithm`/`timestampUrl`/`tsp` → `signtool`; or `signCommand` with `%1`; `TAURI_WINDOWS_SIGNTOOL_PATH` override; sidecar binaries already signed are skipped | `windows/sign.rs`; `tauri-utils` `config.rs:1301-1395` |
| unsigned Windows build | not an error: logs `Signing, by default, is only supported on Windows hosts … skipping signing the installer` and produces the artifact | `nsis/mod.rs:823-829` |

**Choice.** Keep the bundler and its downloaded toolchains; do **not** vendor NSIS/WiX (the SHA
verification is the bundler's job). Record the exact NSIS 3.13 / WiX 3.14.1 pins in the release notes
so a reproducible installer build names its tools.

### 4.2 Windows NSIS per-user: the behaviour we are buying

`installer.nsi` is a 23.5 KB template. The facts that matter to codedon's design:

| behaviour | detail | source |
| --- | --- | --- |
| install mode | `currentUser` (our config) → `RequestExecutionLevel user`; per-user `$INSTDIR = $LOCALAPPDATA\${PRODUCTNAME}`; `perMachine`/`both` are the other options | `installer.nsi:150-177, 335-351` |
| "app is running" | `CheckIfAppIsRunning` uses the Windows Restart Manager (`RmStartSession`/`RmShutdown`) on `$INSTDIR\codedon.exe`: interactive mode asks, passive/silent mode force-shuts it down and reports the reason if it cannot | `includes/process.nsh:17-70`; called at `installer.nsi:407` and `:561` |
| upgrade | reads the previous `DisplayVersion` (WiX install first, then NSIS `UNINSTKEY`), `SemverCompare`; with `allowDowngrades: false` a downgrade aborts in silent/passive/update modes and is refused on the reinstall page in interactive mode | `installer.nsi:362-380`; `tauri-utils` `config.rs:1353-1363` (default **true**) |
| upgrade mode | `/UPDATE` makes the installer run the old uninstaller with `/UPDATE` first, then install; shortcuts and autostart are preserved during an update | `installer.nsi:536-539, 601-645` |
| uninstall data | program files, resources, external bins, `uninstall.exe`, `$INSTDIR`, ARP row, shortcuts, autostart entry; **user data is deleted only when the "Delete app data" checkbox (or `/DELETEAPPDATA`) was chosen**: `RmDir /r "$APPDATA\${BUNDLEID}"` and `RmDir /r "$LOCALAPPDATA\${BUNDLEID}"` | `installer.nsi:555-674`, especially `647-663` |
| leftover data | `RMDir "$INSTDIR"` (no `/r`) fails when unknown files remain, which today would leave the **whole install tree** behind because data lives inside it | `installer.nsi:596-599` + §7.1 |
| hooks | `installerHooks` `.nsh` supports `NSIS_HOOK_PREINSTALL`, `POSTINSTALL`, `PREUNINSTALL`, `POSTUNINSTALL`, `PREFINISHPAGE`; `${__FILEDIR__}` is the generated-script dir inside macros (capture it at top level) | `tauri-utils` `config.rs:628-660`; Tauri docs "Extending the Installer" |
| WebView2 | default `downloadBootstrapper` (silent); `embedBootstrapper` (+~1.8 MB, better Windows 7), `offlineInstaller` (+~127 MB), `fixedRuntime` (+~180 MB), `skip`; `minimumWebview2Version` triggers a bootstrapper run when the installed Evergreen runtime is older | `tauri-utils` `config.rs:1250-1299, 1364-1368`; `windows/nsis/includes/webview2.nsh` |
| installer target | default `x86-unicode` (32-bit installer that can install a 64-bit app); `amd64-unicode` produces a native 64-bit installer and 64-bit plugins | `tauri-bundler` `settings.rs:573-580`; `tauri-utils` `NsisInstallerTarget` |

**Choice.** `installMode: "currentUser"`, `installerTarget: "amd64-unicode"` (x64-only product; a
32-bit installer gains nothing and every plugin copy in a 64-bit process is one more thing to explain),
`languages: ["English"]` for B7 with `displayLanguageSelector: false`, `allowDowngrades: false`,
`webviewInstallMode: downloadBootstrapper` (the app requires WebView2 Evergreen; embedding 127 MB for
offline installs is a v2 decision), and `minimumWebview2Version` **raised from `110.0.1587.0` to the
oldest runtime we actually test** (the existing value is a Feb-2023 floor; this host runs
158.0.4370.45, `[MEASURED]`). The exact floor is an `[UNVERIFIED]` item until the WebView2 parity
suite runs on a pinned runtime image (§10.1, G-B7-12).

### 4.3 Windows MSI (WiX 3.14.1): enterprise secondary, with its limits stated

- **Tauri's MSI is per-machine.** `WixSettings` has no install-mode field; the template installs to
  `Program Files` with elevation. That is a *different product shape* from the old repo's per-user
  WiX 5 MSI, and it is acceptable only because the MSI is no longer the default: enterprise
  deployment (Intune/SCCM) wants machine-wide, and the per-user default is NSIS.
- Pin the upgrade identity: `wix.upgradeCode` must be set explicitly (Tauri otherwise derives a v5
  UUID from `<productName>.exe.app.x64`; the CLI can print the derived value with
  `tauri inspect wix-upgrade-code`). A product rename must not silently fork the upgrade family.
- Version fields with hard limits: MSI `ProductVersion` is `major.minor.patch.build`, major/minor ≤
  255, patch/build ≤ 65535 (`msi/mod.rs:309-336`). A date-based version scheme would break it;
  semver is fine.
- **ICE validation**: Tauri does not run `light.exe` with ICE validation in its normal path (and the
  old repo's 7,424 ICE findings were structural for its harvested per-user payload). B7's rule: if we
  claim the MSI is tested, we run a silent install/uninstall and record the result; ICE findings are
  recorded if someone runs a validation pass, not claimed clean.
- **Coexistence**: NSIS per-user and MSI per-machine can both be installed. B7 does not attempt to
  block that (two different Windows Installer families), but the doctor check reports "two codedon
  installations detected" with both paths (§10.3, G-B7-18), and the release notes say "choose one".
- The MSI must be signed (same identity as the exe) and the ARP row/`DisplayVersion` must come from
  the same version source (§9.4).

### 4.4 macOS: the app bundle, universality, hardened runtime, and the DMG

| decision | detail | source |
| --- | --- | --- |
| app layout | `Codedon.app/Contents/{Info.plist,MacOS/,Resources/,_CodeSignature/,Frameworks/,PlugIns/,SharedSupport/}`; external binaries are copied into `Contents/MacOS/` and signed with the app identity; resources go to `Contents/Resources/` | `macos/app.rs:6-25, 71-120, 165-178` |
| universal | `--target universal-apple-darwin` (requires both `aarch64-apple-darwin` and `x86_64-apple-darwin` installed); sidecars for a universal build are named `…-universal-apple-darwin` and must themselves be universal (the config doc names `sqlite3-universal-apple-darwin` as the example) | `tauri-cli` help (`-t`); `tauri-bundler` `settings.rs:820-832` |
| minimum system version | our config says `15.0`; Tauri's default is `10.13`; the CLI exports it as `MACOSX_DEPLOYMENT_TARGET` so Rust code and sidecars are compiled for it | `tauri.conf.json:77`; `tauri-cli` `build.rs:117-119`; Tauri docs "Minimum system version" |
| hardened runtime | `hardenedRuntime: true` → `codesign --options runtime` on the app; this is required for notarization | `tauri.conf.json:78`; `macos/sign.rs:54-68`; `tauri-macos-sign` `keychain.rs:191-233` |
| entitlements | none set today. The app needs none for WKWebView. The *computer-use helper* (a later phase) needs TCC grants (Accessibility, Screen Recording), and §7.5 already requires the helper to be signed inside the app bundle so grants survive updates — TCC identity is the bundle, not the helper path | `tauri-utils` `MacOsSettings::entitlements`; `§7.5` |
| signing order | inside-out: frameworks + external binaries first, then the app; `xattr -cr` is run first because Finder attributes break `codesign` | `macos/app.rs:120-132` |
| notarization | `xcrun notarytool submit <app> --wait`, then `xcrun stapler staple -v <app>`; auth via `APPLE_ID`+`APPLE_PASSWORD`+`APPLE_TEAM_ID` or `APPLE_API_KEY`+`APPLE_API_ISSUER`+`APPLE_API_KEY_PATH`; `--skip-stapling` exists for long first notarizations | `tauri-macos-sign` `lib.rs:122-268`; Tauri docs "Notarization" |
| DMG | created by `bundle_dmg.sh` (Finder/AppleScript), then **codesigned only**; the app inside is already notarized+stapled | `macos/dmg/mod.rs:185-227` |
| ad-hoc signing | `signingIdentity: "-"` produces an ad-hoc signature; needed on Apple Silicon for any unsigned-from-internet app, but it is **not** notarized and Gatekeeper still blocks | Tauri docs "Ad-Hoc Signing"; `macos/dmg/mod.rs:213-215` |

**Choice.** Universal `.app` (`minimumSystemVersion: "15.0"` kept for now; the falsifier is real
hardware testing on macOS 15/26, and a user base still on 14 would force it down), hardened runtime,
no entitlements in B7, DMG notarization added in CI (§5.2), and `signingIdentity: "-"` as the
explicit unsigned-dev fallback so a locally built app at least launches on Apple Silicon. The macOS
minimum interacts with the sidecars: build `codedon-terminald`/`codedond` with the same deployment
target in CI so the app does not claim 15.0 while a sidecar quietly requires 26.

### 4.5 The `tauri.conf.json` B7 proposes (config only, not applied)

```jsonc
{
  "bundle": {
    "active": true,
    "targets": ["nsis", "msi", "app", "dmg"],
    // B7: updater artifacts = the .app tar.gz on macOS and the NSIS installer on Windows
    "createUpdaterArtifacts": true,
    // B7: the engine, MCP server, terminal daemon and terminal CLI all ship
    "externalBin": [
      "binaries/codedond",
      "binaries/codedon-mcp",
      "binaries/codedon-terminald",
      "binaries/codedon-terminal"
    ],
    // B7: licences and the third-party ledger travel with the app (About dialog + release audit)
    "resources": {
      "../../../LICENSES": "LICENSES",
      "../../../THIRD_PARTY.md": "THIRD_PARTY.md",
      "../../../THIRD_PARTY-WEB.md": "THIRD_PARTY-WEB.md"
    },
    "windows": {
      "webviewInstallMode": { "type": "downloadBootstrapper" },
      "minimumWebview2Version": "<oldest tested Evergreen, see §10.1>",
      // B7: never install an older build over a newer one
      "allowDowngrades": false,
      // B7: Azure Artifact Signing; "%1" is the file Tauri asks us to sign.
      // Absent in a local/unsigned build; the release job refuses to publish unsigned.
      "signCommand": "artifact-signing-cli -e <endpoint> -a <account> -c <profile> -d codedon %1",
      "nsis": {
        "installMode": "currentUser",
        "installerTarget": "amd64-unicode",
        "languages": ["English"],
        "displayLanguageSelector": false,
        // B7: pre-uninstall hook stops only idle daemons and never deletes data
        "installerHooks": "./windows/hooks.nsh"
      },
      "wix": {
        "language": ["en-US"],
        // B7: pin the upgrade family; do not derive it from the product name
        "upgradeCode": "<printed by `tauri inspect wix-upgrade-code` and recorded>"
      }
    },
    "macOS": {
      "minimumSystemVersion": "15.0",
      "hardenedRuntime": true,
      // unsigned local builds only; never set in a released build
      // "signingIdentity": "-",
      "dmg": { "windowSize": { "width": 660, "height": 400 },
               "appPosition": { "x": 180, "y": 170 },
               "applicationFolderPosition": { "x": 480, "y": 170 } }
    }
  },
  "plugins": {
    "updater": {
      "endpoints": ["https://<feed-host>/codedon/<channel>/latest.json"],
      "pubkey": "<base64 minisign public key from `tauri signer generate`>",
      "requireSignedVersion": true,
      "allowDowngrades": false,
      "windows": { "installMode": "passive" }
    }
  }
}
```

Notes on the proposed config:

- `createUpdaterArtifacts` is **`false` by default**, and `tauri build` *fails* when updater artifacts
  are requested but `TAURI_SIGNING_PRIVATE_KEY` is absent while a `pubkey` is configured
  (`tauri-cli` `bundle.rs:237-320`: "A public key has been found, but no private key"). An unsigned
  local build must therefore override the config (`--config '{"bundle":{"createUpdaterArtifacts":false}}'`
  or a `tauri.windows.conf.json`/`tauri.macos.conf.json` overlay), and CI must not rely on an
  accidental env var. §5.5 gives the matrix.
- `signCommand` is a string command; it is only correct when the CLI is on the runner PATH. The
  argument form `%1` is replaced with the binary path by Tauri. The endpoint/account/profile names are
  release-environment values, not repository secrets.
- `resources` cannot contain an absolute path; `../../../LICENSES` resolves inside
  `apps/codedon/src-tauri`, so the bundler copies the whole directory. The exact resource map must be
  checked against `tauri_bundler` `resources` semantics (`maps` and directories) at the gate; a failed
  resource map is a hard bundle error, which is what we want.
- The macOS `signingIdentity` and Windows `signCommand`/thumbprint stay **out** of the committed
  config; they arrive through env/config overlays in CI (§5.5) so the repo never contains a
  credential-adjacent value.
- `licenseFile` currently points at `LICENSES/MIT.txt` (`tauri.conf.json:52`) while the product is
  **MIT OR Apache-2.0**: the NSIS licence page would show only MIT. B7 ships a
  `LICENSE-NOTICE.txt` (dual-licence statement + "third-party licences ship in `LICENSES/` and
  `THIRD_PARTY.md`") and points `licenseFile` at it; the full third-party texts remain resources.
- `publisher` is `"codedon contributors"` (`tauri.conf.json:50`) and becomes the NSIS manufacturer
  and MSI manufacturer. The **same string is the expected Authenticode subject CN** in the platform
  check (§5.4), so one value is the identity everywhere; a legal-entity change is a coordinated
  config + verification change, not just a config line.

### 4.6 Sidecars: naming, universality, signing, and where they run from

Tauri's rule: an `externalBin` entry `binaries/foo` requires a file
`src-tauri/binaries/foo-<TARGET_TRIPLE>[.exe]` (or `foo-universal-apple-darwin` for a universal build).
The bundler copies each into the bundle (Windows: install dir next to the app; macOS: `Contents/MacOS`),
then signs it with the same identity as the app. The existing staging script already implements the
copy + SHA-256 record (`tools/stage-sidecars.ps1:1-27, 72-115`), and its own comment states the runtime
rule: **the app stages the binary into a user-writable versioned directory and spawns that, never the
install-directory copy**. B7 extends it to four binaries and to the macOS universal suffix.

Signing consequences, in order:

1. The bundler patches the main executable (bundle-type marker) before signing; do not pre-sign the
   app or the sidecars on Windows, and do not pass `--no-binary-patching` unless we deliberately give
   up per-bundle-type updater targets. `[INFERENCE from `tauri-cli` bundle.rs:150-165 + bundler code]`
2. On macOS the sidecars are signed as part of the bundle (inside-out) and notarized with it. A copy
   of a signed Mach-O retains its signature; that is why staging a copy outside the bundle still runs.
   `[VERIFIED `macos/app.rs:100-151`, `tauri-macos-sign` sign() args]`
3. The "already signed" skip in `windows/sign.rs` (`is_signed`) means a sidecar we vendor pre-signed
   (e.g. a future third-party helper) is not re-signed; ours are not pre-signed.
4. `codedon-terminal` (the CLI) is a sidecar for two reasons: agents spawn it from paths without a
   `PATH` (`docs/terminal-control.md` in the old tree), and it must be updated with the daemon
   protocol. It is staged like the daemon and never executed from `$INSTDIR`.

---

## 5. Signing

### 5.1 Windows: Authenticode, Azure Artifact Signing, and what reputation really buys

**The mechanism.** Windows Authenticode signs a PE image with a certificate from a public CA, with a
secure timestamp so the signature outlives the certificate. `signtool sign /sha1 <thumbprint> /fd
sha256 [/tr <RFC3161 URL>]` is Tauri's default path (`windows/sign.rs`), and Tauri signs: the app exe,
the sidecars, the NSIS plugin DLL copies, the uninstaller, then the NSIS installer itself; the MSI is
signed by the same identity. Proof in the release: `Get-AuthenticodeSignature` on exe + installer =
`Valid`, with the signer subject and thumbprint recorded in the release manifest.

**The 2026 reality of the identity options** (checked 2026-12-02):

| option | what it is | what it costs | SmartScreen on first download |
| --- | --- | --- | --- |
| **Azure Artifact Signing** (formerly Azure Trusted Signing, before that Azure Code Signing) | Microsoft-managed signing service; the key lives in Azure; `artifact-signing-cli` (or the `azure/artifact-signing-action`) calls it; Tauri's documented `signCommand` is `artifact-signing-cli -e https://<region>.codesigning.azure.net -a <account> -c <profile> -d <description> %1` | Azure subscription + identity validation; short-lived certificates; no USB token | ⚠️ warning with the verified publisher name until reputation accumulates |
| OV certificate (file/USB) | classic code-signing cert | cert + token + HSM handling | same warning; publisher name shown |
| EV certificate | extended-validation cert; historically instant SmartScreen trust | higher price, token | **no longer bypasses SmartScreen** — Microsoft's current documentation says EV may matter for enterprise procurement but does not change first-download behaviour |
| no signature | — | — | "Unknown publisher"; browser download warnings |

The honest consequence, and the old repo's rule: **signing does not remove the first-download warning;
it removes "unknown publisher", makes the binary verifiable, and lets reputation accumulate.** That
sentence must appear in the user docs and the release notes. `[VERIFIED Microsoft SmartScreen
reputation doc, fetched 2026-12-02; Tauri "Azure Artifact Signing" doc]`

**Chosen identity.** Azure Artifact Signing, because it fits CI with no token on the runner and it is
the option Tauri documents for this exact integration. The fallback (OV cert + thumbprint) is kept in
the config schema, so a certificate holder can switch by setting `certificateThumbprint` instead of
`signCommand`. **Do not fabricate any of this**: no thumbprint committed, no placeholder PFX in the
repo, no "signed" claim without `Get-AuthenticodeSignature` output in the release job summary.

**Where the naming is in flux.** "Azure Trusted Signing" was renamed "Azure Artifact Signing" during
2026; the docs path moved to `/azure/artifact-signing/`, the client package is
`Microsoft.ArtifactSigning.Client`, and the marketplace listing no longer appears under the old name.
Pinning a blog URL or an old `trusted-signing-cli` invocation will rot; the repo records the date and
the source.

### 5.2 macOS: Developer ID, hardened runtime, notarytool, stapler — app **and** DMG

**The order** (inside-out, forced by codesign and notarization):

1. Import the Developer ID Application certificate into a temporary keychain on the runner
   (`APPLE_CERTIFICATE` base64 `.p12` + `APPLE_CERTIFICATE_PASSWORD`, or a pre-installed identity and
   `APPLE_SIGNING_IDENTITY`; Tauri's `tauri-macos-sign` builds the keychain itself when the base64
   form is given — `macos/sign.rs:19-45`, `keychain.rs:54-172`).
2. `xattr -cr` the app bundle, sign frameworks and external binaries, then the app, with
   `--options runtime` when `hardenedRuntime: true` (`macos/app.rs:120-132`;
   `tauri-macos-sign` `keychain.rs:191-233`). Developer ID signatures get a secure timestamp
   automatically; notarization requires it.
3. Notarize the `.app` with `xcrun notarytool submit <app> --wait` and staple with
   `xcrun stapler staple -v <app>` (`tauri-macos-sign` `lib.rs:122-268`). Auth: `APPLE_ID` +
   `APPLE_PASSWORD` (app-specific password) + `APPLE_TEAM_ID`, or the better CI credential
   `APPLE_API_KEY` + `APPLE_API_ISSUER` + `APPLE_API_KEY_PATH` (App Store Connect API key).
4. Build the DMG, codesign it (the bundler does this), **then notarize and staple the DMG too**.
   Tauri does not do this step; Apple's documentation lists disk images as a notarizable deliverable
   and recommends stapling. `[VERIFIED `macos/dmg/mod.rs:211-227` (sign only); developer.apple.com
   "Notarizing macOS software before distribution"]`
5. Verify: `codesign --verify --deep --strict` (app), `spctl -a -vv` (app and DMG), `stapler validate`
   (app and DMG). Record the Team ID and the notarization submission id in the release manifest.

**Unsigned / ad-hoc.** `--no-sign` skips everything (the bundler warns,
`macos/app.rs:115-116`), and `signingIdentity: "-"` produces an ad-hoc signature. Neither is
notarized; Gatekeeper blocks a downloaded app. That is the honest local-dev fallback and must be
labelled as such in the About/diagnostic output (an app that is unsigned can say so:
`SecStaticCodeCheckValidity` fails; Tauri's `inspect_signature` is not in the app, so the shell can
read its own signing state via `SecCode` and report "unsigned / ad-hoc / Developer ID").

**TCC identity.** Accessibility and Screen Recording grants are bound to the signed bundle identity.
A stable bundle id + stable Team ID + a stable install path inside `/Applications` means grants
survive updates; an unsigned or ad-hoc build loses them on every rebuild. That is a *release-blocking
test on real hardware* for the computer-use phase (§7.5), and B7 must set the identity rules now
(bundle id `dev.codedon.desktop`, Team ID pinned in the release config) even though the helper lands
later.

**What a "universal" DMG must contain.** Both slices, one `.app`, sidecars universal too. The
`universal-apple-darwin` build needs both Rust targets installed on the arm64 runner; the CI job
installs `x86_64-apple-darwin` explicitly (`rustup target add`).

### 5.3 The updater's minisign key: generation, storage, rotation, and CI secrets

| step | decision | detail |
| --- | --- | --- |
| key generation | **offline, once**, on a maintainer machine: `pnpm tauri signer generate -w ~/.tauri/codedon-updater.key` | produces a base64 minisign secret key (`.key`) + public key (`.key.pub`); the CLI refuses to overwrite without `--force` (`tauri-cli` `helpers/updater_signature.rs:79-118`). The public key is committed in `plugins.updater.pubkey`; the secret key never is |
| password | the secret key is encrypted with a password; CI supplies `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | an empty password is accepted but weaker; the CLI assumes an empty password when stdin is not a terminal (`updater_signature.rs:184-208`) — that silent assumption must not be relied on in CI |
| CI secret | `TAURI_SIGNING_PRIVATE_KEY` = **the key content** (or a path); `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | Tauri's docs: `.env` files do not work, the variables must be exported in the job |
| what is signed | `tauri build` signs every updater artifact and embeds the version: `timestamp:<ts>\tfile:<name>\tversion:<v>` in the trusted comment | `tauri-cli` `bundle.rs:302-321` passes `settings.version_string()`; `sign_file` (lines 120-182) builds the comment; a manual `tauri signer sign` without `--app-version` prints a warning that `requireSignedVersion` updaters will reject it (`signer/sign.rs:100-110`) |
| key/public-key mismatch | the CLI **fails the build** if the secret key does not match the configured `pubkey` | `bundle.rs:305-320` |
| rotation | new keypair ↔ a new release that ships the new `pubkey` in the app config, signed by the **old** key; keep the old public key documented for one release window | the config is compiled into the app, so rotation requires an app release; old clients verify old releases with the old key, which is why the release window is explicit. `[INFERENCE from the config-embedded key]` |
| compromise | revoke by publishing a fixed release to the feed and pinning `min_supported_version` (§6.3); the minisign key alone cannot install anything the OS check rejects once §5.4 is in place | defence in depth, not a replacement for the platform check |
| backups | two offline copies of the secret key + password, one in a safe, one in a second location; recorded in the release runbook | losing the key means no updater for existing clients, only full reinstall |

### 5.4 Platform signature verification in the app (architecture L3)

The plugin verifies the minisign signature over the downloaded artifact. That is one trust root. The
architecture requires a second, OS-validated root: the publisher identity. B7 implements it in the
shell between `download()` and `install()`:

**Windows** (`windows-sys` 0.61.2, features `Win32_Security_WinTrust` +
`Win32_Security_Cryptography_Certificates`):

1. `Update::download(bytes)` (plugin; minisign already verified on download).
2. Extract the installer from the bytes exactly as the plugin will (zip via `infer`/`zip` or a raw
   `.exe`/`.msi`) — the plugin's own extraction logic (`updater.rs:1121-1194`) is the reference.
3. `WinVerifyTrust(WINTRUST_ACTION_GENERIC_VERIFY_V2, file)` must return `ERROR_SUCCESS` (chain to a
   trusted root, code-signing EKU, secure timestamp).
4. Read the signer certificate from the state data (`WTHelperProvDataFromStateData` →
   `WTHelperGetProvSignerFromChain` → `WTHelperGetProvCertFromChain`), compare the subject CN to the
   expected publisher string **and** record the certificate SHA-256 thumbprint in the update log /
   release manifest. **Do not pin the thumbprint in the app**: certificates rotate, and a rotated
   certificate is a valid release. Pin the publisher name and the CA trust; allow a rotation window by
   accepting either the current or previous publisher subject from a small compiled-in list.
5. Only then `update.install(bytes)`.

**macOS** (`security-framework` 3.7.0, `os::macos::code_signing::{SecStaticCode, Flags}`):

1. Extract `<app>` from the downloaded `.app.tar.gz` into a temp dir on the same volume.
2. `SecStaticCode::new(<app>)` + `SecStaticCode::check_validity(Flags::CHECK_ALL_ARCHITECTURES |
   CHECK_NESTED_CODE | CHECK_TRUSTED_ANCHORS | STRICT_VALIDATE)` — chain, nested code, both slices.
3. Read the signing identity and compare the **Team ID** to the pinned one (Team IDs are stable for
   the life of the developer account).
4. Notarization: the ticket is not validated by `SecStaticCodeCheckValidity`; run
   `xcrun stapler validate <app>` (or `/usr/sbin/spctl -a -vv --type execute <app>`) and require
   success. This is the one place a subprocess is acceptable: `stapler`/`spctl` are Apple's own
   assessment tools, not a platform service we are re-implementing (L1's rejection was about
   notifications/menus/updates via scripts).
5. Only then `update.install(bytes)` (the plugin swaps the bundle, with an admin-authorisation
   AppleScript fallback when the app is not writable — `updater.rs:1477-1620`).

**What this buys.** A compromised update host (or a leaked minisign key) still cannot install arbitrary
code: Windows requires a trusted Authenticode chain under the codedon publisher, macOS requires a
Developer ID chain under the codedon Team ID plus a notarization ticket. **What it does not buy**: it
does not stop a compromised *release machine* from signing something the OS accepts, and it does not
make the manifest trustworthy (the version binding in §6.3 does that). The "missing secret" fallback is
explicit: without signing credentials the release job produces unsigned artifacts, warns, and refuses
to publish a signed-required channel (§5.5).

### 5.5 Honest unsigned development path: a matrix, not a sentence

| situation | what is built | what warns | what refuses |
| --- | --- | --- | --- |
| local dev, no signing env (`pnpm tauri build --bundles nsis --config '{...createUpdaterArtifacts:false}'`) | unsigned NSIS installer; no `.sig` | Tauri logs the "signing skipped" warning; SmartScreen warns on install | nothing (a dev installer is allowed) |
| local dev, macOS, no identity | ad-hoc-signed `.app` in a DMG (`signingIdentity: "-"`), not notarized | Gatekeeper blocks a *downloaded* app; a locally built one runs | notarization/stapling skipped; the app reports "not notarized" in About |
| CI, no signing secrets (fork PR, snapshot build) | unsigned artifacts, `SHA256SUMS`, SBOM, `unsigned: true` in the release manifest | a workflow `::warning::` annotation names the missing secrets | the **publish** job refuses a `stable` channel (`G-B7-19`); only a `nightly`/`dev` channel may publish unsigned |
| CI, signing secrets present | signed + notarized + stapled artifacts, `.sig` files, proof step output in the job summary | — | the publish job refuses if any proof step failed or is missing |
| updater build without a minisign key | `tauri build` refuses when `createUpdaterArtifacts` is on and a pubkey is configured | — | — (this is the CLI's own guard; `bundle.rs:288-302`) |
| release with only one OS green | — | — | the publish job refuses (PARITY gate 4: neither OS is `continue-on-error`) |

---

## 6. Updater

### 6.1 What `tauri-plugin-updater` 2.14.1 actually provides (verified in source)

| behaviour | detail | source |
| --- | --- | --- |
| config | `endpoints` (array, TLS enforced unless `dangerousInsecureTransportProtocol`), `pubkey` (content, not a path), `requireSignedVersion` (**default false**), `allowDowngrades` (**default false**), `windows.{installerArgs,installMode}` (`basicUi`/`passive` default/`quiet`), three `dangerous*` escape hatches | `config.rs:104-152, 76-96`; `lib.rs` config deserialisation |
| endpoint variables | `{{current_version}}`, `{{target}}`, `{{arch}}`, `{{bundle_type}}`; the **target key searched in a static manifest** is `{os}-{arch}-{bundle_type}` (e.g. `windows-x86_64-nsis`, `darwin-aarch64-app`) with fallback to `{os}-{arch}` | `updater.rs:505-580, 698-772`; Tauri docs (older, lists only `target`/`arch`) |
| static manifest | `{version, notes?, pub_date?, platforms: {"<target>": {url, signature}}}`; required keys are `version`, and per target `url` + `signature` | `updater.rs:89-144`; docs "Static JSON File" |
| dynamic manifest | server returns 200 with `{version, notes?, pub_date?, url, signature}` or **204 No Content** for no update | `updater.rs` check loop; docs "Dynamic Update Server" |
| version gate | default: install only if `release.version > current_version`; a custom `version_comparator` can override (that is what a rollback would need) | `updater.rs:709-722`; docs "Dynamic Update Server" |
| `requireSignedVersion` | rejects the update when the version in the signature's trusted comment differs from the manifest's version — closes "tamper the manifest to pair a new version with an old signed artifact" | `config.rs:117-135`; `updater.rs` verify path; CLI writes the comment (§5.3) |
| `allowDowngrades` | changes "must be newer" to "must be different"; documented as removing the only guard against a validly-signed older release, so we keep it **false** | `config.rs:136-148` |
| cached manifest | `Update.raw_json` (public) + `Updater::restore_update(raw_json)`; restoring forces `require_signed_version = true` because the cached metadata is unauthenticated | `updater.rs:666-707` |
| download | `download(on_chunk)` streams to memory with progress, verifies the minisign signature before returning bytes | `updater.rs:876-940` |
| install (Windows) | extracts the installer (zip or raw exe/msi), calls the `on_before_exit` hook, `ShellExecuteW`s the NSIS installer with `/UPDATE` (+ `/P`/`/R`/`/ARGS` per `installMode` and `restart_after_install`), or runs `msiexec /i … /promptrestart`; then `std::process::exit(0)` | `updater.rs:998-1194` |
| install (macOS) | extracts `<App>.app` from the tar.gz, renames the current bundle to a backup, swaps the new one in (single `renameatx_np`/`renameat2`-style swap when supported, two-rename fallback with restore), and falls back to an admin AppleScript when the install path is not writable | `updater.rs:1477-1620` |
| install (Linux) | AppImage replace or deb/rpm — not our platform | `updater.rs:1197-1476` |
| restart | Windows: the installer restarts the app with the old argv; macOS: the caller must relaunch (`app.restart()`) | `updater.rs:998-1113`; docs "Checking for Updates" |
| what it does **not** verify | Authenticode / Developer ID / notarization | §5.4 |

**Choice.** Adopt the plugin, Rust-side only (the webview gets no `@tauri-apps/plugin-updater` binding,
consistent with §9.4 and the existing rule that no plugin JS is installed). Use `download()` +
our platform check + `install()` rather than `download_and_install()`; set `on_before_exit` to flush
state and log, not to stop the daemons (a terminal host must survive the update, §6.5).

### 6.2 The update flow codedon will implement, mapped to B6's `UpdateStatus`

The B6 type (`phase-b6-settings.md:1248-1264`) is the contract; B7 fills it. The state machine is owned
by the shell (`crates`-free; a new `src/update/` module in the shell workspace):

```
idle ──check()──► checking ──no update / rollout-gated──► idle (report "up to date" or "held")
                       │  update available
                       ▼
                   available ──user consents──► downloading ──minisign ok──► verifying
                       │                                                        │
                       │                          platform sig FAILS ◄──────────┤
                       │                                                        │ verified
                       │                                                        ▼
                       │                                            ready (bytes cached, version bound)
                       │                                                        │ idle gate open
                       └──────────────── error ◄───────────────────────► installing
                                                                                │
                                                          app exits, installer / bundle swap, relaunch
```

Rules:

1. **No silent install.** Checking may be automatic (per policy, §6.6); downloading or installing
   requires an explicit action in the About/update panel. A **security-critical** release can set
   `min_supported_version`, which switches the panel to a blocking dialog that names the reason; that
   is still a dialog, not a silent update (§9.5).
2. **Restart gated on idleness** (§2.4): the shell's `ActivityGate`
   (`src/engine/supervisor.rs:135-200`) plus *live terminal sessions* and *running jobs* keep the
   update in `ready`. The UI shows "restart to finish updating — N sessions running". The gate is
   released when the last agent turn/job ends; the user can force the restart with an explicit
   warning that live terminal sessions will be detached (not killed) and agent turns interrupted.
3. **Engine shutdown before install**: call `supervisor.shutdown()` (graceful `POST /v1/shutdown`,
   `src/engine/supervisor.rs:306`) and wait; the engine writes its clean-shutdown marker and marks
   in-flight jobs `interrupted` (§2.4/§2.5). Never kill it.
4. **Daemons are not stopped.** `terminald` keeps running from its staged build; the new shell stages
   the new daemon and attaches to the old one (§6.5).
5. **After macOS install**: `app.restart()`. After Windows install: the plugin exits the process and
   the NSIS installer restarts the app with the previous argv.
6. **A failed verification deletes the downloaded bytes** and reports a stable error code
   (`update_signature_invalid`, `update_platform_signature_invalid`, `update_notarization_missing`)
   rather than retrying in a loop.
7. **The `UpdateStatus` `error` variant carries `code` + `message`**, never a raw URL with a query
   string; logs may contain the URL but the UI shows the host.

### 6.3 Staged rollout, channels, and the kill switch — without an update server

The plugin's `Update.raw_json` is public and documented as "useful if the response contains additional
fields that the updater doesn't handle" (`updater.rs`, `Update` struct). That is the seam:

**Feed layout** (one static JSON per channel; generated by our release job, hosted on GitHub Releases
or any HTTPS host):

```jsonc
{
  "version": "0.4.2",
  "notes": "…",
  "pub_date": "2026-12-02T18:00:00Z",
  "channel": "stable",
  "rollout": 25,                       // percent of installs offered this release; absent = 100
  "min_supported_version": "0.3.0",    // below this, the app shows the blocking dialog
  "artifact_sha256": "…",              // integrity + release audit (the updater verifies minisign)
  "platform_signature": { "windows": { "publisher": "codedon contributors", "sha256": "<cert thumbprint>" },
                          "macos":    { "team_id": "<TEAMID>", "notary_submission": "<id>" } },
  "platforms": {
    "windows-x86_64-nsis": { "url": "…/codedon_0.4.2_x64-setup.exe", "signature": "<.sig content>" },
    "darwin-aarch64-app":  { "url": "…/codedon.app.tar.gz", "signature": "<.sig content>" },
    "darwin-x86_64-app":   { "url": "…/codedon.app.tar.gz", "signature": "<.sig content>" }
  }
}
```

The plugin ignores the extra fields; our shell reads them from `update.raw_json` before downloading.
**The generator emits both the bundle-qualified keys and the plain `{os}-{arch}` fallback** (e.g.
`windows-x86_64-nsis` **and** `windows-x86_64`; `darwin-aarch64-app` **and** `darwin-aarch64`), because
the plugin's target lookup only produces the bundle-qualified key when the running binary carries the
bundle-type marker the bundler patches in — a manually copied app or a rebuilt binary may not have it
(`updater.rs:748-772`).

**Cohort gate.** On first run the shell stores a uniformly random `cohort` in `0..99` in its settings
file. The gate is `cohort < rollout`; it is stable per install, is **not an identifier** (a uniform
bucket, not derived from machine/user data), and never leaves the machine. The UI's "check for
updates" can always offer an update explicitly (the user asked), while the *automatic* check honours
the rollout. This gives progressive exposure on a static feed with no server logic and no telemetry.
A dynamic endpoint (the plugin supports `{{current_version}}`/`{{target}}`/`{{arch}}` and custom
headers via the Rust builder) is the alternative if we ever need server-side targeting; it is not
needed for v1 and it would make the feed a service to operate.

**Channels.** `stable` and `nightly` feeds, both signed the same way, both with `requireSignedVersion`
and `allowDowngrades: false`; the installed channel is a setting (B6 settings, a row that says what
channel this build follows). A channel switch is an explicit user action, never automatic.

**Kill switch.** Two levers, both in the manifest: `min_supported_version` (the app refuses to keep
running below it and shows the reason — this is the "security-critical minimum" §9.5 allows) and
`rollout: 0` (stop offering the release to further installs; clients that already have it are
unaffected). Rolling *back* a bad release for affected users is forward-fix (§6.4), because
`allowDowngrades: false` means the installer will not install an older build.

### 6.4 Downgrade and rollback policy (stated, not implied)

| scenario | behaviour |
| --- | --- |
| feed announces an older version (compromised or misconfigured host) | `allowDowngrades: false` in the plugin → "no update"; `requireSignedVersion` independently rejects a mismatched version; the NSIS installer refuses a downgrade in passive/silent/update mode (`installer.nsi:362-380`) |
| user wants the previous version | documented as **reinstall from the archived installer** (a full install, with the data preserved); the update UI does not offer a downgrade button |
| a bad release shipped | publish a fixed higher version and use `min_supported_version` / `rollout: 0` to limit exposure; the release manifest keeps the previous artifacts and their checksums for support |
| an install of the new version fails midway (Windows NSIS) | NSIS removes the half-installed files on abort; the old version is gone once `/UPDATE` started, so the user reinstalls the archived previous installer. The app is not left claiming success — the installer's exit code is the truth |
| macOS bundle swap fails | the plugin restores the previous bundle from its backup or returns `PreviousAppNotRestored` with the backup path kept (`updater.rs:1546-1577`); the shell surfaces that exact state |
| the updater cannot start the installer | the plugin returns an error before exiting the app (ShellExecute failure); the app stays running and reports it |
| data migration | the engine's forward-only migrations refuse a newer schema rather than corrupting it (§8.2 of the architecture); after a bad update the user can reinstall the older app, which will refuse the newer DB with a stable code — the honest failure mode is "downgrade not supported for this database", not silent corruption |

**Why forward-fix only.** A true downgrade path requires either a second installer that skips the
version check (a new attack surface) or a server that serves an older version (what
`allowDowngrades: false` exists to prevent). The architecture's rollback promise (§9.5: "on any
failure the previous build is restored from `<data-dir>/update/previous/`") is implemented at the
*single-update* level — macOS's bundle swap and the downloaded-bytes rollback — not as a product-wide
downgrade. That distinction is recorded here because the architecture sentence can be read as the
latter.

### 6.5 Live daemon sessions across an update (the hard part)

Step 9 already fixed the rules; B7 must implement them and never contradict them
(`scaffold-step9-evidence.md:188-199`, `step-9-terminal-stack.md:942-986`):

- **The daemon is never spawned from `$INSTDIR`**; it runs from `<data>/runtime/<sha8>/`, so the
  installer can replace the bundled copy while the old daemon keeps running. The updater must **not**
  delete a staged directory whose daemon answers `ping`; the new install's cleanup cannot do it either
  (§7.4) because it does not know about another version's live process.
- **Windows has no fd handover.** The old daemon keeps its PTYs; new sessions go to the new staged
  build. The UI must say: "a terminal host from the previous version is still running N sessions"
  with an explicit **Restart terminal host when idle** action — never a silent kill.
- **Unix (macOS) has `exportSessions` + `rebindEndpoint`.** Step 9 exposes it as an explicit
  `daemon upgrade` command and a test; the app offers the same action after an update when ≥1 session
  is live. Even there, the action is user-visible and only fires when the daemon reports idle or the
  user confirms (a running agent TUI is a session).
- **The engine is stopped and restarted.** It is supervised, has durable jobs and an idle gate; an
  interrupted turn/job is marked `interrupted` and that is visible to the user before the update
  proceeds (the update panel names what will be interrupted).
- **Agent CLIs keep running.** They live in `terminald` PTYs; the shell update does not touch them.
  The MCP server they may spawn is a separate process; §7.3's stable path keeps its config valid.
- **Crash monitor**: the update exits the shell; `codedon-crashmon` either exits with it (normal
  shutdown) or writes one last "shell exited during update" record. §8.2.

### 6.6 Privacy of the update check (short, exact)

- The request goes to the configured endpoint over HTTPS. It sends: `User-Agent:
  tauri-plugin-updater/2.14.1`, `Accept: application/json`, and — when the endpoint template uses
  them — the current version, OS and architecture in the URL. It sends **no** machine id, install id,
  workspace path, hostname or account data.
- The server necessarily sees the client IP and can log it. The privacy page and the About panel say
  so; there is no "anonymous analytics" claim.
- The check is **on by default at most once per 24 h** (`[PLANNED]`; exact cadence is a B6 settings
  row) and can be turned off; disabling it does not disable manual "check now".
- The cohort bucket is local and not sent; only the URL (version/os/arch) leaves the machine.
- Offline: the check fails with a typed error, the app says "could not check for updates", and never
  treats "no answer" as "up to date".

### 6.7 Failure-mode table (each becomes a test)

| failure | user-visible state | code |
| --- | --- | --- |
| network down / TLS failure | `error` with "could not reach the update server; try again" + retry | `update_network` |
| HTTP 5xx / malformed JSON | `error`, no install attempted, no partial state | `update_feed_invalid` |
| HTTP 204 | `idle` ("up to date") | — |
| minisign signature invalid | `error`; downloaded bytes discarded | `update_signature_invalid` |
| signed version ≠ manifest version | `error`; a **security** class error logged at warn | `update_signed_version_mismatch` |
| platform signature / Team ID / notarization invalid | `error`; bytes discarded | `update_platform_signature_invalid` |
| disk full during download | `error`, partial temp removed | `update_disk_full` |
| install fails to start (ShellExecute / admin cancelled) | `error`, app still running | `update_install_failed` |
| restart deferred (turn/job/session) | `ready` + reason; a button to retry | — |
| installer refuses a downgrade | `error` with the installer's exit code | `update_downgrade_refused` |
| app killed during install | next launch sees the installer's result; the engine recovers `interrupted` jobs; no "updated" claim until `AppInfo.version` changes | — |

### 6.8 How B7 tests the updater without certificates or a server

1. **Unit**: the state machine, cohort gate, manifest parse (including extra fields), error mapping,
   `UpdateStatus` projections — pure Rust, no network.
2. **Fake feed**: a local axum one-route server in the shell's integration tests serves a static
   manifest over `http://127.0.0.1` (the plugin requires `dangerousInsecureTransportProtocol` for
   http — allowed **only** in a `dev-test` feature build, never in a release profile; the flag is
   asserted absent from the release config by a gate).
3. **Fake artifacts**: a tiny "installer" that is a real `.exe`-shaped file? No — instead the test
   target exercises `download` + both verifiers against **test-only keys**: a `minisign` keypair
   generated at test time, a self-signed Authenticode fixture for the Windows verifier (the chain
   check can be mocked at the `WinVerifyTrust` boundary via a trait, with the real call tested
   separately when a signed artifact exists), and a codesign-signed fixture bundle on macOS.
4. **Real signed artifact test**: gated on CI secrets, runs on `workflow_dispatch` and on release
   tags: install the installed app, point it at the staging feed, install the previous version, update
   to the new one, verify version + signatures + relaunch + data preserved. This is the only test
   that proves the whole chain and it can only run with credentials; recorded as `[UNVERIFIED]` until
   then.
5. **Feed dry-run**: the release job generates the manifest from the built `.sig` files and validates
   it against a JSON schema + the plugin's deserialiser (a small integration test) before publishing.

---

## 7. Runtime directories, daemon relocation, sidecar staging, uninstall

### 7.1 The collision, stated exactly

Today three facts are true at once (`[VERIFIED]` in the source paths cited):

1. NSIS per-user installs to `$LOCALAPPDATA\${PRODUCTNAME}` → `%LOCALAPPDATA%\codedon`
   (`installer.nsi:335-351`).
2. The engine's default data dir is `%LOCALAPPDATA%\codedon` (`crates/engine/src/data_dir.rs:28,130`;
   shell mirror `src/engine/data_dir.rs:20-22, 68-95`), and the daemon's is
   `%LOCALAPPDATA%\codedon\terminald` (vendored default), and the staged runtime is
   `%LOCALAPPDATA%\codedon\runtime` (`crates/terminal/src/runtime.rs:135-176`).
3. The NSIS "delete app data" path removes `%LOCALAPPDATA%\<identifier>` and
   `%APPDATA%\<identifier>` — for us `dev.codedon.desktop` — which **does not exist**
   (`installer.nsi:647-663`).

Consequences, each observed or derived:

- An installer upgrade writes into a directory that also contains the live SQLite database,
  `engine.token`, logs, drafts and the staged daemons, and it additionally wants to overwrite
  `codedond.exe`, which the shell spawns from there — on Windows a running image is a locked file, so
  the upgrade can fail outright (D4, §7.3). The installer only deletes its own known files, so a
  successful install "works", but `RMDir "$INSTDIR"` after uninstall cannot remove the tree because
  the data remains (silent leftover), and the "delete app data" checkbox does nothing.
- A crash/virus scanner or a user who deletes `%LOCALAPPDATA%\codedon` to "clean install" deletes
  their workspaces' index, receipts, drafts and settings at the same time.
- Tauri's own convention is the identifier-named directory: `app_local_data_dir()` resolves to
  `local_data_dir()/<bundle_identifier>` (`tauri` 2.13.0 `path/desktop.rs`, `path/android.rs`), and
  Tauri already uses it for webview data when configured. Our app is the odd one out.

### 7.2 The proposed layout (one mutable root, nothing mutable in `$INSTDIR`)

| path (Windows) | path (macOS) | contents | who writes | in installer? |
| --- | --- | --- | --- | --- |
| `%LOCALAPPDATA%\codedon` (`$INSTDIR`) | `/Applications/codedon.app` | `codedon.exe`, sidecar copies (`codedond.exe`, `codedon-mcp.exe`, `codedon-terminald.exe`, `codedon-terminal.exe`), `resources/` (icons, `LICENSES/`, `THIRD_PARTY*.md`), `uninstall.exe`, `WebView2 bootstrapper` | installer only | yes |
| `%LOCALAPPDATA%\dev.codedon.desktop` | `~/Library/Application Support/dev.codedon.desktop` | **mutable root** (Tauri `app_local_data_dir()`) | shell/engine/daemons | no |
| `…\dev.codedon.desktop\data\` | `…/data/` | `codedon.db`, `settings.json`, `keymap.json`, `sessions/`, `receipts/`, `drafts/`, `backups/`, `logs/` (engine `--data-dir`) | engine/shell | no |
| `…\dev.codedon.desktop\terminald\` | `…/terminald/` | daemon token, pid record, socket path file, log (daemon `--data-dir`) | daemon | no |
| `…\dev.codedon.desktop\runtime\<sha8>\` | same | staged `codedond`, `codedon-terminald`, `codedon-terminal` (+ `current.json`) | shell | no |
| `…\dev.codedon.desktop\bin\codedon-mcp.exe` | `…/bin/codedon-mcp` | **stable path** for the MCP server that agent configs point at; replaced atomically per launch | shell | no |
| `…\dev.codedon.desktop\crashes\` | same | crash records + optional minidumps + support bundles | `codedon-crashmon` | no |
| `…\dev.codedon.desktop\update\` | same | downloaded artifacts, verification temp, previous-bundle backup (macOS) | shell/plugin | no |
| `…\dev.codedon.desktop\run\` | same | update state, cohort, singleton lock for the shell, diagnostic snapshots | shell | no |
| `%LOCALAPPDATA%\<identifier>\WebView2\` | `~/Library/WebKit/<identifier>/` (system-managed) | webview data | Tauri/WebKit | no |

Notes:

- The **identifier-named root** makes NSIS's delete-app-data honest and makes "clean reinstall"
  separate from "reset my data". On Windows the checkbox then deletes the right directory; on macOS
  there is no uninstaller, so the app offers **Settings → Remove codedon data…** with the same
  semantics (and the docs say dragging the app to the Trash does not remove data).
- `$APPDATA\dev.codedon.desktop` (roaming) is intentionally **not** used on Windows: a SQLite DB and
  multi-megabyte runtime dirs must not roam. The NSIS delete-app-data path removes both, which is
  fine (the roaming one is empty).
- The engine CLI (`codedond status`) must resolve the same default, so a user running it by hand sees
  the shell's engine: the `APP_DIR_NAME` constant in `crates/engine/src/data_dir.rs:28` and the shell
  mirror (`apps/codedon/src-tauri/src/engine/data_dir.rs:22`) become the **identifier**, with the
  existing tests updated (they currently assert `\codedon`). The daemon's vendored default
  (`…/codedon/terminald`) is **not edited** (the vendor-provenance gate forbids local edits); the
  shell always passes an explicit `--data-dir <root>/terminald`. `TerminalPaths::resolve` already
  accepts an explicit dir (`crates/terminal/src/runtime.rs:74-87`), so this is a call-site change,
  not a vendor change.
- **No migration burden**: the app is at `0.1.0` and has never been released. B7 records this as the
  only window in which the directory can be renamed without a migration; after the first public
  release, the identifier-named root is permanent (TCC grants, the SQLite DB and webview storage all
  bind to it).

### 7.3 Staging rule: which executables are staged how, and why

| executable | staged? | path | why |
| --- | --- | --- | --- |
| `codedon.exe` (the shell) | no — it is the app | `$INSTDIR\codedon.exe` | the update requires it to exit; it is the one file the installer replaces |
| `codedond` (engine) | **yes, hashed** | `runtime/<sha8>/codedond[.exe]`, spawn from there, `--data-dir` explicit | Windows locks a running image; the engine can outlive a crashed shell (`§2.4`), so an installer must never need to overwrite a running `codedond.exe`. `engine/binary.rs` gains the staged candidate (with a hash check against the bundled copy) |
| `codedon-terminald` | **yes, hashed** (already) | `runtime/<sha8>/codedon-terminald[.exe]` | step 9's rule; attach to old build, never kill |
| `codedon-terminal` (CLI) | **yes, hashed** | `runtime/<sha8>/codedon-terminal[.exe]` | spawned by agents/humans; same lock argument, and it must match the daemon protocol build |
| `codedon-mcp` (MCP server) | **no — stable path** | `bin/codedon-mcp[.exe]` | its path is written into *third-party* agent configs (`claude`, `opencode`, `gemini`, `cursor` …). A hashed path would be cleaned up and leave configs broken; a stable path is replaced atomically (write temp → rename old aside → rename new in — Windows allows renaming a *running* image because image sections are mapped with delete sharing, so a live MCP server keeps running from the renamed file; `[INFERENCE]` from documented Windows sharing semantics, to be proven by the update-with-live-agent gate, G-B7-8). The engine writes this path, not `$INSTDIR` |

The staging operation is already implemented as `stage_sidecar` (SHA-256 copy + verify + `current.json`
marker, `crates/terminal/src/runtime.rs:229-300`). B7 generalises it into a small shell-side
`runtime::stage(binaries)` that stages all three hashed executables in one pass and writes one marker
per role; the engine's `discover` reads the marker/known hashes from the shell (the shell passes the
staged path via `--engine-bin`, which already exists — `engine/binary.rs:6-17`), so no new engine
resolution rule is needed.

Verification: each staged copy's SHA-256 is computed **after** the copy and compared with the bundled
file's hash (already the rule); a mismatch deletes the staged dir and reports a typed error. On macOS
the staged copies keep their code signature (signature is inside the Mach-O); Gatekeeper is not
involved for a copy made by the app (no quarantine attribute), and hardened-runtime library validation
accepts same-team code.

### 7.4 Cleanup: keep current + live + one previous, never from the installer

There is no cleanup today (grep: no `sweep`/`cleanup`/`retain` in `crates/terminal`). Each update
would leave ~11 MiB of staged engine+daemon+CLI copies forever. The rule, run by the shell at launch
and after a stage:

1. The **keep-set** is: the `sha8` directory the current marker names; any `sha8` directory whose
   binary a live process still answers from (the daemon's pid record + `ping` with its build hash; the
   engine's record `engine.json` includes a build hash/version — add it if missing); and the **one**
   most recent otherwise (for a quick rollback after a bad stage).
2. Everything else under `runtime/` is deleted only if it is older than a grace period (e.g. 24 h) and
   no process holds it (delete failure is tolerated and retried next launch). A directory whose
   daemon answers `ping` is **never** deleted, even if it is not in the keep-set — step 9's rule.
3. The **installer never deletes `runtime/`** and the uninstaller (or the in-app "remove data")
   deletes it only as part of the explicit data deletion, after stopping the daemons (idle-only;
   otherwise it reports "N sessions running" and leaves the data — safer than ending a user's agents).
4. `bin/codedon-mcp[.exe]` is replaced by rename; the previous file is deleted at next launch (a live
   server keeps the old handle).
5. Retention numbers are a gate, not a claim: after N=5 forced updates the runtime root must stay
   below a stated size (≤ 3 × current build size), measured by a test that stages synthetic files.

### 7.5 Daemon version negotiation and anti-downgrade

Already designed in step 9 (§7.10 of that record) and partially implemented:

- The shell resolves a daemon **by hash**, not "newest file"; a live daemon that answers with an older
  build is **attached to**, never killed (`crates/terminal/src/runtime.rs:17-20, 345-420`).
- Protocol minor negotiation makes a newer shell safe against an older daemon; a newer-only request is
  a typed error (`step-9-terminal-stack.md` E113), not a silent mismatch.
- B7 adds the **anti-downgrade** rule for the staged engine and daemon: the shell refuses to stage a
  build whose version is lower than the currently installed app version unless it is an explicit
  reinstall action, and the runtime marker records the version next to the hash. A downgraded install
  is already refused at the installer level (`allowDowngrades: false`), so this is defence in depth
  for a manually replaced `$INSTDIR`.
- The UI must show which build answered: `TerminalBackendStatus` already carries
  `build_sha256`/`executable_source` (`src/terminal/mod.rs:74-100`); B7 reuses it for the "previous
  version terminal host is still running" line.

### 7.6 Windows installer upgrade with live processes, and the hooks

- The installer's `CheckIfAppIsRunning` only knows the **main binary** (`codedon.exe`). A running
  `codedond`, `codedon-terminald` or `codedon-mcp` is invisible to Restart Manager. Staging (§7.3)
  removes the lock hazard for all three; the shell exe is closed by the updater before it runs.
- The **`installerHooks`** file (`windows/hooks.nsh`) has exactly three jobs:
  - `NSIS_HOOK_PREUNINSTALL`: best-effort stop of an **idle** crash monitor and terminal host
    (`codedon-terminal daemon shutdownIfIdle` with a short timeout), and if sessions are live, write a
    message to the uninstall log and leave them running. Never delete data.
  - `NSIS_HOOK_POSTINSTALL`: nothing except a diagnostic line (the installer must not start the app
    silently; the finish page's "Run" checkbox is the mechanism).
  - `NSIS_HOOK_PREINSTALL`: if a `codedond.exe` from `$INSTDIR` is somehow still running (e.g. a user
    `cargo run` or a manual copy), abort with a clear message rather than fail on a locked file.
- The NSIS uninstaller removes `$INSTDIR` with `RMDir` (non-recursive). With §7.2 the data is outside,
  so this succeeds; a leftover unknown file is reported by the uninstaller's failure, not swallowed.

### 7.7 Uninstall and data retention (Windows and macOS, stated the same way)

| action | Windows (NSIS) | macOS |
| --- | --- | --- |
| uninstall program | Settings/ARP → uninstall; removes `$INSTDIR`, ARP row, Start Menu/desktop shortcuts, autostart value; keeps data | drag `codedon.app` to Trash; removes the bundle; keeps data |
| delete data | the uninstaller's **"Delete app data"** checkbox (or `/DELETEAPPDATA`) removes `%LOCALAPPDATA%\dev.codedon.desktop` and `%APPDATA%\dev.codedon.desktop` — the real directories | **Settings → Remove codedon data…** (confirmation dialog names the path and size), or the docs give the `rm -rf` path; Trash does not remove data |
| live sessions at uninstall | idle-only stop; live sessions are left and reported; data is not deleted while sessions are live | same rule if the app is running; a dragged-to-Trash app cannot stop a daemon, so the docs say "quit first" and the next install/attach shows the old sessions |
| receipts / workspaces | receipts are files under the data root; workspace `.codedon/` markers stay in the user's folders (they are the user's files) | same |

The old repo's honesty rule is kept: the uninstaller must not claim to delete what it does not. Today
the NSIS checkbox claims a delete it does not perform (§7.1); after §7.2 the claim becomes true.

---

## 8. Crash reporting

### 8.1 What the crates actually do (verified in source)

| fact | value | source |
| --- | --- | --- |
| `crash-handler` 0.8.1 | in-process hook: Windows SEH + invalid-parameter + purecall; Linux signals (+ `pthread_create` interpose for alt-stacks); macOS **Mach exception ports** (the crate notes this takes precedence over signal handlers) | `crash-handler-0.8.1/README.md`; `src/{windows,mac,linux}.rs` |
| API | `CrashHandler::install(Box<dyn CrashEvent>)`, `.simulate_signal`/`.simulate_exception`, `make_crash_event(closure)` / `make_single_crash_event`, `CrashEventResult::{Handled, ...}`; the closure runs **in a compromised context** — the crate's own safety docs say to do as little as possible | `src/lib.rs:77-202`; platform `CrashHandler` exports |
| `minidumper` 0.11.0 | client/server IPC: client `send_message` + `request_dump(CrashContext)`; server `Server::run(handler, exit, callback)` with `ServerHandler::{create_minidump_file, on_minidump_created, on_message, ...}`; `MinidumpBinary { file, path, contents }` | `minidumper-0.11.0/README.md`; `src/lib.rs` (`pub use ipc::{Client, Server, SocketName}`); `src/{client,server}.rs` |
| dump writer | `minidump-writer` 0.13.0 (transitive): windows-msvc ✅, apple-darwin x86_64 ✅ and aarch64 ✅; Linux via ptrace | `minidump-writer-0.13.0/README.md` support table |
| macOS task access | the crash context carries the crashed process's own `task_t` and `thread_t` (`CrashContext { task, thread, handler_thread, exception }`), so the monitor does not need `task_for_pid`/`com.apple.security.cs.debugger` — the crashed process hands its own task port over IPC | `crash-context-0.8.0/src/mac.rs`; `crash-handler` mac path |
| licences of the whole closure | crash-handler/minidumper/minidump-writer MIT OR Apache-2.0; `scroll` MIT, `mach2` BSD-2/MIT/Apache, `memmap2` MIT/Apache, `procfs-core` MIT/Apache, `error-graph`/`failspot`/`process-backend` MIT | crates.io metadata, checked against `deny.toml:21-41` allow-list — **no new licence family** |

### 8.2 The process architecture

Three processes, one monitor:

```
codedon.exe (shell)          codedon-crashmon.exe            codedond (engine, later)
  crash-handler install  ──►  minidumper Server           ──►  (phase 2: a second client,
  minidumper Client           writes crashes/<utc>-<pid>/       no dump requirement —
  on crash: send_message      {crash.json, dump.dmp?}          engine panics are caught)
  + request_dump              retention: last 5 / 30 days
```

- **The monitor is a sidecar** (`externalBin` like the daemons; tiny, ~1-2 MiB, no Tauri, no async
  runtime beyond what `minidumper` needs) and is staged into `runtime/<sha8>/` with the other
  executables. It must be a **separate process**: a server thread inside the crashing process dies
  with it.
- **Spawn order** (first run and every launch): shell creates the data root → spawns `crashmon` with a
  per-launch socket name under `run/` → installs the crash handler → starts the engine → shows the
  window. If the monitor fails to start, the shell logs one line and continues without a crash
  reporter (the honest fallback: a crash still surfaces as "no crash report was written").
- **Shutdown**: normal shell exit tells the monitor to stop and waits (bounded); a shell crash leaves
  the monitor to write the dump and exit. The next launch finds an orphaned monitor via the pid/socket
  record and either reattaches or replaces it (one monitor per shell launch; the monitor exits when
  its session is over).
- **The engine** is a second client in a later increment: its panics are already caught by
  `CatchPanicLayer` (500 + log) and it is a daemon whose crash is visible to the supervisor, so the
  engine's own minidump is not required for B7. A future `engine_crashed` event (architecture §9.6)
  can use the same monitor. Recorded as deferred.
- **What the hook does** (bounded): `send_message` a small pre-crash metadata blob (app version, build
  hash, engine version/contract revision, OS/arch, last N log lines — pre-serialised *before* the
  handler is installed, so the handler only copies bytes), then `request_dump`. No allocation-heavy
  formatting, no locks held by other threads, no engine HTTP in the hook.

### 8.3 The local record format (`crash/1`, files only, no new wire contract)

```
<data>/crashes/<utc>-<pid>/
  crash.json      # schema, app version, build sha256, engine version, contract revision,
                  # os/arch, signal/exception code, crash thread, module list (path+base+size),
                  # uptime, last-workspace *id* (not path), the tail of the structured log
  dump.dmp        # optional: Windows minidump, macOS minidump (best effort)
  support/…       # only when the user clicks "Save support bundle"
  manifest.json   # every file with sha256 + size + origin; written last (the dir is complete iff it exists)
```

- `crash.json` is **redacted by construction**: it never contains the engine token, daemon token,
  agent prompts, terminal scrollback, file contents or absolute workspace paths (ids only). The
  existing secret classifier (§7.4 of the architecture) is not reused for this — the rule is "do not
  include the data", which is stronger than "classify it".
- The **support bundle** is built from an explicit file list (architecture §9.6): `crash.json`, the
  tail of shell/engine logs (bounded, secrets scrubbed by a small allow-list regex set), `doctor`
  output, settings with secrets removed, DB schema version, engine/UI versions, and the *absence* of
  `dump.dmp` unless the user ticks "include the memory dump" with a plain-language warning that it may
  contain tokens, prompts and paths.
- Retention: last 5 records or 30 days, whichever is smaller; a size cap (e.g. 50 MiB) evicts oldest
  first. The crash directory is the only place dumps go; no receipt ever attaches one (§9.6).

### 8.4 Privacy: local-first, opt-in later, and the sentence that must appear

- Nothing leaves the machine in B7. The dialog offers **Copy diagnostics / Open folder / Save support
  bundle**; "Send report…" is `[PLANNED]` for a later phase and when it exists it will upload the
  support bundle **that the dialog has shown**, never the dump, never automatically.
- A minidump is a memory snapshot; it can contain tokens, prompts, paths and clipboard fragments.
  The app must say this where the dump is offered, not in a policy page only.
- If crash volume makes opt-in impractical, the architecture's falsifier (L4) reopens the design to
  "a first-run choice with a clear statement, still never silent" — the decision here does not silently
  assume a future upload service.

### 8.5 Symbols: a crash record without symbols is a file, not a diagnosis

The workspace release profile strips symbols (`Cargo.toml [profile.release]`, shell
`apps/codedon/src-tauri/Cargo.toml:102-106`). A stripped-binary minidump resolves to module+offset.
B7's rule:

1. The **release build produces symbol artifacts** (PDB on Windows, dSYM on macOS) as separate release
   assets — symbols travel as build artifacts, never inside the installer.
2. A CI proof runs `minidump-stackwalk` (0.27.0) against a deliberate crash from the **same build**
   and asserts that a known frame (e.g. the crash-demo function) is resolved by name. Without that
   proof, the crash feature is not done.
3. If the release profile proves incompatible with symbol generation (`strip = "symbols"` +
   MSVC PDB), the fallback is the existing `profiling` profile (inherits release, `strip = "none"`,
   `debug = true`, `Cargo.toml [profile.profiling]`) for a symbol/staging build, with the caveat that the tested
   binary must be the shipped one. `[UNVERIFIED]` until measured; G-B7-17 discharges it.

### 8.6 The crash UX and interaction with the supervisor

- On next launch after a crash, the shell detects an **unconsumed** crash record (manifest present,
  `acknowledged` absent) and shows a non-blocking banner: "codedon closed unexpectedly. Review the
  crash report" → opens the record's dialog. It also tells the engine's supervisor story if the
  engine crashed separately (the existing diagnostics dialog, §2.4).
- A crash **during an agent turn** is recorded in the session's event log as `engine_crashed` with
  the dump id (architecture §9.6) so a receipt says the evidence is inadmissible rather than claiming
  completion. The engine already writes a `clean-shutdown` marker at §8.1 of the architecture; the
  crash record links to that fact.
- The crash-loop path is unchanged: 5 failures/60 s → one diagnostics dialog (already implemented);
  B7 adds the crash record to that dialog's "Copy diagnostics".
- A crash **of the crash monitor** is not reported (it is the reporter); its absence is logged once at
  startup ("crash reporter unavailable") and shown in doctor.

### 8.7 Tests (each becomes a gate)

1. **Simulated crash** (`CrashHandler::simulate_exception`/`simulate_signal`) writes a complete record
   and the monitor exits; the record parses as `crash/1`.
2. **Real crash** (a production-mode release binary, not `simulate`) writes a dump and
   `minidump-stackwalk` resolves the frame (this is the symbol gate too).
3. **No monitor** → the crash is not silent: the record is absent and the next launch says "no crash
   report was written" instead of claiming one.
4. **Redaction** → a fixture log containing a token-shaped string, an absolute path and a prompt
   sentence does not appear verbatim in `crash.json` or the support bundle.
5. **Retention** → 7 simulated crashes leave 5 records / the cap.
6. **Monitor does not outlive its purpose** → after a normal shell exit the monitor process is gone
   within the timeout; after a forced kill it exits after writing.
7. **No silent upload** → a network-monitor test asserting the app makes no request to an upload
   endpoint (the test can only assert the absence in code; recorded as a review rule).

---

## 9. Release pipeline (CI)

### 9.1 Jobs, runners, and pinned actions (versions read 2026-12-02)

`.github/workflows/release.yml` (new; `ci.yml` keeps its gates), triggered by a `v*` tag or manual
dispatch with a channel input:

| job | runner | what it does | artifacts |
| --- | --- | --- | --- |
| `preflight` | `ubuntu-24.04` | version-sync gate (§9.4), `cargo deny`, licence bundle check, SBOM generation for the workspace, config/schema checks, changelog has an entry | `sbom-rust.cdx.json`, `sbom-web.cdx.json`, licence bundle |
| `build-windows` | `windows-2025` | stage sidecars (`tools/stage-sidecars.ps1`, extended), `pnpm tauri build --bundles nsis,msi`, sign (conditional), checksums | NSIS `.exe`, MSI, `.sig` files, SHA256SUMS, SBOM attestation input |
| `build-macos` | `macos-15` (arm64) | `rustup target add x86_64-apple-darwin`, stage universal sidecars, `pnpm tauri build --target universal-apple-darwin --bundles app,dmg`, sign app, notarize+staple app, build+sign DMG, notarize+staple DMG, verify, compute the `.app.tar.gz` signature | DMG, `.app.tar.gz` + `.sig`, SHA256SUMS |
| `verify` | Windows + macOS | install the just-built installers on the runner (silent per-user NSIS to a temp dir; macOS mount DMG, copy, run `--smoke`), uninstall, assert receipts; verify signatures/staples; **Windows upgrade N→N+1** when a previous installer is available | verification receipts |
| `publish` | `ubuntu-24.04` | generate the manifest (§6.3), validate it against the plugin's parser, upload a **draft** GitHub release, attest artifacts + SBOM, and only then flip the channel feed | release notes, manifest |

Pinned actions (the repo already pins by commit; these are the current tags/dates):

| action | version (2026-12-02) | notes |
| --- | --- | --- |
| `actions/checkout` | `v7.0.1` (2026-07-20) | repo already uses v4.2.2 pins; the release job re-pins deliberately |
| `actions/setup-node` | `v7.2.0` (2026-12-02) | Node 26.13.0 (repo pin) |
| `pnpm/action-setup` | `v6.1.1` (2026-11-03) | pnpm 12.9.1 |
| `Swatinem/rust-cache` | `v2.9.3` (2026-10-20) | shared keys per job |
| `actions/upload-artifact` | `v7.0.2` (2026-10-07) | matrix artifacts (name per runner) |
| `actions/download-artifact` | `v8.0.2` (2026-10-07) | publish job collects |
| `actions/attest-build-provenance` / `actions/attest` | `v4.2.2` (2026-08) | provenance by default, SBOM attestation via `sbom-path` (limit 16 MB) |
| `softprops/action-gh-release` | `v3.0.5` (2026-11-30) | alternative: `gh release create` (gh is on the runners) |
| `tauri-apps/tauri-action` | `action-v1.0.0` (2026-06-29) | **not adopted** (§2.2); recorded for comparison |
| `artifact-signing-cli` | current crate | installed via `cargo install` or the Azure action; the signing front door |
| AQC | — | not needed |

Runners: `windows-2025`, `macos-15` (arm64), `macos-26-intel` (x86_64) or `macos-26` for a native
universal job; `macos-latest` is not used (it floats between versions, and the architecture forbids
`continue-on-error`/skipped macOS).

### 9.2 Signing secrets and the gating matrix

| secret | used by | if absent |
| --- | --- | --- |
| `AZURE_CLIENT_ID` / `AZURE_CLIENT_SECRET` / `AZURE_TENANT_ID` (+ account/profile/endpoint config) | Windows signing job | Windows build is unsigned; `preflight` marks `signed=false`; publish refuses `stable` |
| `TAURI_SIGNING_PRIVATE_KEY` / `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | updater artifacts (both OSes) | `tauri build` fails if `createUpdaterArtifacts` is on and a pubkey is configured → the job passes a config overlay disabling updater artifacts and records `updater=false`; publish refuses a channel whose clients would expect updates |
| `APPLE_CERTIFICATE` / `APPLE_CERTIFICATE_PASSWORD` / `APPLE_SIGNING_IDENTITY` | macOS signing | ad-hoc or unsigned build; notarization skipped; publish refuses `stable` |
| `APPLE_API_KEY` / `APPLE_API_ISSUER` / `APPLE_API_KEY_PATH` (or `APPLE_ID`/`APPLE_PASSWORD`/`APPLE_TEAM_ID`) | notarization | notarization skipped with a warning; publish refuses `stable` |
| `KEYCHAIN_PASSWORD` | temporary keychain in the macOS job | the job's keychain uses a generated password (never logged) |
| `GITHUB_TOKEN` | release upload, attestations | publish cannot run |

Rule (the old repo's, kept): **the pipeline never fabricates a signature or a signed claim.** A job
that cannot sign prints `::warning::` with the missing secret names, writes `signed: false` into the
release manifest, and the publish job's first step is a gate that refuses to publish a `stable`
release whose manifest says `signed: false` or `updater: false` or whose OS matrix is incomplete.

### 9.3 Checksums, SBOM, licence bundle, attestations, claims

| artifact | how | notes |
| --- | --- | --- |
| `SHA256SUMS` | `sha256sum` over every published file except the feed | signed with the minisign key? No: checksums are covered by the release's signature chain; the feed's `signature` fields are the authority. Old repo's rule (checksums first, feed last) is kept |
| SBOM (Rust) | `cargo cyclonedx --format json --all` per workspace (root, shell, vendored daemon) | CycloneDX 1.6; committed `THIRD_PARTY.md` remains the human audit trail; a CI drift step regenerates it |
| SBOM (web) | `@cyclonedx/cyclonedx-npm` against `apps/codedon/pnpm-lock.yaml` | the existing npm licence gate (`scripts/check-licences.mjs`) stays the enforcement; the SBOM is the artifact |
| licence bundle | `LICENSES/` + `THIRD_PARTY.md` + `THIRD_PARTY-WEB.md` + the new `NOTICE` for the release | already shipped as app resources (§4.5) so the About dialog can show them; the release copy is the same bytes, hash-recorded |
| attestations | `actions/attest-build-provenance` on every installer/updater artifact; `actions/attest` with `sbom-path` for the SBOMs | requires `id-token: write`, `attestations: write` |
| claims | the release job writes a machine-readable `claims.json` (versions, pins, toolchain, signed state, notarization ids, SBOM hashes, test results) | the old repo's claims-ledger idea at release granularity; the publish gate reads it |
| release notes | generated from `CHANGELOG` + the manifest; include the honest unsigned/not-notarized/SmartScreen sentence when applicable | never generated prose that claims a test that did not run |

### 9.4 One version source

Today: root workspace `0.1.0`, shell crate `0.1.0`, `package.json` `0.1.0`, `tauri.conf.json` `0.1.0`
— four copies that happen to agree. The bundler and the updater read **`tauri.conf.json` only**; the
shell's `app_info.version` is the *shell crate* version (`src/commands/app.rs:97`), the engine reports
its own crate version, and the contract has its own revision. The rule:

- `tauri.conf.json.version` is canonical for the release.
- `tools/check_versions.py` asserts equality of: root workspace package version, shell crate version,
  `package.json` version, `tauri.conf.json` version, and both binaries' reported `--version` when
  built. `contract/v1/VERSION` is a *schema revision*, not an app version — it is checked to be
  stamped, not equal.
- The release tag is `v<version>`; the preflight job refuses a tag that differs from
  `tauri.conf.json.version` (a release whose installer says one version and whose tag says another is
  how update feeds get poisoned).

### 9.5 What is runnable on hosted runners (and what is not)

| check | Windows runner | macOS runner | notes |
| --- | --- | --- | --- |
| silent per-user NSIS install to a temp dir (`/D=` or `/S`) | ✅ (no admin) | — | then launch `codedon.exe --smoke --data-dir <temp>` and assert the smoke report |
| silent uninstall + leftovers assertion | ✅ | — | includes "data dir retained" and "delete-app-data removes it" |
| MSI install | ✅ (VBScript optional feature must be present; runner has it — `[UNVERIFIED]` on the current image) | — | per-machine MSI on a runner is fine (admin available) |
| DMG mount + copy + `--smoke` | — | ✅ | `hdiutil attach`, copy to `$RUNNER_TEMP`, run, `hdiutil detach` |
| Gatekeeper/notarization proof | — | ✅ when signed; skipped with a recorded reason when not | `spctl -a -vv`, `stapler validate` |
| Windows Authenticode proof | ✅ when signed | — | `Get-AuthenticodeSignature` |
| upgrade N→N+1 | ✅ if the previous installer is downloadable (release asset) | — (bundle swap is tested by the plugin's own tests; a real update test needs the feed) | the first release has no N-1, recorded |
| real auto-update end-to-end | ✅/✅ only with a signed feed and secrets | same | `[UNVERIFIED]` until the first signed release; gate G-B7-20 |
| crash dump symbolication | ✅ (build + deliberate crash + `minidump-stackwalk`) | ✅ (same, with dSYM) | G-B7-17 |

### 9.6 Publishing order, immutability, and undoing a bad release

1. Draft release with all artifacts + checksums + SBOMs + licence bundle.
2. Attestations, then verify each downloaded artifact's signature/notarization **from the release
   URL** (not the build dir) in a final job.
3. Publish the release (immutable: GitHub release assets replaced only by a new version; the old
   artifacts stay for support).
4. Publish the channel feed **last** (`latest.json`), as the old repo's distribution doc required
   ("versioned immutable files first, the feed last"), so a half-published release is invisible.
5. A bad release: `rollout: 0` and/or `min_supported_version` in the feed (instant, no new binary),
   then a forward fix. Deleting a GitHub release is not a rollback for clients that already updated.

### 9.7 What the pipeline refuses (each is a gate)

- an unsigned `stable` publish, a missing notarization staple, a missing MSI/NSIS artifact, a matrix
  with one OS skipped or `continue-on-error`;
- a tag that does not match `tauri.conf.json.version`, or a `version:build` build metadata that the
  MSI/NSIS version fields cannot express;
- a feed whose manifest does not deserialise with the plugin's own types, whose `platforms` entries
  lack `signature`, or whose versions disagree with the artifact names;
- a release without an SBOM, a licence bundle, or a `claims.json` entry per artifact;
- a release whose `SHA256SUMS` does not match the uploaded bytes.

---

## 10. First run

### 10.1 Windows

**Before the app exists: WebView2.** The installer's `downloadBootstrapper` runs Microsoft's
bootstrapper silently when the Evergreen runtime is missing or below `minimumWebview2Version`
(`windows/nsis/includes/webview2.nsh`; `tauri-utils` `config.rs:1250-1299`). Consequences and
decisions:

- The app cannot start without WebView2, so the installer is the only place a useful message can be
  shown. `downloadBootstrapper` requires an internet connection; `embedBootstrapper` (+1.8 MB) is the
  offline-friendly variant. B7 keeps `downloadBootstrapper` and records that an offline machine needs
  a WebView2 installer — the old repo's lesson was to *not* bundle 127 MB for a case it never tested.
- `minimumWebview2Version` is currently `110.0.1587.0` (a Feb-2023 floor). It should be the oldest
  runtime the WebView2 parity suite actually runs on. This host runs 158.0.4370.45 `[MEASURED]`; the
  exact floor is set at G-B7-12 after the WebView2-hosted parity run, not invented here.
- The installer's finish page's "Run codedon" checkbox is the only auto-launch; no silent run after
  install, no start-at-login by default (autostart is the existing plugin, off until the user opts in).

**Install shape.** Per-user, no UAC, `$LOCALAPPDATA\codedon`, Start Menu shortcut, optional desktop
shortcut (the finish page), one ARP row, one uninstaller, no PATH changes, no services, no registry
beyond the ARP/`Manufacturer\Product` keys and the autostart value. Exactly the old repo's UX, with
the data directory separated (§7.2).

**First launch** (the ordered sequence the shell implements; each step has a user-visible failure):

1. Resolve the mutable root (`app_local_data_dir()`); create it with user-only permissions; if it is
   not writable, show a native dialog with the path and exit (no half-started app).
2. Spawn `codedon-crashmon`; install the crash handler.
3. Resolve and stage the engine/daemon/CLI builds (§7.3); verify their SHA-256.
4. Start the engine with an explicit `--data-dir`; wait for `ready` (the supervisor's four-state
   machine already exists). On failure: the existing diagnostics dialog with log path, last stderr
   lines, Copy diagnostics (now also including the crash/diagnostic bundle path).
5. Show the window (it is created `visible: false` today, `tauri.conf.json:26`) only when ready or
   when the failure dialog is up. The step-6 smoke measured real launch → `ready` in 1.57 s; the
   installed first launch adds data-dir creation and staging, which is why the cold-start gate stays
   "≤ 2 s" from the UI decision (G-B7-11).
6. First-run choices: update check on/off (default on, §6.6), crash reporting is local by default
   (no choice needed; the first crash's dialog is where the user sees it), autostart off.
7. Doctor checks (B6 surface) gain the B7 rows: WebView2 version, installed-vs-staged build hashes,
   crash monitor alive, update feed reachable (only when checked), disk space, "two installations
   detected" (§4.3), signature state of the running app.
8. Optionally start the workspace-trust flow (exists) — B7 does not change trust.

**WebView2 uninstall edge**: Windows does not remove the WebView2 runtime when codedon is uninstalled
(it is a shared Evergreen runtime). Correct; the docs say so.

### 10.2 macOS

**Install shape.** The DMG window shows the app and the Applications alias (the existing
`appPosition`/`applicationFolderPosition`/`windowSize` config is the standard drag layout,
`tauri.conf.json:79-83`). The user drags `codedon.app` to `/Applications`; running from the mounted DMG
is possible but the updater cannot swap a bundle on a read-only volume — the first-run check detects
"running from a read-only location / from the DMG" and tells the user to copy it, rather than failing
the first update mysteriously.

**Gatekeeper.** A signed + notarized + stapled app opens with no prompt on first launch. An unsigned or
ad-hoc build is blocked; the local-dev path is ad-hoc + right-click-open, and the app's About/doctor
says "not notarized". This is the honest state and must not be described as "signed" in any doc.

**TCC / permissions.** B7 itself needs none: no camera, mic, contacts, screen recording or
accessibility. The computer-use helper (a separate phase) will need Accessibility and Screen Recording
grants; the rules are already recorded (stable bundle id + Team ID + a helper inside the signed app
bundle so grants survive updates, §7.5). B7 must not ship an Info.plist usage description for a
capability it does not use; when the helper lands, its usage strings land with it.

**Login item / background.** The existing autostart plugin writes a login item when the user opts in;
off by default. `terminald` is not a launchd daemon: it is started by the app and lives as long as the
user's session; a reboot ends sessions (documented, §7.6 of the terminal record).

**Uninstall.** Drag to Trash removes the bundle only; the data root and the WebKit data stay. The
app's Settings offers "Remove codedon data…" with the absolute path and size, exactly the Windows
checkbox semantics (§7.7). The docs state both.

### 10.3 The first-run contract (what "the app works" means on a clean machine)

| step | Windows clean VM | macOS clean VM |
| --- | --- | --- |
| install from the published artifact | NSIS per-user, no admin | drag from DMG |
| first launch with no checkout, no Node, no Rust, no Python | ✅ (all shipped binaries staged; no PATH search — `engine/binary.rs:6-17`) | ✅ |
| WebView2 / WKWebView present | bootstrapper ensures it | OS component |
| crash monitor and daemon staged | ✅ (hashes printed by doctor) | ✅ |
| engine connects and `doctor` is green | ✅ | ✅ |
| update check (if enabled) reaches the feed | ✅ | ✅ |
| uninstall leaves data unless asked | ✅ | ✅ (in-app removal) |
| no network request on startup unless the update check runs | ✅ (review rule + test §8.7-7) | ✅ |

The old repo's "no system Python, stripped PATH" proof is replaced by this table: the analogous risk is
"the packaged app shells out to something not installed". B7's proof: run the installed app on a clean
VM with a `PATH` that contains only the system directories, register a workspace, open a file, start a
terminal, and run `doctor` — all from the installed tree (G-B7-12).

---

## 11. Risks (each with a falsifier)

| id | risk | likelihood | impact | mitigation | falsifier |
| --- | --- | --- | --- | --- | --- |
| R-B7-1 | **Signing/notarization procurement** (Azure Artifact Signing account + identity validation, Apple Developer Program + Developer ID cert) is an external blocker | high | high (cannot ship a trusted release) | start week 1 (architecture R13); the pipeline is built and exercised **unsigned** now; every release records `signed:false` honestly | the product is otherwise ready and no certificate exists |
| R-B7-2 | **Windows installer upgrade while an old process holds a file** | medium | high (failed update) | stage every non-shell executable outside `$INSTDIR` (§7.3); updater stops the engine first; NSIS Restart Manager closes the shell | any `file in use` / abort during an upgrade test |
| R-B7-3 | **NSIS per-user upgrades prove unreliable in practice** (the architecture's L2 falsifier) | medium | high | upgrade N→N+1 is a gate on real bytes, not a code read; the MSI is the fallback shape | two consecutive releases fail the upgrade test on a clean VM |
| R-B7-4 | **macOS path never run here** (no Mac, no Xcode, no notarization) | high | high (half the market) | every macOS step is `[UNVERIFIED]`; the CI job runs on `macos-15`/`macos-26-intel` and the real-hardware checks are gates; nothing macOS is claimed from source reading alone | the first release whose DMG was never mounted on a real Mac (the architecture's R1 test) |
| R-B7-5 | **DMG creation fails headless** (Finder/AppleScript, -1743) | medium | medium | the bundler already appends `--skip-jenkins` in CI and has a named hint; the release job retries once with `TAURI_BUNDLER_DMG_IGNORE_CI=true` and records which path ran | a CI run where the DMG step needs a human |
| R-B7-6 | **Data-dir rename is a breaking change done late** | low (pre-release) | high after release | do it in B7, before the first public version; after that it is permanent; the gate asserts the installer and data dir are disjoint | a released build writing into `$INSTDIR` |
| R-B7-7 | **Updater key compromise or loss** | low | critical | offline keys, two backups, `requireSignedVersion`, platform signature check, rotation release window, `rollout: 0` kill switch | an update cannot be verified by the previous key |
| R-B7-8 | **Crash dumps leak secrets** (tokens, prompts, paths) | medium | high (trust/privacy) | local-only in B7; never auto-uploaded; support bundle is an explicit file list; dump inclusion is an explicit opt-in with a warning; `crash.json` excludes the data by construction | an uploaded or receipt-attached dump, or a bundle containing a token |
| R-B7-9 | **Staged rollout is untested without a feed** | high | medium | pure-function cohort gate + fake-feed integration test; the real two-version test is gated on the first signed release | a release where the cohort gate cannot be exercised at all |
| R-B7-10 | **MSI/WiX 3.14 is the old toolset and may warn/ICE** | medium | low (secondary artifact) | MSI is the enterprise secondary; warnings recorded, install/uninstall tested; upgrade family pinned | an enterprise request that the MSI cannot satisfy |
| R-B7-11 | **Tauri bundler toolchain download at build time** (NSIS/WiX) is a network/CI dependency | low | medium | SHA-verified by the bundler; cache the tools dir per runner; a locked-down runner with no network fails loudly with the URL named | a CI run that cannot download NSIS |
| R-B7-12 | **No symbols in the shipped dump** | medium | medium (support quality) | symbol artifacts + `minidump-stackwalk` gate (§8.5) | a crash report that cannot be symbolicated |
| R-B7-13 | **The `raw_json` rollout extension becomes a supported schema we must maintain** | low | low | it is our field, ignored by the plugin; documented in one place (the manifest schema) and validated by our own job | a feed change that the app cannot parse |
| R-B7-14 | **Windows WebView2 floor drifts** | medium | low | the floor is the tested runtime; `minimumWebview2Version` causes an update attempt when older | a user on an old Evergreen runtime whose app fails to render |
| R-B7-15 | **Two installations (NSIS + MSI) confuse data ownership** | medium | low | one data root shared by both (by identifier); doctor reports both install paths; docs say choose one | data loss or duplicate installs reported |

---

## 12. B7 gates (each testable, in the repository's gate style)

| id | gate | how it proves it |
| --- | --- | --- |
| **G-B7-1** | `pnpm tauri build` produces bytes | `default-run` fixed; on `windows-2025`, `pnpm tauri build --bundles nsis` leaves `bundle/nsis/codedon_<v>_x64-setup.exe`; on `macos-15`, `--target universal-apple-darwin --bundles app,dmg` leaves the `.app`, DMG and `.app.tar.gz`; both jobs assert file size > 0 and print hashes |
| **G-B7-2** | all four sidecars ship | the installer/DMG payload lists `codedond`, `codedon-mcp`, `codedon-terminald`, `codedon-terminal`; each is spawned from the staged/stable path (log line + doctor) |
| **G-B7-3** | unsigned local build is allowed and labelled | `--no-sign` / no env on both OSes builds; the About/doctor says "unsigned"; no fake signature in the artifact |
| **G-B7-4** | signed artifacts verify | `Get-AuthenticodeSignature` = Valid on exe + installer + MSI; `codesign --verify --deep --strict`, `spctl -a -vv`, `stapler validate` on app + DMG; release manifest records signer identities |
| **G-B7-5** | updater artifacts + signatures | `.app.tar.gz.sig` and NSIS `.sig` exist; the manifest parses with the plugin's types; `requireSignedVersion` rejects a version-mismatched fixture; no sig file when the key is absent (build refuses) |
| **G-B7-6** | install/uninstall/delete-data | silent per-user install to a temp dir; data written under `%LOCALAPPDATA%\dev.codedon.desktop` and **not** under `$INSTDIR`; uninstall removes `$INSTDIR`, ARP, shortcuts, keeps data; `/DELETEAPPDATA` removes data; macOS "remove data" does the same |
| **G-B7-7** | upgrade N→N+1 | a previous installer upgrades to the new one silently, version/tag match, data preserved, running shell closed by the installer/updater, no `file in use` |
| **G-B7-8** | no executable runs from `$INSTDIR` except the shell | during an update with a live terminal session and a running engine, the installer succeeds and the old daemon keeps serving (`ping` + session list unchanged) |
| **G-B7-9** | staged-dir cleanup | after 5 forced updates, `runtime/` contains ≤ 3 builds and the live daemon's dir is never deleted; `bin/codedon-mcp` is the current build |
| **G-B7-10** | update state machine + platform check | unit/integration: cohort gate, manifest extras, error codes; a tampered artifact is rejected by the minisign check; a fixture with a bad Authenticode/codesign signature is rejected by our check before `install()` |
| **G-B7-11** | cold start of the installed app | installed app → `ready` ≤ 2 s (UI decision G-10 budget) measured on a clean VM, logged in the release receipt |
| **G-B7-12** | clean-VM first run | no checkout, `PATH` = system dirs only: launch, register workspace, open file, start terminal, `doctor` green; WebView2 floor recorded |
| **G-B7-13** | `UpdateStatus` implemented | every B6 state reachable in tests; `unconfigured` still renders with no button when the feed is not configured; no dead control |
| **G-B7-14** | update privacy | feed request contains only version/os/arch/User-Agent (asserted by a local test server); no identifier field; check cadence stored and honoured |
| **G-B7-15** | version sync | `tools/check_versions.py` fails on a mismatch between tag, `tauri.conf.json`, shell crate, root workspace, `package.json`; a deliberate mismatch is a red test |
| **G-B7-16** | crash record written + fallback | simulated and real crash both produce `crash/1`; monitor-absent run says "no report written"; retention works; no network |
| **G-B7-17** | dump is diagnosable | `minidump-stackwalk` resolves a known frame from the shipped build; symbols are published as release assets |
| **G-B7-18** | doctor covers packaging | doctor reports installed version, signature/notarization state, staged build hashes, crash monitor state, two-installation detection, update channel |
| **G-B7-19** | publish gate | an unsigned/incomplete release is refused for `stable`; a nightly may be unsigned; the refusal names the missing proof |
| **G-B7-20** | real update end-to-end | on a signed staging feed: install previous, update, relaunch, version changes, data preserved, both signatures verified; **only with credentials** (recorded `[UNVERIFIED]` until then) |

---

## 13. Proposed edits to the governing documents (proposed, **not applied**)

1. **PARITY row `Packaging: MSI 1.1.0, installer tests, signing plan`** → replace the target with:
   "B7: NSIS per-user primary + signed MSI (per-machine, enterprise) + universal signed/notarized/
   stapled DMG; signed updater with platform-signature verification; crash reporting; release
   pipeline; first-run/uninstall". The old MSI's *checks* are ported; the format is not.
2. **PARITY's no-cut gate** → add clause 6: "An installed build on a clean Windows VM and a clean
   macOS VM starts, connects, renders and uninstalls; the release job's proof (signatures,
   notarization, checksums, SBOM) is attached to the release."
3. **Architecture §8.1 (files on disk)** → change the data root from
   `%LOCALAPPDATA%\codedon` / `~/Library/Application Support/codedon` to Tauri's
   `app_local_data_dir()` (`…\dev.codedon.desktop` / `…/dev.codedon.desktop`), add `runtime/`,
   `bin/`, `update/`, `run/` to the tree, and state that **nothing mutable lives in the install
   directory**.
4. **Architecture §9.5** → replace the "previous build is restored from `<data-dir>/update/previous/`"
   sentence with the actual rollback levels: (a) downloaded-bytes discard, (b) macOS bundle-swap
   restore, (c) forward-fix + feed kill switch; "downgrade" is not supported and the reason
   (`allowDowngrades: false` at two layers) is stated.
5. **Architecture §9.6** → add the `crash/1` record shape, the `codedon-crashmon` sidecar, the rule
   that `crash.json` excludes tokens/prompts/paths by construction, and the symbol-artifact
   requirement.
6. **Architecture §9.7** → add **L5**: "All shipped executables except the shell run from a
   user-writable versioned runtime directory; the install directory is replaced whole by the
   installer, and no process runs from it except the shell." Add **L6**: "The MCP server has a stable
   user-writable path because third-party configs reference it; it is replaced by rename, not by path
   change."
7. **DECISIONS.md** → add decision 5: packaging/signing/update/crash as described in §0, with the
   falsifiers from §11 (NSIS upgrades, signing procurement, data-dir placement, macOS never run).
8. **`apps/codedon/src-tauri/Cargo.toml`** → `default-run = "codedon"` (and a comment that the fake
   engine must never be a bundle candidate) — this is the D1 fix.
9. **`apps/codedon/src-tauri/tauri.conf.json`** → the §4.5 config, with every credential-shaped value
   absent (`signCommand` in a CI overlay file, `signingIdentity` only in a dev overlay,
   `upgradeCode` and `pubkey` committed once generated), `licenseFile` re-pointed at a dual-licence
   `LICENSE-NOTICE.txt`, and `windows.allowDowngrades: false`.
10. **`docs/installer.md` (new, new repo)** → the updated "Building and installing codedon" for the
    Tauri artifacts, replacing the old repo's WiX-5 document as the user-facing install/update doc;
    the old document stays as the read-only parity reference.
11. **`docs/DISTRIBUTION.md` (new)** → the feed layout, manifest schema (§6.3, including the
    bundle-qualified **and** plain platform keys, `channel`, `rollout`, `min_supported_version`,
    artifact hashes), signing/hosting trust model, publish order, rollback policy. Ports the old
    `distribution.md` honesty rules to the new artifacts.
12. **`deny.toml`** → no change needed for the crash closure (all MIT/Apache/BSD families are already
    allowed); if `security-framework` is added on macOS only, note it in `THIRD_PARTY.md`.
13. **`.github/workflows/release.yml`** → new (not applied here); `ci.yml` keeps its gates and gains
    the `default-run` build fix check (the release job's first step is the bundle build).

---

## 14. Unverified and open items (each names where it is discharged)

1. **No macOS command was run.** No `codesign`, `notarytool`, `stapler`, `hdiutil`, no DMG build, no
   universal sidecar. Everything in §4.4, §5.2 and the macOS half of §8 is source-read, not measured.
   Discharged by G-B7-1/4/6/12 on the macOS runners and a real Mac.
2. **No signed artifact exists here** (no cert, no Azure account, no Apple account, no
   `~/.tauri` key — measured). §5.1–§5.4's orders and proofs are `[VERIFIED from source]` but not
   `[MEASURED]`. Discharged by G-B7-4/5/20.
3. **No installer was built** (the build fails at D1). Artifact sizes in the release notes are not
   known yet; the only measured sizes are the binaries themselves (§3.1). Discharged by G-B7-1.
4. **The WebView2 bootstrapper path and the `minimumWebview2Version` floor** were not exercised.
   Discharged by G-B7-12.
5. **The `resources` map** for `LICENSES/`/`THIRD_PARTY*.md` was not run through the bundler; path
   semantics (`_up_` handling on Windows, `Contents/Resources` on macOS) must be verified by the build
   and the About dialog's resource_dir read. Discharged by G-B7-1 + the About test.
6. **`default-run` is the only build blocker?** The failure occurred before cargo build; a second
   build attempt (after the fix, which is app code and therefore out of scope for this record) may
   surface further issues (e.g. `custom-protocol` feature wiring, sidecar validation in `build.rs`).
   Discharged by G-B7-1.
7. **Tauri's updater macOS install path** (rename swap, admin AppleScript) was read but not executed;
   the `osascript` admin path is unverified on a real machine. Discharged by G-B7-10/20.
8. **`artifact-signing-cli` version and invocation** were read from Tauri's current docs; the exact
   CLI release and its flags must be pinned at integration time (it is a fast-moving Azure service).
   Discharged by G-B7-4.
9. **Windows MSI install on the runner** depends on the VBScript optional feature; the current
   `windows-2025` image was not checked. Discharged by G-B7-1/7.
10. **Crash symbol generation under the release profile** (`strip = "symbols"` + MSVC PDB, dSYM on
    macOS) is not measured; the fallback (`profiling` profile or split debug info) is a hypothesis.
    Discharged by G-B7-17.
11. **Crash-monitor lifecycle** (orphan handling, one monitor per launch) is designed, not
    implemented. Discharged by G-B7-16.
12. **GitHub runner labels at release time** float (macOS 26 is the current `macos-latest`); pinning
    `macos-15`/`macos-26-intel` explicitly is the mitigation, but the available labels are checked at
    integration time. Discharged by the release job's first run.
13. **No end-to-end update test can run before the first signed release.** The two-version update and
    the platform-signature check against a real artifact are `[UNVERIFIED]`; G-B7-20.
14. **TCC/grant survival across updates** (computer-use helper) is a later phase; B7 only fixes the
    identity decisions that make it possible. Cross-referenced, not discharged here.

---

## 15. Sources

**Primary code read (fetched from crates.io / the repository, 2026-12-02):**

- `tauri` 2.13.0 — `path/desktop.rs`, `path/android.rs` (`app_local_data_dir` = `data_local_dir()/<identifier>`).
- `tauri-cli` 2.13.0 — `src/build.rs` (`MACOSX_DEPLOYMENT_TARGET`), `src/bundle.rs` (updater signing,
  binary patching, key/pubkey check), `src/signer/sign.rs` (`--app-version` warning),
  `src/helpers/updater_signature.rs` (trusted-comment version, key generation, 0o600 key files).
- `tauri-bundler` 2.11.0 — `src/bundle/windows/{nsis,msi,sign,util}`, `src/bundle/macos/{app,sign}`,
  `src/bundle/macos/dmg/mod.rs`, `src/bundle/updater_bundle.rs`, `src/bundle.rs`,
  `src/bundle/settings.rs`, `src/bundle/windows/nsis/installer.nsi`,
  `src/bundle/windows/nsis/includes/{process,webview2}.nsh`.
- `tauri-utils` 2.11.0 — `src/config.rs` (`WebviewInstallMode`, `WindowsConfig::allow_downgrades`,
  `NsisSettings::installer_hooks`, `WixSettings::upgrade_code`, `create_updater_artifacts`,
  `external_bin`).
- `tauri-plugin-updater` 2.14.1 — `src/config.rs` (`require_signed_version`, `allow_downgrades`,
  `windows.install_mode`), `src/updater.rs` (target search with bundle type, `Update.raw_json`,
  `restore_update`, Windows NSIS `ShellExecute` `/UPDATE`, macOS bundle swap, AppImage).
- `tauri-macos-sign` 2.5.0 — `src/lib.rs` (`notarytool submit --wait`, `stapler staple`, log on
  failure), `src/keychain.rs` (`codesign --force -s … --options runtime`, keychain import).
- `crash-handler` 0.8.1 — `src/lib.rs`, `README.md`; `crash-context` 0.8.0 — `src/mac.rs`;
  `minidumper` 0.11.0 — `src/lib.rs`, `README.md`; `minidump-writer` 0.13.0 — `README.md`.
- `minisign-verify` 0.3.0 (plugin dependency); `minisign` 0.10.0 (root lock, B2).
- `security-framework` 3.7.0 — `src/os/macos/code_signing.rs` (`SecStaticCodeCheckValidity`, `Flags`).
- `windows-sys` 0.61.2 — `Win32/Security/WinTrust` (`WinVerifyTrust`), feature
  `Win32_Security_Cryptography_Certificates`.
- The repository itself: `apps/codedon/src-tauri/{tauri.conf.json,build.rs,Cargo.toml}`,
  `apps/codedon/src-tauri/src/{app.rs,lib.rs,commands/{app,allowlist}.rs,engine/{binary,data_dir,
  supervisor}.rs,terminal/mod.rs}`, `crates/{engine,terminal}/src/{data_dir,mcp,runtime}.rs`,
  `tools/stage-sidecars.ps1`, `.github/workflows/ci.yml`, `deny.toml`, `Cargo.toml`,
  `docs/{PARITY,DECISIONS,rebuild-core-architecture,scaffold-step6-evidence,
  scaffold-step9-evidence}.md`, `docs/research/{phase-b6-settings,step-9-terminal-stack}.md`.

**Old product (read-only):** `scraplibrary/docs/installer.md` (per-user WiX 5 MSI, real install
receipts, ICE table, signing plan, `update.json`/`check-updates.ps1`),
`scraplibrary/docs/distribution.md` §3 (unsigned state, `sign-release.ps1` fail-closed behaviour,
`-WhatIf`/`-AllowUnsigned`, timestamping), §4 (hosting/feed order, "versioned immutable files first,
the feed last"; version pinning/rollback; "SHA-256 does not prove the file is the developer's"),
§5 (release workflow and the rule that a missing certificate means `unsigned:true`, never a claim),
`scraplibrary/docs/ecosystem-adoptions.md` §2.3 (crash-handler/minidumper adoption research, the
compromised-context caveats and the "no redaction API" finding).

**Registries and services (fetched 2026-12-02):**

- crates.io: tauri 2.13.0 (2026-11-28), tauri-build 2.8.0, tauri-bundler 2.11.0, tauri-plugin-updater
  2.14.1 (2026-10-28), tauri-plugin-process 2.4.0, crash-handler 0.8.1 (2026-09-25), minidumper
  0.11.0 (2026-07-20), minidump-writer 0.13.0/0.14.0, minisign 0.10.0, minisign-verify 0.3.0,
  security-framework 3.7.0, windows-sys 0.61.2, cargo-cyclonedx 0.5.10, minidump-stackwalk 0.27.0,
  dump_syms 2.3.9, apple-codesign 0.29.0 (MPL-2.0, rejected), authenticode 0.6.0 (no verification).
- npm: `@tauri-apps/cli` 2.13.0, `@tauri-apps/plugin-updater` 2.14.1, `@tauri-apps/plugin-process`
  2.4.0, `@cyclonedx/cyclonedx-npm` 7.0.1.
- Tauri v2 docs: <https://v2.tauri.app/distribute/windows-installer/>, `/distribute/dmg/`,
  `/distribute/macos-application-bundle/`, `/develop/sidecar/`, `/distribute/sign/windows/`,
  `/distribute/sign/macos/`, `/plugin/updater/`, `/distribute/pipelines/github/` (fetched 2026-12-02).
- Microsoft: SmartScreen reputation for Windows app developers (EV no longer bypasses SmartScreen);
  Azure Artifact Signing docs (renamed from Trusted Signing during 2026); WebView2 Evergreen
  bootstrapper and fixed-runtime distribution.
- Apple: "Notarizing macOS software before distribution" (disk images are notarizable; staple
  recommended), `notarytool`, hardened runtime.
- GitHub: `actions/runner-images` README (macOS 26 / 15 / windows-2025 labels, 2026-12-02);
  release tags for `actions/{checkout,upload-artifact,download-artifact,setup-node,attest,attest-build-provenance,cache}`,
  `Swatinem/rust-cache`, `softprops/action-gh-release`, `pnpm/action-setup`,
  `tauri-apps/tauri-action` (`action-v1.0.0`), `actions/attest` README (SBOM via `sbom-path`).
- The `tauri-apps/tauri-action` README (updater JSON options) — read to reject it explicitly, not out
  of ignorance.

**Measured on this host (2026-12-02, Windows 11 26200):**

- `pnpm exec tauri build --bundles nsis --ci` → the `default-run` failure quoted in §3.1/§3.3 D1
  (log: `target/b7-tauri-build.log`).
- `pnpm exec tauri info` → WebView2 158.0.4370.45, Node 26.13.0, pnpm 12.9.1, tauri-cli 2.13.0,
  rustup 1.29.1 with toolchain 1.99.0.
- `Get-AuthenticodeSignature` → `NotSigned` on the built `codedond.exe` and the staged
  `codedon-terminald` sidecar; no `~/.tauri`; no `APPLE_*`/`TAURI_SIGNING_*`/`AZURE_*` variables.
- File sizes: `codedond.exe` release 7.44 MiB, `codedon-terminald` 2.62 MiB, `codedon-terminal`
  1.21 MiB, shell debug 38.11 MiB (no shell release built).
