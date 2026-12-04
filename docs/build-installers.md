# codedon installer build record (2026-12-04)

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
| `apps/codedon/src-tauri/target/release/bundle/nsis/codedon_0.1.0_x64-setup.exe` | 39,213,176 | `6c0cea44a97c3f31ad030d8e576aaf84c5210782432caaea4858915808f000df` |
| `apps/codedon/src-tauri/target/release/bundle/msi/codedon_0.1.0_x64_en-US.msi` | 57,032,704 | `fc25a4d54a5ec967295a04b5d86a3b838c9118a4b129be6adfa6a563c235c9ee` |

The release shell (`src-tauri/target/release/codedon.exe`) was launched and stayed running; it was then
closed. Both installers are `NotSigned` (`Get-AuthenticodeSignature` → `NotSigned`).

All Windows child processes (engine, terminal daemon, crash monitor, jobs, Git, language servers, debug adapters, agents, tools, sidecars) are now created with `CREATE_NO_WINDOW`. A release-shell startup check enumerated the created conhost processes and found no visible top-level console window; the earlier flashing-console defect is fixed in this build.


### Sidecars staged into the bundle

`tools/stage-sidecars.ps1` built and staged these release binaries (verified byte counts and hashes):

| sidecar | bytes | SHA-256 |
| --- | ---: | --- |
| `codedond` | 110,547,968 | `d4e30b03501286a52acd1d0d41d452cb1011a3482ac6f82ef3874922fa85a8ea` |
| `codedon-mcp` | 4,242,944 | `f9daaffd9a5bdb96681ca823ed2d1172ea285216725f55fa0f85771d3ba8d715` |
| `codedon-terminald` | 549,888 | `bf008a95e3493dbd822a9544ab27b51da72577a3197455e2bab0c552a5f276ab` |
| `codedon-terminal` | 373,760 | `b519213beb33e86443d3944896a7621665d5328fa5a5a73b6880fce20eedac1f` |
| `codedon-crashmon` | 653,824 | `ba72ab8377473c6a9886bc93b547294669eb40a1163062f0bcfd84ac0e905c3b` |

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
outputs are `codedon.app` and `codedon_0.1.0_universal.dmg` under
`src-tauri/target/universal-apple-darwin/release/bundle/`. They will be unsigned unless an Apple
Developer ID and notarization credentials are provided; this host has neither and no macOS SDK, so no
DMG is claimed here.

To produce the macOS artifacts, run the workflow on a macOS runner (or run the commands above on a Mac
with Xcode command-line tools). The same `tauri.release.conf.json` enables updater artifacts/signing;
without `TAURI_SIGNING_PRIVATE_KEY` that overlay is not usable, so use the default config for an
unsigned local DMG build.

## What is not claimed

- No code signing / notarization / updater signatures.
- No local macOS run or DMG; that remains a macOS-host/CI task with the recorded blockers.
- No installed-app verification on this host after building: the installer's payload is constructed by
  Tauri from the staged sidecars and the release shell was launch-smoke-tested from the build tree.
