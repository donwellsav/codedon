# Releasing codedon

*Phase B7. This is the operator's checklist; the pipeline is `.github/workflows/release.yml` and
the design record is [`research/phase-b7-packaging.md`](research/phase-b7-packaging.md). The B7
evidence (exact unsigned artefacts, hashes, gaps) is
[`scaffold-phase-b7-evidence.md`](scaffold-phase-b7-evidence.md).*

The one rule that governs every release: **never claim a signature, a notarization or a test that
did not happen.** A release with no signing credentials is unsigned, says so in its claims ledger,
and is refused for the `stable` channel. The pipeline prints `::warning::` naming the missing
secrets; it does not invent a thumbprint, a Team ID or a `signed: true`.

---

## 0. One-time provisioning (tracked as architecture R13)

| what | who | stored where |
| --- | --- | --- |
| Azure Artifact Signing account + certificate profile (Windows Authenticode) | maintainer/org | Azure subscription; runner gets `AZURE_CLIENT_ID`/`AZURE_CLIENT_SECRET`/`AZURE_TENANT_ID` + `CODEDON_WINDOWS_SIGN_COMMAND` (endpoint/account/profile, not secrets) |
| Apple Developer Program + **Developer ID Application** certificate | maintainer/org | `APPLE_CERTIFICATE` (base64 `.p12`), `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_TEAM_ID` |
| Apple notarization credentials | maintainer | prefer `APPLE_API_KEY` + `APPLE_API_ISSUER` + `APPLE_API_KEY_PATH`; fallback `APPLE_ID` + `APPLE_PASSWORD` (app-specific) + `APPLE_TEAM_ID` |
| updater minisign key | maintainer | `TAURI_SIGNING_PRIVATE_KEY` + `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`; two offline backups; the **public** key is committed in `src-tauri/tauri.release.conf.json` |
| repository variables | maintainer | `CODEDON_WINDOWS_SIGN_COMMAND` (the `artifact-signing-cli … %1` command) |

The Windows publisher string (`bundle.publisher` = `codedon contributors`) is the expected
Authenticode subject CN **and** the `update.json` publisher list entry. A legal-entity change is a
coordinated config + verification change, not just a line in `tauri.conf.json`.

### Updater key rotation

The minisign public key is compiled into the app, so rotation is two releases:

1. release **R** signed with the **old** key, shipping the **new** `pubkey` in its config;
2. release **R+1** signed with the **new** key.

Clients older than R verify R+1 with the old key and refuse it; that window is the reason the
rotation is planned, not accidental. If the private key is lost, existing clients can only be
updated by a full reinstall; record it, do not improvise.

---

## 1. Pre-release (the same steps the preflight job runs)

```pwsh
python tools/check_versions.py                 # tauri.conf == shell crate == workspace == package.json
python tools/check_versions.py --tag v0.1.0    # tag matches tauri.conf
python tools/test_release_plumbing.py          # manifest/claims/publish-gate self-test
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny check
python tools/check_dag.py && python tools/check_dag.py --self-test
pwsh -NoProfile -File tools/check-licence-gate.ps1
(cd apps/codedon && pnpm fmt:check && pnpm lint && pnpm typecheck && pnpm test && pnpm build)
(cd apps/codedon/src-tauri && cargo fmt --all --check && cargo clippy --all-targets --features custom-protocol -- -D warnings && cargo test --features custom-protocol)
```

Update `CHANGELOG`/release notes and `THIRD_PARTY.md`/`THIRD_PARTY-WEB.md` if a dependency moved
(the drift gates catch the tables; the prose is reviewed).

## 2. Build the installers

```pwsh
# Windows (from the repository root)
pwsh -NoProfile -File tools/stage-sidecars.ps1
cd apps/codedon
pnpm build
pnpm tauri build --bundles nsis,msi --ci
# with updater artifacts (requires TAURI_SIGNING_PRIVATE_KEY in the environment):
pnpm tauri build --bundles nsis,msi --ci --config src-tauri/tauri.release.conf.json
```

