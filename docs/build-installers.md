# codedon installer build record (2026-12-05, 0.1.1)

This is the build record for the coding-IDE/UX pass plus the installers produced from it. It is not a
release record: the Windows artifacts are **unsigned**, and the macOS artifacts are **not built on this
host** because Tauri's macOS bundling needs a macOS toolchain (`codesign`, `hdiutil`, the macOS SDK).

## Windows artifacts (built on this host)

Command, from `apps/codedon`:

```powershell
pwsh -NoProfile -File ../../tools/stage-sidecars.ps1
pnpm tauri build --bundles nsis --bundles msi --ci
```

Produced:

| artifact | bytes | SHA-256 |
| --- | ---: | --- |
| `apps/codedon/src-tauri/target/release/bundle/nsis/codedon_0.1.1_x64-setup.exe` | 39,211,585 | `6d98b43c3ed1b2b80e40628875c6e4dfc24cbdfa0d4697cf4ef9c8b4f70ccc43` |
| `apps/codedon/src-tauri/target/release/bundle/msi/codedon_0.1.1_x64_en-US.msi` | 57,040,896 | `ef063ac3c39d39211e69bf00713725f030ed304e8ab70073267ca9a6a632e587` |

The release shell (`src-tauri/target/release/codedon.exe`) was launched and stayed running; it was then
closed. Both installers are `NotSigned` (`Get-AuthenticodeSignature` → `NotSigned`).

All Windows child processes (engine, terminal daemon, crash monitor, jobs, Git, language servers, debug adapters, agents, tools, sidecars) are now created with `CREATE_NO_WINDOW`. A release-shell startup check enumerated the created conhost processes and found no visible top-level console window; the earlier flashing-console defect is fixed in this build.


### Sidecars staged into the bundle

`tools/stage-sidecars.ps1` built and staged these release binaries (verified byte counts and hashes):

| sidecar | bytes | SHA-256 |
| --- | ---: | --- |
| `codedond` | 110,581,760 | `8efd4cfd01f5417082f97455d31dc6d514ecf93751b2d330efb4c97ddeb42b7a` |
| `codedon-mcp` | 4,242,944 | `5ab0a7b4415136d406d092a855fda1cbccdf474fd6eeb7f0d3e79d932be0661f` |
| `codedon-terminald` | 549,888 | `bf008a95e3493dbd822a9544ab27b51da72577a3197455e2bab0c552a5f276ab` |
| `codedon-terminal` | 373,760 | `b519213beb33e86443d3944896a7621665d5328fa5a5a73b6880fce20eedac1f` |
| `codedon-crashmon` | 653,824 | `d2ecb55d282fa539c4166b0190bf821e1b8683d54f225793273551159cb1b0b9` |

The app stages sidecars into its user-writable `runtime/<sha8>/` directory at first launch and spawns
those copies; the installer's sidecar copies are replaced on upgrade, never executed from the install
tree.

## macOS (requires a macOS host)

Tauri does not cross-bundle macOS from Windows: the app binary needs a Mach-O link against the macOS
SDK, then `hdiutil`/`codesign` run on macOS. The repository's release workflow carries the exact jobs
(`.github/workflows/release.yml`):

```bash
# macOS runner
pwsh -NoProfile -File tools/stage-sidecars.ps1 -Triple universal-apple-darwin
CONFIG_ARGS="--config src-tauri/tauri.release.conf.json"
pnpm tauri build --target universal-apple-darwin --bundles app,dmg --ci $CONFIG_ARGS
```

The workflow has separate `macos-15` (arm64) and `macos-26-intel` (x86_64) jobs, and a universal
sidecar staging path (`lipo`) already used by `tools/stage-sidecars.ps1`. On a macOS host the expected
outputs are `codedon.app` and `codedon_0.1.1_universal.dmg` under
`src-tauri/target/universal-apple-darwin/release/bundle/`. They will be unsigned unless an Apple
Developer ID and notarization credentials are provided; this host has neither and no macOS SDK, so no
DMG is claimed here.

To produce the macOS artifacts, run the workflow on a macOS runner (or run the commands above on a Mac
with Xcode command-line tools). The same `tauri.release.conf.json` enables updater artifacts/signing;
without `TAURI_SIGNING_PRIVATE_KEY` that overlay is not usable, so use the default config for an
unsigned local DMG build.

## Installed and upgrade proof (this host)

The 0.1.1 artifacts were installed and exercised, not just built:

- **N → N+1 upgrade:** 0.1.0 NSIS installed, data marker written, a live terminal daemon started from
  the staged runtime, then 0.1.1 installed over it. Result: `previousVersion: 0.1.0`,
  `newVersion: 0.1.1`, `dataPreserved: true`, `liveDaemonSurvived: true`, all six payload files
  present. Evidence: [`docs/evidence/build/upgrade-0.1.0-to-0.1.1.txt`](evidence/build/upgrade-0.1.0-to-0.1.1.txt).
- **Clean install / uninstall / delete-data:** 0.1.1 installed, ARP row `0.1.1`, sidecars present,
  uninstall removed the install tree/ARP/shortcut and kept the data root, then a reinstall/uninstall
  with `/DELETEAPPDATA` removed the data root. Evidence:
  [`docs/evidence/build/installer-0.1.1.txt`](evidence/build/installer-0.1.1.txt).
- **Installed app health:** the installed 0.1.1 shell started its engine; `/v1/health` reported
  `engine.version: 0.1.1`, `schema_revision: 35`; every conhost created by the startup had **0 visible
  windows**. Evidence: [`docs/evidence/build/installed-0.1.1.json`](evidence/build/installed-0.1.1.json).

The data root was backed up before these proofs and restored afterwards. The machine still has legacy
1.1.0 payload files in `%LOCALAPPDATA%\codedon` from the older product family; 0.1.1 never executes
them (sidecars run from the staged runtime), and a clean machine receives only 0.1.1 files.

## What is not claimed

- No code signing / notarization / updater signatures.
- No local macOS run or DMG; that remains a macOS-host/CI task with the recorded blockers.
- No real WebView2/WKWebView installer-level automation (the installed shell/engine health and
  no-visible-console check are the installed-app evidence here).
