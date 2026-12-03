# Scaffold phase B8.10 evidence — the parity evidence harness

*Evidence record for B8.10 (`docs/PARITY-GAPS.md` §8/§9). Governing documents:
[`docs/PARITY-GAPS.md`](PARITY-GAPS.md) (the original parity audit and its B8 package rows),
[`docs/PARITY.md`](PARITY.md) (the no-cut gate), and the old product's 35 committed captures at
`../scraplibrary/docs/img/ide-*.png` (read-only reference; never written by this phase).*

**Claim status legend.** `[VERIFIED]` = a command produced it. `[MEASURED]` = a number from this
machine with its command. `[NOT RUN]` = the gate exists but was not executed here; the missing piece
is named. Nothing is described as measured that was not run.

**Delivery scope.** B8.10 closes the *artefact* half of the 35-surface no-cut gate: a capture and an
aria snapshot per old surface, the mapping to the asserting spec, the harness that gates both, the
Windows+macOS CI job, and the documentation that finally states the build's real status. It also
removes the build-phase chip from the product status bar and confirms the dead terminal component is
gone. It does **not** change a product surface: no widget, route or behaviour is new here.

---

## 1. What landed

| deliverable | location |
| --- | --- |
| 35-surface parity capture suite (one test per old capture; asserts the surface, writes the artefact) | `apps/codedon/e2e/parity.captures.spec.ts` (36 tests: 35 captures + 1 shell axe baseline) |
| 35 committed new captures (Chromium = WebView2 proxy) | `docs/evidence/parity/ide-<name>.png` |
| 35 committed accessibility-tree snapshots of the same moments | `docs/evidence/parity/ide-<name>.aria.txt` |
| old→new mapping: old file + size + sha256, new file, spec, assertions, notes | `docs/parity/old-captures.json` |
| the harness: runs the suite, verifies 35/35, writes the manifest + report, exits non-zero otherwise | `tools/parity.ps1` |
| machine-readable matrix (old name, new file, spec, sha256, bytes, aria, status) | `docs/parity/manifest.json` |
| human-readable 35/35 table + per-surface assertion list + honest limits | `docs/parity/REPORT.md` |
| `[NOT RUN]` record for real-webview WDIO and the real screen-reader pass (exact blockers + required runner) | `docs/parity/WEBVIEW-A11Y.md` |
| CI job running the harness on Windows **and** macOS and uploading the artefacts | `.github/workflows/ci.yml` job `parity` |
| refreshed current status + gate table | `docs/PARITY.md`, `docs/PARITY-GAPS.md`, `README.md` |
| status-bar build-phase chip removed | `apps/codedon/src/components/StatusBar.tsx` |

The old capture set is read **once**, at mapping time, and pinned by size+sha256 in
`old-captures.json`; neither the harness nor the suite reads `../scraplibrary` (CI has no old checkout).
The assertions per surface are listed in `docs/parity/REPORT.md` §"Behavioural assertions"; they live
in the per-phase specs and run in Chromium **and** WebKit, which is why B8.10 does not duplicate a
second capture set:

| surface group | asserting spec (both browser projects) |
| --- | --- |
| home, palette, quick open, settings ×3, menu (model) | `e2e/b6.spec.ts` |
| explorer, search, bulk rename | `e2e/b8.explorer-search.spec.ts` |
| split, tab menu, highlights, Problems | `e2e/b8.lsp-editor.spec.ts` |
| library, record | `e2e/library.spec.ts` |
| receipts ×3 | `e2e/receipts.spec.ts` |
| scm | `e2e/scm.spec.ts` |
| debug | `e2e/debug.spec.ts` |
| agents, agent queue | `e2e/agent.spec.ts`, `e2e/b8.8.agents.spec.ts` |
| tools, panel-output | `e2e/b5.spec.ts` |
| terminal ×8, panel-terminal | `e2e/terminal.spec.ts` |
| projects | `e2e/b8.projects.spec.ts` |
| menu (native half) | `apps/codedon/src-tauri/src/menu.rs` unit tests |

