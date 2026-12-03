# Real-webview automation and screen-reader evidence — `[NOT RUN]`

*Phase B8.10, 2026-12-03. This file records what was attempted, what is absent, and exactly what a
runner needs before the two missing pieces of the parity gate can be closed. It is a refusal with
evidence, not a claim.*

The parity captures in [`REPORT.md`](REPORT.md) and `docs/evidence/parity/` are the production web
bundle in **Chromium** — the WebView2 proxy — and the per-phase Playwright suites also run every
assertion in **WebKit** (the WKWebView proxy). A proxy is not the real webview, and a browser DOM is
not a screen reader. This page keeps the difference explicit.

## 1. Real-webview (WDIO / real Tauri window): `[NOT RUN]`

**Attempted on this Windows host:**

1. Probed for the real-webview automation stack:
   `tauri-driver` (cargo binary), `msedgedriver.exe` (WebView2 driver), `@wdio/cli` / `webdriverio`
   (npm packages). **All absent**:
   - `Get-Command tauri-driver` → not found; `~/.cargo/bin/tauri-driver` absent.
   - `Get-Command msedgedriver` → not found; no `msedgedriver.exe` under `Program Files` (any depth
     checked to 2).
   - `apps/codedon/node_modules/@wdio` and `apps/codedon/node_modules/webdriverio` do not exist; the
     `apps/codedon/package.json` has no WDIO dependency.
   - The WebView2 **runtime** is installed (`Microsoft Edge WebView2 Runtime 158.0.4370.45`), so the
     missing piece is the driver/automation layer, not the webview.
2. Probed whether the existing real Tauri build can be driven directly over WebView2's remote
   DevTools endpoint (an alternative to WDIO: `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9301`
   + `Playwright.connectOverCDP`). **The real app does not reach a window on a non-release-overlay
   build.** Launching the debug shell with a real engine binary:

   ```text
   apps/codedon/src-tauri/target/debug/codedon.exe
       --data-dir <temp> --engine-bin <repo>/target/debug/codedond.exe
   ```

   exits **code 2** before any window/webview exists, with:

   ```text
   codedon: the application failed to run: failed to initialize plugin `updater`:
     Error deserializing 'plugins.updater' within your Tauri configuration:
     invalid type: null, expected struct Config
   ```

   The engine itself started (its `engine.json`/`engine.log`/`runtime/<sha8>/codedond.exe` were
   written to the data dir); the failure is the shell's plugin initialisation. Root cause: the base
   `apps/codedon/src-tauri/tauri.conf.json` has no `plugins` section — `plugins.updater` only exists
   in `tauri.release.conf.json` (applied by the release pipeline). Any build without that overlay
   therefore deserialises `plugins.updater = null`, which `tauri-plugin-updater 2.14.1` refuses.
   **This is a product defect found while attempting the real-webview smoke** (it also explains why a
   plain `cargo build --features custom-protocol` shell cannot be launched; the release/installer
   path is unaffected because it merges the release overlay). It is recorded here rather than fixed
   inside the evidence phase because the fix is a packaging/config decision (see §3).

**Required before this can run (exact runner):**

- Build a shell whose merged config contains `plugins.updater` — either
  `pnpm tauri build --config src-tauri/tauri.release.conf.json` with signing credentials for
  `createUpdaterArtifacts`, or a checked-in dev overlay that supplies an empty
  `plugins.updater` (no feed) for unsigned development builds. Add a CI job that builds it.
- `cargo install tauri-driver --locked` (version pinned), and WebView2 `msedgedriver.exe` matching
  the runner's WebView2 version on `PATH`; `pnpm add -D @wdio/cli webdriverio @wdio/mocha-framework`
  with a `wdio.conf.ts` that points `tauri-driver`'s `--native-driver` at `msedgedriver`.
- macOS half: `macos-14`/`macos-15` runner, `tauri-driver` built there and `safaridriver --enable`
  (WKWebView automation). This host cannot run it.
- Then one real-app smoke: launch the built app, attach, assert `engine-state` is `Ready`, capture a
  real-window screenshot, and record it here — replacing this `[NOT RUN]`.

## 1b. Real Windows toast: `[OPERATOR]` (not photographed here)