macOS (arm64 runner, universal):

```bash
rustup target add aarch64-apple-darwin x86_64-apple-darwin
pwsh -NoProfile -File tools/stage-sidecars.ps1 -Triple universal-apple-darwin
cd apps/codedon && pnpm build
pnpm tauri build --target universal-apple-darwin --bundles app,dmg --ci --config src-tauri/tauri.release.conf.json
```

The expected artefacts are `bundle/nsis/codedon_<version>_x64-setup.exe`,
`bundle/msi/codedon_<version>_x64_en-US.msi`, `bundle/dmg/codedon_<version>_universal.dmg` and (with
the updater key) `bundle/macos/codedon.app.tar.gz` + `.sig`, plus the NSIS/MSI `.sig` files.

## 3. Prove the artefacts

```pwsh
pwsh -NoProfile -File tools/verify-installer.ps1 -Installer <setup.exe> -ExpectedVersion <version>
pwsh -NoProfile -File tools/verify-upgrade.ps1 -PreviousInstaller <old-setup.exe> -Installer <new-setup.exe>
```

```bash
bash tools/verify-dmg.sh <codedon.dmg>
```

What each proves, and what it does not:

| proof | proves | does not prove |
| --- | --- | --- |
| `verify-installer.ps1` | install to `%LOCALAPPDATA%\codedon`, five sidecars present, ARP version, data outside the install tree, uninstall keeps data, `/DELETEAPPDATA` removes it | a signed installer (prints its own signature state) |
| `verify-upgrade.ps1` | an N→N+1 installer-over-installer upgrade completes and keeps data | the same over a live agent session (see `docs/installer.md` limits) |
| `verify-dmg.sh` | mount, stapled ticket, `codesign --verify --deep --strict`, `spctl`, universal slices and sidecar signatures | a real Gatekeeper first-download on a clean Mac |
| launch smoke (CI) | the installed app starts, connects and renders | a clean VM without a checkout (recorded gap) |

## 4. The publish order

1. Draft GitHub release.
2. Upload every versioned artefact (`*.exe`, `*.msi`, `*.dmg`, `*.app.tar.gz`, `.sig`, `SHA256SUMS`,
   SBOMs, licence bundle, symbols).
3. Attest build provenance (installers) and the SBOMs.
4. **The feed (`latest.json`) last.** A half-published release is then invisible.
5. The publish gate refuses a `stable` channel whose claims ledger says `signed: false`,
   `macos.notarized: false` or `updater: false`; a nightly/dev channel may publish unsigned and
   says so.

## 5. After publishing

- Install the published artifact on a clean Windows VM and a clean macOS VM (the parity gate's
  capture #6): first launch, register a workspace, open a file, start a terminal, run doctor.
- Record in the release notes: whether it is signed, notarized, stapled; the SmartScreen sentence
  ("signing does not remove the first-download warning; it removes 'unknown publisher' and lets
  reputation accumulate"); the fact that uninstalling keeps data unless the checkbox is used.
- `rollout` in the feed is the staged-rollout lever (`25` = a quarter of installs for an automatic
  check; a manual "check now" always sees it). `rollout: 0` and/or `min_supported_version` is the
  kill switch for a bad release; rolling back for affected users is a forward fix, because
  `allowDowngrades` is `false` at both the updater and the NSIS layers by design.

## 6. What is still unverified (state it in the release notes until discharged)

- No signed/notarized artifact has been produced in this repository yet: no certificate, no Apple
  account, no CI secret. The pipeline paths are written and self-tested; the signatures are not.
- No macOS build, DMG or notarization command was run on this host (Windows). Everything macOS is
  `[UNVERIFIED]` until the first `macos-15` run.
- A real end-to-end update (previous → published, relaunch, both signatures) needs a signed feed
  and credentials; it is the `G-B7-20` gate and runs on the first signed release.
- The installed-app clean-VM first run (`G-B7-12`) and the WebView2 floor are recorded as gaps in
  the B7 evidence document.