## 2. The 35/35 result `[VERIFIED]`

`pwsh -NoProfile -File tools/parity.ps1` ran the suite against the production Vite bundle and wrote
the matrix:

```text
  OK   agent-queue                       24370 B  ported
  ... (35 rows) ...
  OK   tools                             34736 B  ported

  captures: 35/35 ported
  wrote:    docs/parity/manifest.json
            docs/parity/REPORT.md

parity harness: PASS (35/35)
```

- capture suite: `pnpm exec playwright test e2e/parity.captures.spec.ts --project=chromium
  --workers=2` → **36 passed** (35 captures + axe baseline), exit 0;
- all 35 PNGs present and **> 2 KiB** (smallest 14,442 B; total 761,122 B at the recorded run);
- all 35 aria snapshots present and non-empty;
- manifest gate: `{"expected":35,"captured":35,"ported":35,"suite_ran":true,"suite_exit":0,"result":"PASS"}`;
- the harness exits non-zero if a capture is missing, ≤ 2 KiB, has no aria snapshot, the mapping is
  not exactly 35 unique rows, or the suite fails (also verified by temporarily exercising the
  missing/blank branches and restoring the files — the pass above is the restored state).

**Native-only surface.** `menu` is a Tauri *native* OS menu outside the webview, so Playwright cannot
photograph it. Its committed artefact is the in-app **menu model**: the Settings → Keys table, whose
labels and chords come from the same `codedon-config` table `apps/codedon/src-tauri/src/menu.rs`
builds the native menu from; the native half is asserted by the `menu.rs` unit tests. The reason is
repeated in `docs/parity/REPORT.md` and in the manifest row's `note`. No other surface is a model
substitute — the other 34 are real screenshots of the surface.

## 3. Missing / partial surfaces (kept honest)

B8.10 **did not** invent missing function to make the matrix look complete. The captures prove the
surfaces are reachable and asserted; the gaps that remain are recorded in `docs/PARITY-GAPS.md`:

- `home`: recent workspaces, checklist, stat chips, recent files and setup exist and are captured;
  the old **starter cards / intent→project Start flow / receipts strip** remain open (row 1).
- `menu`: the native menu is model-captured only (above); the real-window menu was never exercised
  (the real-webview run is `[NOT RUN]`).
- The repo-scraper phase, B1b `fmt_*`/`repo_*` MCP tools and the other per-phase no-cut ledgers are
  unchanged by this phase and remain listed.

## 4. Cleanup `[VERIFIED]`

- **Status-bar phase chip removed.** `StatusBar.tsx` no longer renders the `B6` build-phase chip; a
  grep of `apps/codedon/src` and `apps/codedon/e2e` finds no build-phase chip text. The status bar now
  carries only product state (connection, contract/version, transport, workspaces, gap, theme,
  keymap conflicts).
- **Dead terminal code gone.** `src/components/TerminalPanel.tsx` was deleted by B8.2; a repo-wide
  grep (excluding `target/`, `node_modules/`, `tools/fmt/vendor/`) finds **no** `TerminalPanel`
  reference in code — only historical research/audit documents, which are records and are left as
  history. The mounted terminal surface is `components/terminal/{TerminalDock,TerminalPane}.tsx`.
- **Stale/overstated docs corrected**: `PARITY.md` now carries the actual gate status (artefact gate
  PASS; real-webview/screen-reader `[NOT RUN]`; macOS hardware and signing open); `PARITY-GAPS.md`'s
  gate table and §6/§9 are annotated with the B8.10 outcome while the original audit body is kept as
  the audit trail; `README.md`'s status is replaced with the final foundation-1–10 + B1–B8 statement
  and the honest release limits, with the detailed phase log marked historical.

## 5. Real-webview and screen-reader: `[NOT RUN]`, not faked