**What is asserted instead of a real toast:** `e2e/terminal.spec.ts` proves the terminal dock calls
`notification_show` exactly once per deduped attention/exit raise in Chromium and WebKit. A browser
has no OS notification platform, so the call is real but the OS rendering is not.

**What now ships (2026-12-03):** `commands/app.rs` factors the notification call into
`show_notification<R: Runtime>(&AppHandle<R>, &NotificationRequest)`, and
`apps/codedon/src-tauri/tests/notifications.rs` (Windows, `#[ignore]`d) builds a **real Tauri app on
the `MockRuntime` with the production `tauri-plugin-notification`** and calls that same function
with a real `AppHandle`. It proves the shipped plugin wiring reaches the Windows notification
platform. It does **not** prove rendering: the plugin queues the toast on a background task and
returns `Ok` immediately.

**Exact runner (operator, desktop host with notifications enabled):**

```text
pwsh tools/verify-windows-toast.ps1
# or directly:
cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml \
  --test notifications -- --ignored --nocapture
```

The script prints `HKCU\Software\Microsoft\Windows\CurrentVersion\PushNotifications\ToastEnabled`
and runs the gate; a toast titled **codedon notification gate** is the visual confirmation.

**Why the visual check did not run on this host:** `ToastEnabled = 0` for the current user session
(notifications are off), so no toast can render regardless of the code path. That is a host setting,
not a product result; enabling it is the operator's decision, and the gate is recorded as
`[OPERATOR]` rather than passed. When the operator runs it on a host with `ToastEnabled = 1` and
Focus Assist off, this section should be updated with the observed timestamp and host, replacing
`[OPERATOR]` — not before.

## 2. Screen reader (NVDA / VoiceOver): `[NOT RUN]`

**What is asserted instead:** every parity capture is paired with a committed accessibility-tree
snapshot (`docs/evidence/parity/ide-<name>.aria.txt`), and the per-phase Playwright suites run
`@axe-core/playwright` at `wcag2a`/`wcag2aa` (and `wcag21a`/`wcag21aa` where the suite records it)
with zero violations on every surface. Keyboard journeys are asserted for the palette, quick open,
keymap recording, receipts, SCM hunks, terminal paste guard, tab menu, debug stepping and the
settings/doctor paths. The parity shell baseline is also axe-clean
(`e2e/parity.captures.spec.ts` → "the shell stays axe-clean at the parity baseline").

**Why the manual pass did not run on this host:**

- **NVDA is not installed** (`C:\Program Files\NVDA\nvda.exe` and the x86 path are both absent) and
  no screen-reader automation driver (e.g. Guidepup) is in the workspace.
- **VoiceOver requires macOS**, which this host is not.
- A manual pass cannot be faked from a headless browser: the browser has no speech output, and an
  axe pass is not a screen-reader pass (focus order, verbosity and announcement timing differ).

**Required before this can run (exact runner):**

1. Windows: a machine with NVDA (or a pinned Guidepup + NVDA setup) where a signed/unsigned built
   codedon — built with the `plugins.updater` overlay from §1 so it can start — is driven through:
   Home → Explorer → editor → palette → settings → keymap recorder → SCM hunk decision → terminal
   paste guard → Problems → Receipts → About/doctor. Record per-step announcements and any traps.
2. macOS: a Mac with VoiceOver enabled, the same journey with the universal app.
3. The results belong in this file (a table of step → spoken announcement → issue), not in a claim.

## 3. Honest limits that follow

- The parity gate's **artefact** half is closed (`REPORT.md`: 35/35 committed captures + aria
  snapshots, reproduced by `tools/parity.ps1`). The **real-webview**, **real screen-reader** and
  **real-toast** halves remain open and are listed as such in [`../PARITY.md`](../PARITY.md) and
  [`../PARITY-GAPS.md`](../PARITY-GAPS.md); the toast now has the exact operator runner in §1b.
- The shell start-up defect in §1 is a real B7 packaging gap: a development/unsigned shell build
  without the release overlay cannot start. It does not affect a build produced by the release
  pipeline, but it must be fixed before the dev/CI launch smoke can be trusted again.
- Playwright Chromium/WebKit remain **proxies**. The installed-proof path (NSIS/MSI) and the real
  launch smoke on a runner with the overlay are the closest real-webview evidence this repository
  can produce today.
