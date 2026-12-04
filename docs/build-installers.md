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
| `apps/codedon/src-tauri/target/release/bundle/nsis/codedon_0.1.0_x64-setup.exe` | 39,198,531 | `6bfd8adcf03272f3246f588df4876aa127bb09d98d53bad4ad898241c924e95b` |
| `apps/codedon/src-tauri/target/release/bundle/msi/codedon_0.1.0_x64_en-US.msi` | 57,032,704 | `f78b4b053ff56b0d1e991659acf69d0e74bdbdeb5f3e6877f52cf65d567bd1d6` |

The release shell (`src-tauri/target/release/codedon.exe`) was launched and stayed running; it was then
closed. Both installers are `NotSigned` (`Get-AuthenticodeSignature` → `NotSigned`).

### Sidecars staged into the bundle

`tools/stage-sidecars.ps1` built and staged these release binaries (verified byte counts and hashes):

| sidecar | bytes | SHA-256 |
| --- | ---: | --- |
| `codedond` | 110,549,504 | `60a389fcef402bdffd060144343a657dbb1b334bac16efd6740a72389ff34d9a` |
| `codedon-mcp` | 4,242,944 | `34677d579c76a638aa7cc9355b2c7bc771d00f1a74bc3fccc7d31415827b5551` |
| `codedon-terminald` | 549,888 | `bf008a95e3493dbd822a9544ab27b51da72577a3197455e2bab0c552a5f276ab` |
| `codedon-terminal` | 373,760 | `b519213beb33e86443d3944896a7621665d5328fa5a5a73b6880fce20eedac1f` |
| `codedon-crashmon` | 653,824 | `1ee30341a840928222f511586b66b291ab54400c2ccfb612817709ab9d815189` |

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