Full detail and the required runner are in [`docs/parity/WEBVIEW-A11Y.md`](parity/WEBVIEW-A11Y.md).
Summary of what was attempted and found on this host:

- `tauri-driver`, `msedgedriver.exe`, `@wdio/cli`/`webdriverio` and NVDA are **absent**; the WebView2
  runtime (158.0.4370.45) is present.
- A CDP-attach alternative was probed against the real debug shell; the shell exits **code 2** before
  a window with
  `failed to initialize plugin 'updater': Error deserializing 'plugins.updater' … invalid type: null,
  expected struct Config` — because `plugins.updater` only exists in `tauri.release.conf.json`. This
  is a **real B7 defect** for unsigned/dev builds discovered by this attempt; the release/installer
  path merges the overlay and is unaffected, but the dev/CI launch smoke needs a dev overlay (or a
  release-overlay build with credentials). Recorded, not silently fixed.
- Real screen-reader passes need NVDA (Windows runner) and VoiceOver (macOS); neither is possible
  here. What *is* committed instead: the 35 aria snapshots and the axe/keyboard assertions.

## 6. Gates run `[VERIFIED]`

On this Windows host, Rust 1.99.0, after the final edits:

| gate | command | result |
| --- | --- | --- |
| rust format | `cargo fmt --all --check` | pass |
| rust clippy | `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| rust tests | `cargo test --workspace --locked` | pass (every suite green; exit 0) |
| rust licences/advisories/sources | `cargo-deny check` | pass (`advisories ok, bans ok, licenses ok, sources ok`) |
| DAG | `python tools/check_dag.py` (+ `--self-test`) | pass (18 workspace crates; 20 self-test checks) |
| third-party table | `python tools/gen_third_party.py --check` | pass |
| licence gate bites | `pwsh tools/check-licence-gate.ps1` | pass (AGPL fixture rejected, exit 4) |
| web format | `pnpm fmt:check` | pass |
| web lint | `pnpm lint` | pass |
| web types | `pnpm typecheck` | pass |
| web unit tests | `pnpm test` | pass (36 files, 386 tests) |
| browser-mode tests | `pnpm test:browser` | pass (Chromium + WebKit, 18 tests) |
| Playwright (both proxies, full suite) | `pnpm exec playwright test --workers=2` | pass (**243 passed, 57 skipped, 0 failed**, exit 0) |
| web build | `pnpm build` | pass |
| npm licences | `pnpm licenses:check` | pass (79 shipped / 285 total packages) |
| THIRD_PARTY-WEB drift | `pnpm third-party:web:check` | pass |
| bindings drift | `pnpm bindings:check` | run **after** the commit (the script's `git status` gate requires a clean generated tree; see the repository rule) |
| **parity harness** | `pwsh tools/parity.ps1` | **pass 35/35** (suite exit 0) |

One DAP engine test flaked once while the Playwright suite was running concurrently (a `stopped`-state
poll timed out under CPU contention); it passed alone and in the clean full-workspace rerun above.
That is recorded rather than hidden.

## 7. Honest limits of this phase

- The captures are the **production web bundle in Chromium**, not the real WebView2 window; the
  per-phase assertions also run in WebKit, not WKWebView. The real-webview and screen-reader halves
  are `[NOT RUN]` with exact blockers (§5).
- The harness gates **presence + non-blankness + aria + suite exit**, not pixel equality with the old
  desktop captures (the old app was GPUI; the rebuild is a Tauri web UI — compare function, not
  pixels). Screenshot bytes are not stable across OSes, so the committed hashes are this host's and
  CI regenerates its own set as an upload.
- The 35 captures prove reachability with the typed bridge's fixtures; live-engine behaviour on a
  user machine is covered by the engine contract/integration tests and the launch smoke, not by the
  captures.
- The dev-build start-up defect in §5 is open (B7b): it blocks any real-window automation and any
  unsigned dev launch until a dev config overlay exists.
