# Step 6 + 7 stack research — Tauri shell, web UI, CodeMirror 6

*Research record. Written 2026-12-02. Scope: the component stack for **scaffold step 6** (the
`apps/codedon` Tauri shell: generated bindings, engine client, command layer, CSP, menu model) and
**scaffold step 7** (`codedon-document` + CodeMirror 6 integration: position mapping, save/conflict,
large-file tiers, IME, bidi, screen-reader editing). Requirements are
[`../rebuild-ui-foundation.md`](../rebuild-ui-foundation.md) (the shell decision, its gates §8 and
falsifiers §8.3), [`../rebuild-core-architecture.md`](../rebuild-core-architecture.md) §2 (process
model and the two-hop IPC), §4 (editor/text seam), §9 (platform services, signing, updates), §12
(dependency and licence policy), §14 steps 6–7, §15 (risks), and the step-5 research record's
contract/bindings notes ([`step-5-core-fs-stack.md`](step-5-core-fs-stack.md) §11.6).

**This document changes no application code.** It is a decision input: recommendations, exact
versions and features, measured numbers, risks with falsifiers, and a numbered list of proposed
edits to the governing documents (§16, proposed — **not applied**). Step 6 does not exist in the
working tree yet (`apps/` is absent; `crates/` holds model/api/core/engine/storage), so every stack
choice below is still cheap.

It continues the finding numbering of [`step-3-engine-stack.md`](step-3-engine-stack.md) (E1–E15),
[`step-4-storage-stack.md`](step-4-storage-stack.md) (E16–E25) and
[`step-5-core-fs-stack.md`](step-5-core-fs-stack.md) (E26–E39): this record's findings are **E40–E56**.

Evidence tags are the architecture document's own:

`[VERIFIED]` = checked against published metadata, a release note or a source file, and the check is named;
`[MEASURED]` = a number produced on this machine, quoted with the command and the inputs;
`[PAIR]` = read from a first- or third-party source document, cited;
`[INFERENCE]` = engineering judgement from the evidence above, not observed;
`[PLANNED]` = decided but not yet true of any code;
`[UNVERIFIED]` = assumed and **must be discharged** at the named step.

**Reference convention.** An unqualified `§n.m` means `docs/rebuild-core-architecture.md`; "the UI
decision" means `docs/rebuild-ui-foundation.md`; "this §n.m" means this document. A version in
backticks with `=` is an exact pin proposed for the workspace.

---

## 0. The stack in one page

Versions verified **2026-12-02** against the crates.io API, the npm registry and the release pages
cited in §17 unless marked *measured*.

| layer | chosen | version (2026-12-02) | licence | why in one line |
| --- | --- | --- | --- | --- |
| shell SDK | **`tauri` + `tauri-build` + `tauri-cli`** | `=2.13.0` / `=2.8.0` / `=2.13.0` | MIT OR Apache-2.0 | the current stable line (2.13.0 shipped 2026-11-28), and 2.13 adds the two things step 6 needs: `tauri::command_metadata!` for binding drift checks and `tauri_build::AppManifest::commands` for a *machine-enforced* command allowlist |
| JS API | **`@tauri-apps/api`** (core only) | `2.13.0` | MIT OR Apache-2.0 | `invoke`, `Channel`, `listen`; **no `@tauri-apps/plugin-*` packages at all** (the webview gets no plugin API — §3.5) |
| webview runtimes | **WebView2 Evergreen** (Windows 11) / **WKWebView** (macOS 15+) | OS components | not redistributed | platform components, not shipped code; OS floors chosen so both engines are ≥ Chromium 124 / WebKit 17.4-equivalent |
| view framework | **React** + **react-dom** | `=19.3.1` | MIT | chosen for React Aria's APG-complete widgets and the agent/hiring corpus, *despite* measuring 3.9× Svelte's bundle (§4) |
| accessible widget primitives | **`react-aria-components`** (+ `@react-aria/*` transitively) | `=1.22.1` | Apache-2.0 | Adobe's APG implementation: Tree, Menu, Dialog, Tabs, Toolbar, Table, ComboBox, Virtualizer — the exact surfaces gates R8–R11 name |
| list/tree virtualization | **`@tanstack/react-virtual`** | `=3.14.31` | MIT | headless, keyboard/AT-neutral virtualization; the tree and chat log own their DOM semantics |
| build | **`vite`** (Rolldown) | `=8.4.1` | MIT | Vite 8 (2026-03-12) replaced esbuild+Rollup with one Rust bundler; 10–30× builds; plugin-compatible |
| language/type check | **`typescript`** | `=6.0.3` *(not 7.0.2)* | Apache-2.0 | TS 7.0 GA (2026-07-08) has **no compiler API**; `typescript-eslint` 8.74 peers `<6.1`, so 6.0.3 is the only line every tool that embeds the compiler can consume today (§5.2) |
| package manager | **`pnpm`** | `=12.25.1` | MIT | already the repo's tool; 12's `minimumReleaseAge` supply-chain delay is kept on (§5.3) |
| Node | **26.x LTS ("Lithium")** | `26.14.0` | — | Vite 8 needs ≥22.12; WebdriverIO 10 needs ≥26.12.1 for Node 26; Node 26 is Active LTS (2026-10-28) |
| unit/component tests | **`vitest`** + **`jsdom`** + **`@testing-library/react`** | `=5.1.2` / `=31.0.1` / `=16.3.3` | MIT | Vitest 5 is Vite-8 compatible; the framework-free view-models get most of the tests (§10.7) |
| browser-level tests | **`@playwright/test`** + **`@axe-core/playwright`** | `=1.65.2` / `=4.14.1` | Apache-2.0 / **MPL-2.0 (dev-only exception)** | `toMatchAriaSnapshot()` + axe scans; axe never ships (the §12.1b written exception) |
| real-app tests | **`webdriverio` 10.2.0 + `@wdio/tauri-service` 1.5.1 + `tauri-plugin-wdio*` 1.5.1** | as listed | MIT | embedded WebDriver inside the app is the **only** way to automate a Tauri app on macOS; test-only Cargo feature (§8.4) |
| editor | **CodeMirror 6** (`@codemirror/state` `=6.7.6`, `@codemirror/view` `=6.44.2`, commands/search/language/autocomplete/lint/merge, `@codemirror/lang-*`, `@codemirror/language-data`, `@lezer/*`) | as listed | MIT | bidi (`bidiSpans`), screen-reader support, native multi-cursor, viewport virtualization, CSP nonce facet — §6 |
| terminal renderer (pinned now, built at step 9) | **`@xterm/xterm`** + addons webgl/fit/search/web-links/unicode11/serialize (+ `@xterm/headless` for tests) | `=6.0.0` + addons below | MIT | 6.0 (2025-12-22) is the current major: synchronized output, ESM, OSC52, `screenReaderMode` "NVDA on Windows and VoiceOver on macOS" — §7 |
| Rust→TS bindings | **`ts-rs`** 12.0.1 + `tauri::command_metadata!` + contract goldens | `=12.0.1` | MIT | types generated from `codedon-api`, signatures checked against the Tauri macro's own metadata, drift fails CI (§10.3) |
| updater | **`tauri-plugin-updater`** (minisign) + platform-signature check in `codedon-platform` | `=2.14.1` | MIT OR Apache-2.0 | minisign manifest signature *and* WinVerifyTrust/`SecStaticCodeCheckValidity` on the artifact (§9.4) |
| bundling | Tauri bundler: **NSIS per-user primary**, MSI (WiX v3) optional, universal **DMG** + zip | tauri-bundler 2.11.0 (via CLI 2.13.0) | MIT | NSIS is the shape the updater installs natively; MSI stays the enterprise secondary (§9) |

**Seven findings that change decisions rather than confirm them** (the detail is in the section named):

1. **Tauri is 2.13.0, not 2.12.x** `[VERIFIED crates.io 2026-12-02: `max_stable_version=2.13.0`, published 2026-11-28]`.
   The UI decision pinned "2.12.x" when 2.12.5 was current; 2.13.0's MSRV is **1.92** (fine: the
   repo declares 1.98 and pins 1.99.0), and it ships `tauri::command_metadata!`
   `[VERIFIED docs.rs tauri 2.13.0]` and `tauri_build::AppManifest::commands` (auto-generates
   `allow-<command>`/`deny-<command>` permissions) `[VERIFIED docs.rs tauri-build 2.8.0]` — the two
   mechanisms that turn "closed command allowlist" from a review rule into a build failure. (§3, E41/E50)
2. **`Channel<Vec<u8>>` is a JSON array of numbers; only `Channel<InvokeResponseBody>` +
   `InvokeResponseBody::Raw` reaches JavaScript as an `ArrayBuffer`** `[VERIFIED docs.rs tauri 2.13.0
   `ipc::Channel`, "Raw payloads"]`. A reproducible third-party harness measured the JSON path at
   **938 ms and ~2,450 MiB page RSS for 50 MiB versus 115 ms via raw `Response`**
   `[PAIR michalwolinski/tauri-vs-electron-ipc-memory, `runs/ipc-channel-raw.jsonl`]`. Step 6 must
   design every streaming command around the raw path or the terminal step inherits an 8×+ defect. (§3.4, E42)
3. **A Tauri `Channel` lets `invoke()` resolve before its chunks arrive**: in 9 of 9 measured calls
   `invoke()` resolved with **0 chunks received**, and waiting for the stream took 948 ms
   `[PAIR same harness, `runs/ipc-channel-resolve.jsonl`]`. Any stream protocol needs an explicit
   end-of-stream signal (channel drop event or a typed sentinel), never "the promise resolved". (§3.4, E42)
4. **TypeScript's `latest` is 7.0.2 and it cannot be used.** TS 7.0 GA (2026-07-08) is the native-Go
   compiler and `require('typescript')` exposes only `{version, versionMajorMinor}`; the classic
   compiler API returns in **7.1**. `typescript-eslint` 8.74.0 peers `typescript >=4.8.4 <6.1.0`
   `[VERIFIED npm registry 2026-12-02]`, so type-aware linting, `tsc --noEmit` tooling and every
   TS-API consumer require **6.0.3**. Pin 6.0.3 now, stage 7.1 as a budgeted migration. (§5.2, E45)
5. **The view framework is React 19.3.1, not Svelte 5, and the reason is not performance.**
   Measured in this pass, the same 50-row app production-bundles to **17.79 KiB gzip (Svelte 5.59.2),
   14.13 KiB (Solid 2.0.4) and 68.64 KiB (React 19.3.1)** `[MEASURED §13]`. React costs 51 KiB gzip
   more and is still chosen: `react-aria-components` 1.22.1 (Apache-2.0) supplies APG-complete Tree,
   Menu, Dialog, Tabs, Toolbar and Virtualizer — the widgets where an agent-written codebase most
   easily ships accessibility bugs — and React has the largest agent/hiring corpus. Svelte 5 is the
   documented fallback, with the trigger in §4.5. (§4, E43)
6. **macOS real-app automation is no longer impossible.** The Tauri docs now recommend
   `@wdio/tauri-service`, which "works on Windows, Linux, and macOS" by running an **embedded
   WebDriver server inside the app** (optional `tauri-plugin-wdio-webdriver`), with
   `tauri-plugin-wdio` adding IPC mocking and log capture `[PAIR v2.tauri.app/develop/tests/webdriver]`.
   That server is a local control surface: it must be behind a **test-only Cargo feature excluded from
   release builds** (§8.4, §11). It converts the repo's top risk (R1: "macOS never actually run") from
   "manual only" to a CI job on `macos-15`/`macos-26`. (§8.4, E49)
7. **The CSP cannot be "strict" by copying an example.** Tauri hashes bundled scripts and nonces
   bundled styles at compile time `[PAIR v2.tauri.app/security/csp]`; once a hash is present in
   `style-src`, browsers ignore `'unsafe-inline'` (CSP3), so CodeMirror's runtime `<style>` injections
   break in packaged builds unless they carry the **same nonce** — `EditorView.cspNonce` exists for
   exactly this `[VERIFIED codemirror.net/docs/ref: `static cspNonce: Facet<string,string>`]`, and real
   Tauri+CodeMirror apps ship that fix `[PAIR zync-sh/zync commit 1bdd4a6, "apply release style nonce"]`.
   Separately, a Tauri security advisory notes its nonce hardening gives **zero protection** when
   `script-src` contains `data:` or `blob:` (scheme sources survive a nonce), so those must be absent
   from `script-src` `[PAIR GHSA-757J-XRG3-9G6P]`. (§5.6, E47)

**The three decisions a reader may disagree with, stated plainly:** (a) React over the measured-smaller
Svelte; (b) TypeScript 6.0.3 instead of 7.0.2 for perhaps 12 months; (c) `@wdio/tauri-service`'s
in-app WebDriver accepted as a *test-only* dependency in the shipped source tree. Each has a named
falsifier (§4.5, §5.2, §14) and none is load-bearing on a boundary in §2/§4 of the architecture.

---

## 1. Method

1. Read the requirements and boundaries first: [`../rebuild-ui-foundation.md`](../rebuild-ui-foundation.md)
   §1–§5 (gates G1–G3, requirements R1–R22), §8 (prototype gates G-1…G-12, falsifiers F1–F6), §9
   (risks, including webview divergence and the security surface);
   [`../rebuild-core-architecture.md`](../rebuild-core-architecture.md) §2.1–§2.7 (two-hop IPC, single
   instance, restart semantics), §4.1–§4.3 (E1–E7: no Rust text engine, buffer identity, position
   mapping, large-file tiers, LSP in the engine, generated bindings), §5.4 (terminal UI surface), §9.1–§9.7
   (platform services, signing, notarization, updates, crash reporting), §10 (V1–V8 verification),
   §12 (dependency/licence policy), §14 steps 6–7, §15 risks R1/R2/R2b/R2c/R3/R6/R13;
   [`../research/step-5-core-fs-stack.md`](step-5-core-fs-stack.md) §11.6 (the schema_revision-3
   contract gap step 6 generates from) and §17 (what the previous step changed).
2. Read the repository itself, not a summary: `Cargo.toml` (resolver 3, `rust-version = 1.98`,
   pinned workspace dependencies), `rust-toolchain.toml` (1.99.0), `deny.toml`, `contract/v1`,
   `crates/{model,api,core,engine,storage}`, `tools/check_dag.py`, `.github/workflows`,
   `THIRD_PARTY.md`, `docs/DECISIONS.md`. Confirmed: **no `apps/` directory, no `package.json`, no
   npm lockfile** — step 6 is greenfield and no version here is constrained by existing code.
3. Queried live registries on 2026-12-02, every version in §2 is a transcript:
   crates.io `/api/v1/crates/<name>` (max stable, max, publish date, SPDX, MSRV, edition) and
   `/api/v1/crates/<name>/<version>/dependencies`; the npm registry `/latest`, `/-/package/<name>/dist-tags`
   and `/-/v1/search` for publish dates; `nodejs.org/dist/index.json` for LTS lines; `unpkg` for
   package entry points and `.d.ts` text (xterm options, plugin API); `docs.rs` for the Rust API
   surface that decides a design (`tauri::ipc::Channel`, `tauri::ipc::Response`,
   `tauri::command_metadata`, `tauri_build::AppManifest`, `ts-rs`).
4. Read the primary docs where behaviour decides: Tauri 2.13.0 / 2.13.0 CLI release notes,
   CSP/capabilities/permissions/WebDriver/Windows-installer/macOS-signing/updater guides,
   Tauri 3 migration guide; CodeMirror reference (`cspNonce`, `bidiSpans`, `announce`, `merge`,
   `scanLimit`, `unifiedMergeView`); xterm 6.0.0 release notes and `xterm.d.ts`; Playwright
   accessibility/snapshot docs; Vite 8, React 19.3, Svelte compiler-warnings, Solid 2.0, TypeScript 7
   announcements; upstream issues/PRs where a real project solved a Tauri+CodeMirror CSP problem.
5. **Measured things rather than estimating them.** Two probes on this host (Windows 11 26200,
   i9-12900KF, 24 logical cores, Node 26.13.0, pnpm 12.9.1, Vite 8.4.1/Rolldown 1.3.4):
   (a) the same tiny app in Svelte 5.59.2, Solid 2.0.4 and React 19.3.1, production-built and
   gzip-measured; (b) a CodeMirror-6 + xterm-6 bundle with the extensions step 7/9 will actually use.
   Commands and caveats in §13. This session's shell has **no Rust toolchain on PATH**, so no Tauri
   IPC number was produced locally; §3.4 cites the reproducible third-party macOS harness instead and
   §11 makes the local measurement a step-6 gate.
6. Every important claim is stated in a form a later step can fail. Where this pass could not
   verify something (an API signature, a WKWebView behaviour, a CI runner image), it is labelled
   `[UNVERIFIED]` **and names the step that must discharge it** (§18).

**What this pass does not do.** It does not build the app, does not benchmark CodeMirror on a
50k-line file in a real webview (that is step 7's gate G-1/G-2), does not test a screen reader, does
not sign or notarize anything, and does not measure Windows WebView2 IPC. It fixes versions and
designs the harnesses those gates need.

---

## 2. Version table (registries fetched 2026-12-02)

### 2.1 Chosen

**Rust shell crates** (`apps/codedon/src-tauri/Cargo.toml`):

| crate | version (pin) | licence | note |
| --- | --- | --- | --- |
| `tauri` | `=2.13.0` | MIT OR Apache-2.0 | features: `wry`, `devtools` (debug only), `tray-icon` (tray), `common-controls-v6` (Windows), `macos-private-api` **off** |
| `tauri-build` | `=2.8.0` | MIT OR Apache-2.0 | build.rs: `AppManifest`, capabilities, `removeUnusedCommands` |
| `tauri-cli` (as `@tauri-apps/cli`) | `=2.13.0` | MIT OR Apache-2.0 | dev/build/bundle/`signer generate` |
| `tauri-plugin-single-instance` | `=2.5.5` | MIT OR Apache-2.0 | **registered first** (§3.5) |
| `tauri-plugin-updater` | `=2.14.1` | MIT OR Apache-2.0 | minisign + platform signature (§9.4); needs Rust ≥1.94 |
| `tauri-plugin-window-state` | `=2.5.1` | MIT OR Apache-2.0 | restore size/position; Rust API only |
| `tauri-plugin-dialog` | `=2.9.0` | MIT OR Apache-2.0 | `IFileDialog`/`NSOpenPanel` from Rust only |
| `tauri-plugin-notification` | `=2.8.1` | MIT OR Apache-2.0 | WinRT toast / `UNUserNotificationCenter` |
| `tauri-plugin-clipboard-manager` | `=2.5.0` | MIT OR Apache-2.0 | text/HTML/files; files via `windows`/`objc2` in our code |
| `tauri-plugin-deep-link` | `=2.6.3` | MIT OR Apache-2.0 | `codedon://`, `CFBundleURLTypes`/`HKCU` registration |
| `tauri-plugin-opener` | `=2.7.3` | MIT OR Apache-2.0 | `explorer /select,` / `open -R` (reveal only) |
| `tauri-plugin-autostart` | `=2.7.0` | MIT OR Apache-2.0 | off by default |
| `ts-rs` | `=12.0.1` | MIT | bindings from `codedon-api` (workspace dep, used by api + shell) |
| `tauri-plugin-wdio-webdriver`, `tauri-plugin-wdio` | `=1.5.1` each | MIT / MIT OR Apache-2.0 | **test-only feature `test-webdriver`, never in release** (§8.4) |

**Web packages** (`apps/codedon/package.json`):

| package | version (pin) | licence | role |
| --- | --- | --- | --- |
| `@tauri-apps/api` | `=2.13.0` | MIT OR Apache-2.0 | `invoke`, `Channel`, `listen` — the only Tauri npm package in the webview |
| `react`, `react-dom` | `=19.3.1` | MIT | view framework (§4) |
| `react-aria-components` | `=1.22.1` | Apache-2.0 | APG widgets + `Virtualizer` |
| `@tanstack/react-virtual` | `=3.14.31` | MIT | headless virtualization |
| `@codemirror/state` | `=6.7.6` | MIT | editor state, transactions, `Compartment` |
| `@codemirror/view` | `=6.44.2` | MIT | DOM view, `bidiSpans`, `cspNonce`, `announce` |
| `@codemirror/commands` | `=6.11.2` | MIT | history, default keymap, multi-cursor commands |
| `@codemirror/search` | `=6.7.3` | MIT | search panel/keymap, selection matches |
| `@codemirror/language` | `=6.13.1` | MIT | Lezer integration, folding, brackets, indentation |
| `@codemirror/autocomplete` | `=6.20.4` | MIT | completion UI, wired to engine LSP results |
| `@codemirror/lint` | `=6.9.8` | MIT | diagnostics gutter/panel from engine LSP |
| `@codemirror/merge` | `=6.13.0` | MIT | `MergeView`, `unifiedMergeView` (§6.7) |
| `@codemirror/language-data` | `=6.5.2` | MIT | lazy per-language loaders (~120 languages incl. legacy modes) |
| `@codemirror/legacy-modes` | `=6.5.5` | MIT | StreamLanguage fallback for languages without a Lezer grammar |
| `@codemirror/lang-*` (javascript, python, rust, json, markdown, html, css, cpp, java, go, sql, xml, php, yaml…) | per package, exact | MIT | the Tier-1 grammar set; versions recorded in `THIRD_PARTY-WEB.md` at step 6 |
| `@lezer/common`, `@lezer/highlight`, `@lezer/lr` | `1.5.7`, `1.2.5`, `1.4.13` | MIT | transitive but pinned |
| `@xterm/xterm` | `=6.0.0` | MIT | terminal renderer (wired at step 9; pinned now so step 6's IPC shape is right) |
| `@xterm/addon-webgl` | `=0.19.0` | MIT | GPU renderer (published with 6.0.0) |
| `@xterm/addon-fit` | `=0.11.0` | MIT | resize |
| `@xterm/addon-search` | `=0.16.0` | MIT | in-terminal search |
| `@xterm/addon-web-links` | `=0.12.0` | MIT | link detection (URL opening stays a shell command) |
| `@xterm/addon-unicode11` | `=0.9.0` | MIT | grapheme/width tables |
| `@xterm/addon-serialize` | `=0.14.0` | MIT | snapshot for tests and scrollback export |
| `@xterm/headless` | `=6.0.0` | MIT | **tests only**: feed bytes, assert the grid without a browser |
| `vite` | `=8.4.1` | MIT | build (§5.1) |
| `typescript` | `=6.0.3` | Apache-2.0 | type check + editor language service (§5.2) |
| `vitest` | `=5.1.2` | MIT | view-model/component tests |
| `jsdom` | `=31.0.1` | MIT | Vitest DOM environment |
| `@testing-library/react` | `=16.3.3` | MIT | component tests |
| `@testing-library/jest-dom` | `=8.0.0` | MIT | matchers |
| `@playwright/test` | `=1.65.2` | Apache-2.0 | browser-level suite (§8) |
| `@axe-core/playwright` (and `axe-core` via it) | `=4.14.1` | **MPL-2.0 dev-only** | the §12.1b written exception, re-confirmed here |
| `webdriverio`, `@wdio/cli`, `@wdio/globals` | `=10.2.0` | MIT | real-app suite |
| `@wdio/tauri-service` | `=1.5.1` | MIT | embedded-WebDriver provider incl. macOS |
| `eslint` | `=10.16.0` | MIT | lint |
| `typescript-eslint` | `=8.74.0` | MIT | typed lint; peer forces TS <6.1 (§5.2) |
| `prettier` | `=3.10.1` | MIT | format |
| `pnpm` (packageManager) | `=12.25.1` | MIT | package manager; installed binary on this host is 12.9.1 |

**Toolchain:** Node `26.14.0` LTS (Lithium) pinned with `engines` + `packageManager` + a Volta/nvm
pin; Rust workspace MSRV stays `1.98` with toolchain `1.99.0` (Tauri 2.13 needs 1.92, the updater
plugin 1.94 — both satisfied). Windows 11 23H2+ / macOS 15+ are the OS floors (§3.2).

### 2.2 Evaluated and rejected, or explicitly deferred

| candidate | version on 2026-12-02 | licence | status | why |
| --- | --- | --- | --- | --- |
| Tauri 3.0 line | `3.0.0-alpha.6` (2026-11-06) | MIT OR Apache-2.0 | **not adopted** | alpha; v3 changes the webview-runtime model (no more `wry` Cargo feature), needs Rust 1.95, and community plugins must update first `[PAIR v3.tauri.app/start/migrate/from-tauri-2]`. Scheduled migration, not a starting point (UI decision §7 already says this; §3.8 keeps it). |
| `tauri-specta` / `specta` | `2.0.0-rc.29` / `2.0.0-rc.28` (stable: 1.0.2 from 2023) | MIT | rejected | specta 2 is still RC after ~2 years; tauri-specta's stable line targets specta 1 and predates Tauri 2. We get types from ts-rs 12 and command names/args from `tauri::command_metadata!` without an RC dependency. Revisit if 2.0 ships. |
| `typeshare` / `typeshare-cli` | `1.0.5` / `1.13.4` | MIT OR Apache-2.0 | rejected | a separate CLI pass over annotations plus a generated-file layout; ts-rs derives *in* `codedon-api` and its export runs under `cargo test`, so the drift check is one command. |
| `typescript` 7.0.2 | 7.0.2 (2026-07-08) | Apache-2.0 | **deferred** | no programmatic compiler API until 7.1; breaks `typescript-eslint`, ts-api consumers and most editors (§5.2). |
| `typescript` 5.9.3 | 5.9.3 | Apache-2.0 | rejected | 6.0 is the JS-codebase release whose defaults 7.0 inherits; starting on 5.9 buys one extra migration. |
| Vite 7 (`previous` tag: 6.4.6 here) | 7.x | MIT | rejected | Vite 8's Rolldown is the forward path and the ecosystem (Svelte/React/Solid plugins queried) already supports 8; staying on 7 means a bundler migration inside the product's first year. |
| Svelte | `5.59.2` (2026-11-25) | MIT | **documented fallback** | 17.79 KiB gzip measured vs React's 68.64, compiler a11y warnings, MIT, mature; loses on APG widget primitives and agent corpus (§4.5). |
| Solid | `2.0.4` (2026-11-25) | MIT | rejected | fastest/smallest (14.13 KiB gzip) but Solid 2.0 is months old and the ecosystem just reset: `vite-plugin-solid` (1.x) still peers `solid-js ^1.7.2`; the 2.0 path is a **new** `@solidjs/vite-plugin` 3.0.1 shipped 2026-11-17 plus a split `@solidjs/web` package, and `@solidjs/start` 2.2.4 still peers `solid-js ^1.9.15`. A 5-year product does not take a fresh major in its shell. |
| Vue | `3.5.46` | MIT | rejected | no Vite 8 problem; loses on APG primitives (Vue does not have React Aria's coverage) and adds a third language idiom to an agent-built repo for no product gain. |
| Monaco | `0.58.0` | MIT | rejected (documented fallback for diff) | ~5× the editor bundle, worker/AMD loading complexity in a webview, and its screen-reader support is explicitly **paged text** (`accessibilitySupport`), not CM6's contenteditable + ARIA; CM6 `bidiSpans` is a first-class API. (UI decision §4 already prefixes this; kept.) |
| `@codemirror/lsp-client` | `6.3.1` | MIT | rejected | an LSP client in the webview duplicates the engine's client, puts the fs/edit-safety boundary on the wrong side (§4.1 E5), and would need the engine token or a proxy anyway. Useful only as a reference for CM6↔LSP shapes. |
| `libghostty-vt` / `ghostty-vt` | `0.2.2` / `0.9.0+ghostty-vt.1.0.1` (2026-09/11) | MIT OR Apache-2.0 / Apache-2.0 | rejected for step 9, recorded | a VT engine (parser + grid), with a browser WASM build <1 MiB; it is not a renderer, selection model, IME host, scrollbar or accessibility layer — xterm.js's actual value. Kept as the named alternative if xterm.js fails its a11y/latency gates. |
| `@xterm/xterm` 5.x / legacy `xterm` | `5.3.0` (`xterm`, deprecated name) | MIT | rejected | 6.0.0 is current and the `@xterm/*` scope is the maintained one; starting on the old name is a migration deferred for no reason. |
| `tauri-plugin-fs`, `-shell`, `-http`, `-log` | 2.8.0 / 2.6.0 / 2.10.0 / 2.10.2 | MIT OR Apache-2.0 | **rejected from the tree** | each would give the webview an OS capability the architecture forbids (§9.1, §9.4). fs/shell are not installed at all; logging is Rust `tracing`, not a JS log API. |
| Tauri isolation pattern | — (built into 2.13) | MIT OR Apache-2.0 | deferred | it intercepts *all* IPC through a sandboxed iframe and encrypts messages via SubtleCrypto `[PAIR v2.tauri.app/concept/inter-process-communication/isolation]`; that is real defense-in-depth but unmeasured against the raw-binary terminal channel. Re-open only if a webview-injection threat materialises and a spike shows no throughput regression (§3.3). |
| Electron | `45.x` (45.2.3 in the cited harness) | MIT | escape hatch, not chosen | same UI, one Chromium, ~+27 MiB idle and a much larger security surface per the cited harness (Tauri 59.5 MiB vs Electron 86.0 MiB all-process idle); kept as the first escape hatch if WebView2↔WKWebView divergence becomes structural (UI decision F6). |
| `axe-core` in a **shipped** bundle | 4.14.1 | MPL-2.0 | forbidden | MPL is tolerated only for unmodified **dev** dependencies; a release scan asserts axe is absent from the installer payload (§12.3). |

### 2.3 What is *not* a version question

- **Which webview the app runs on.** WebView2 and WKWebView are OS-supplied. Pinning them is not
  possible on macOS and is a distribution decision on Windows (`webviewInstallMode`); §3.2 fixes the
  supported OS floors and the parity matrix instead.
- **Whether the webview holds the engine token.** No (architecture P2). No package version changes it.
- **Whether CodeMirror owns text layout.** No (E1). The Rust side owns only position mapping,
  encoding, save/conflict and three-way merge inputs.
- **The view framework choice is reversible.** It is confined to `apps/codedon/src/components/**`;
  `src/lib/**` is framework-free by rule and by lint (§10.1). That is the insurance that makes
  §4 a five-year bet rather than a lock-in.

---

## 3. The Tauri shell (step 6)

### 3.1 Decision: pin Tauri 2.13.0

`tauri =2.13.0`, `tauri-build =2.8.0`, `tauri-cli`/`@tauri-apps/cli` `=2.13.0`, `@tauri-apps/api =2.13.0`.
The 2.13.0 release is 2026-11-28; it raised MSRV to **1.92**, moved the app URL to `tauri://localhost/`
(trailing slash, matching Windows' `http://tauri.localhost/`), and — the two reasons it is chosen over
staying on 2.12.5 — added:

- **`tauri::command_metadata!`** / `tauri::ipc::CommandMetadata`: compile-time introspection of a
  command's name, docs and argument names `[VERIFIED docs.rs tauri 2.13.0, macro example:
  `assert_eq!(metadata.name, "greet")`]`. That is the hook for the bindings drift gate (§10.3): the
  generated TS command registry can be checked against the macro's own metadata in a Rust test,
  instead of against a hand-maintained list.
- **`tauri_build::AppManifest::commands(&["..."])`**: autogenerates `allow-<command>`/`deny-<command>`
  permissions for the app's own commands `[VERIFIED docs.rs tauri-build 2.8.0]`, which capabilities
  then reference. Paired with `build.removeUnusedCommands`, the "closed command allowlist" becomes a
  build-time fact: a command missing from the manifest is not callable from the webview, and a command
  no capability grants is removed from the binary `[PAIR v2.tauri.app/security/capabilities:
  "By default, all commands registered with invoke_handler are allowed to be used by all windows and
  webviews. To change that, consider using AppManifest::commands"; PAIR v2.tauri.app/concept/size:
  removeUnusedCommands uses the ACL]`.

2.12.x → 2.13.0 also updates `wry` to 0.58, `tao` to 0.38, `muda` to 0.22, `tray-icon` to 0.27, and adds
`browser_accelerator_keys` to window config/`WebviewWindowBuilder` (control WebView2's default F5,
Ctrl+R, Ctrl+F, Ctrl+P shortcuts) plus more predefined menu items (`start_speaking`, `stop_speaking`,
`emoji_and_symbols`, `zoom`, `delete`, `paste_and_match_style`…) that make the macOS app menu feel
native `[PAIR 2.13.0 release notes]`.

**Why not 3.0.0-alpha.6** (2026-11-06): v3 removes webview-runtime selection from Cargo features
(a "select a webview runtime" migration, with CEF as an option), requires Rust ≥1.95, and states that
"community plugins must be updated by their authors before they build with Tauri 3.0"
`[PAIR v3.tauri.app/start/migrate/from-tauri-2]`. Adopting an alpha shell would make every plugin a
possible build break in the product's first year; the UI decision already forbids it (§7). Budget one
quarter for the 3.x move after it has a stable release and the plugin set we use has 3.x releases.

### 3.2 Platform floors, webview runtimes and the OS matrix

The UI decision makes Linux out of scope; Windows and macOS are first-class. That single fact removes
Tauri's worst historical risk (WebKitGTK) and turns the remaining risk into a two-engine parity problem.

| | Windows | macOS |
| --- | --- | --- |
| OS floor | **Windows 11 23H2+** (Windows 10 reached end of support 2025-10-14; not supported, not tested) | **macOS 15 Sequoia+** (`bundle.macOS.minimumSystemVersion: "15.0"`) |
| webview | **WebView2 Evergreen** (Chromium). On Windows 10 (April 2018+) and Windows 11 the runtime ships as part of the OS `[PAIR Tauri Windows Installer guide]`; the installer's default `webviewInstallMode` is `downloadBootstrapper` | **WKWebView**, i.e. the OS WebKit. No independent update: a macOS 15 machine runs a 2024-era WebKit forever |
| CPU | x64; arm64 build optional | **universal** (arm64 + x86_64). macOS 26 is the last release supporting Intel Macs, so Intel users exist through the macOS 26 lifetime |
| parity risk | Chromium side is current | WKWebView tracks the OS: the oldest supported macOS is the **oldest engine** in the matrix, so macOS 15 is tested in CI, not just the newest |
| what CI proves | Playwright Chromium (proxy) + the real app on `windows-2025` | Playwright WebKit (proxy, *not* WKWebView) + the real app on `macos-15` and `macos-26` |

**Why macOS 15 and not Tauri's default 10.13.** Tauri's config default is `10.13`
`[VERIFIED v2.tauri.app/reference/config, MacConfig default]`, but the repo's non-negotiable is
evidence over claims and risk R1 is "macOS is never actually run". A floor is only honest if it is
tested. macOS 15 is the oldest major that current GitHub arm64 runners cover; 13/14 would be an
untested claim. The cost is reach; the benefit is that every supported user is on an engine the CI
suite exercises. Revisit annually with the runner image (the floor moves with CI, not with hope).
`[PLANNED; discharge: run the step-6/7 gates on `macos-15` and `macos-26`.]`

**WebView2 minimum version.** Set `bundle.windows.minimumWebview2Version` to the oldest version that
has the APIs we rely on once step 6 pins them (Tauri only re-runs the bootstrapper when the installed
version is below it); do **not** use `fixedVersion` (≈180 MB) or `offlineInstaller` (≈127 MB) unless a
customer requires offline installs, because both blow the G-10 installer budget. Document that
Evergreen updates itself and can therefore change behaviour between releases — the parity suite, not
the version number, is the defense.

### 3.3 Security model: the webview has no OS capability

Threat model, stated plainly: **an XSS or a malicious npm dependency inside the webview is a
local-code-execution class bug the moment any OS capability or engine token is reachable from JS.**
That is the cost of a webview UI, and the mitigation is four independent boundaries — any one of them
failing is a defect, not a defense-in-depth story.

1. **No plugin JS API in the webview.** `@tauri-apps/api` (core: `invoke`, `Channel`, `listen`) is the
   only Tauri npm package in `apps/codedon/src`; there are **no `@tauri-apps/plugin-*` imports** and
   the plugins are used from Rust only (§3.5). An XSS cannot call `plugin:dialog|open`,
   `plugin:fs|read_text_file` or `plugin:shell|execute`, because those commands are not granted and
   their JS bindings are not in the bundle.
2. **A machine-enforced command allowlist.** `build.rs` calls
   `tauri_build::AppManifest::new().commands(&[ ...the exact list... ])`; the main window's capability
   grants only `allow-<command>` for that list and `core:event:allow-listen`/`allow-unlisten`. Every
   command handler is a thin proxy: it takes typed input, calls the engine or an OS adapter, and
   returns typed output. No command takes a path, an argument vector or a URL that the engine does not
   re-validate (the same rule as §2.6/§11.1 #12 on the Rust side).
3. **No OS capability at all** in the window's capability: no `fs`, `shell`, `http`, `process`,
   `os`, `clipboard`, `dialog`, `notification`, `window` plugin permissions. The shell is the only
   OS-facing layer and it is Rust.
4. **Strict CSP** (§5.6) with `withGlobalTauri: false`, `freezePrototype: true` (cheap
   prototype-pollution hardening) and `dangerousDisableAssetCspModification: false`.
   `script-src` must not contain `data:` or `blob:`: a Tauri advisory documents that its nonce
   hardening provides **zero** protection when those scheme sources are allowed, because CSP scheme
   sources remain active alongside a nonce `[PAIR GHSA-757J-XRG3-9G6P]`. `object-src 'none'`,
   `base-uri 'none'`, `form-action 'none'`, `frame-ancestors 'none'`.
5. **Navigation and window creation are denied by policy**, not left to the page:
   `on_new_window` (2.13 config `WindowConfig::on_new_window`) rejects every new window, and an
   `on_navigation` handler allows only the app's own local scheme/dev URL (never `http(s)://`, never a
   `file://` outside the bundle). This closes the classic Tauri hole where a link inside rendered
   markdown opens a remote page with Tauri IPC still injected.
6. **Devtools off in release** (`devtools` Cargo feature only in debug; `devtools: false` in window
   config), no `asset:` protocol enabled, no remote content rendered.

**The isolation pattern is deferred, not adopted.** Tauri's isolation pattern runs all IPC through a
sandboxed iframe and encrypts each message with SubtleCrypto before it reaches core
`[PAIR v2.tauri.app/concept/inter-process-communication/isolation]`. It is real defense-in-depth
against a compromised webview, and Tauri "highly recommends" it where it can be used. It is not
adopted at step 6 because (a) the terminal channel is a high-rate binary stream and per-message crypto
is unmeasured against its throughput budget; (b) it adds a second origin and a message-routing layer
to debug in every step; (c) the four boundaries above already remove the capability an XSS would need.
**Falsifier to re-open:** a webview-injection finding in the product, or a step-9 spike showing the
isolation overhead is invisible at 10 MB/s. Record it as a risk, not a silent omission (§14 R6-16).

### 3.4 IPC: invoke, Channel, raw bytes, and the measured traps

Two hops exist (architecture §2.3): webview ↔ shell over Tauri IPC, shell ↔ engine over loopback
HTTP/JSON + SSE. Step 6 owns hop 1 and the engine client; it must get the streaming shape right now
even though the terminal is built at step 9, because the channel plumbing and the TS `Channel` types
are part of the contract.

| mechanism | API | carries | when to use |
| --- | --- | --- | --- |
| `invoke` | `invoke<T>(cmd, args)` | one JSON value both ways (serde) | requests: `engine_health`, `workspace_*`, `fs_*`, `agent_*`, `settings_*` |
| `Channel<T>` | `new Channel<T>()`, passed as an argument; Rust `Channel<T>::send` | ordered stream of `T` (JSON unless raw) | streams: one per terminal pane, one for the engine's SSE fan-out (`ApiEvent`) |
| `Channel<InvokeResponseBody>` + `InvokeResponseBody::Raw(Vec<u8>)` | same, default type parameter | **`ArrayBuffer` in JS** (no JSON) | binary: terminal frames, large file windows, screenshots |
| `Response` (`ipc::Response::new(impl Into<InvokeResponseBody>)`) | command return | raw or JSON response body | one-shot large payloads (file content, diff hunks) |
| `listen`/`emit` | global/webview events | JSON | low-rate app events (menu actions, window state, theme); not terminal data |

**Measured facts** `[PAIR michalwolinski/tauri-vs-electron-ipc-memory, MIT repo with run files,
macOS harness, Tauri 2.12.5 vs Electron 45.2.3]`:

| measurement | number | consequence for step 6 |
| --- | --- | --- |
| `Vec<u8>` sent as JSON array (command or channel), 50 MiB | **1,080 ms and a 2,450 MiB page process** | never send bytes as a JSON array; raw `Response`/`InvokeResponseBody::Raw` only |
| same payload via `ipc::Response` (raw), 50 MiB | **112 ms** to a parsed array | the raw path is the only acceptable large-transfer shape |
| `Channel<&[u8]>` (JSON) vs `Channel<Response>` (raw), 50 MiB | **938 ms vs 115 ms** | the channel type is a design decision with an 8× cost; encode it in a type alias and lint for `Channel<Vec<u8>>` |
| `serde_json` serialisation of the same data | 279 ms (Tauri), vs Electron string 108 ms | serialise in Rust only when the consumer needs a structure; prefer raw |
| `invoke()` resolution vs channel completion | **0 chunks received in 9/9 calls when `invoke()` resolved**; waiting for the stream took 948 ms | a stream must end explicitly: send a typed sentinel (`{kind:"end"}`) or rely on channel-drop notification (`[VERIFIED docs: "when the last clone of a channel created from the frontend is dropped, the JavaScript side is notified"]`), never on the promise |
| channel chunk size (64 KiB, 1 MiB, 8 MiB) | time independent of chunk size | chunking is a latency/memory trade, not a throughput trade: 64 KiB per terminal flush, coalesced by the shell to ≤60 flushes/s |
| idle footprint, all processes | Tauri **59.5 MiB**, Electron 86.0 MiB | the webview memory floor is real but fine against the 350 MB budget (G-10) |
| script run, packaged | Tauri 309 ms, Electron 321 ms; **WKWebView's first frame stalled 8–80 s in 4 of 50 launches** | cold start is a *first-frame* risk on macOS, not a JS risk; §14 R6-5 |

**Design rules that follow (step 6 must implement them):**

1. **One type alias, one lint.** `type RawStream = Channel<InvokeResponseBody>`. An ESLint
   `no-restricted-imports`/type check bans `Channel<Uint8Array>`/`Channel<number[]>` in TS and a
   review rule + clippy grep bans `Channel<Vec<u8>>` in Rust. The TS side types
   `onmessage` as `ArrayBuffer`.
2. **Every stream has a protocol, not just a channel**: `{seq, kind}` envelope for control frames,
   raw bytes for data frames, an explicit `end` with a reason, and a `gap{dropped}` frame when the
   shell had to drop under backpressure. This mirrors the engine's SSE ring design (§2.3, step-5 §9)
   so the UI has one gap vocabulary across both hops.
3. **Ordering is guaranteed by the channel; backpressure is not.** Tauri's channel buffers
   out-of-order messages until the missing index arrives `[VERIFIED docs, "Ordering"]`; a slow
   consumer therefore grows memory. The shell must bound its per-pane queue (e.g. 4 MiB), coalesce
   and, past the bound, drop with a typed gap rather than grow. Step 9's ≥10 MB/s / 60 fps gate is the
   proof (§14 R6-12).
4. **Engine SSE → shell → one `Channel<ApiEvent>`**: the shell owns reconnection and `Last-Event-ID`,
   maps `gap` frames through unchanged, and the UI keeps one store per topic. Events are JSON (small,
   low rate); they are not raw.
5. **Command shape is generated, not remembered** (§10.3): a command registry in Rust, TS wrappers
   typed from `ts-rs`, and a Rust test asserting `command_metadata!` names/arguments equal the
   registry — so "the UI calls a command that no longer exists" is a compile/test failure, not a
   runtime 404.
6. **Error envelope parity.** The shell maps engine errors into the same
   `{error:{code,message,retryable,details?}}` envelope it wraps for IPC (§2.3), so the UI never
   branches on transport. Closed code vocabulary from `codedon-api`; unknown codes are a test
   failure, not a stringly pass-through.

**Rejected alternatives:** a single `listen`-based event bus for everything (JSON only, no ordering
guarantee across event names, wrong for binary); a loopback WebSocket inside the app for terminal
bytes (a third auth path — this is the step-9 fallback in §5.4, not the default); a custom shared
memory/SharedArrayBuffer scheme (not available cross-origin-isolated in a webview without extra
headers, and unmeasurable benefit over raw `ArrayBuffer` postMessage).

### 3.5 Plugins: which, why, and the "registered first" rule

Every plugin below is used **from Rust only**; the webview has no JS binding for any of them (§3.3).
Plugin versions are the exact pins in §2.1; all are MIT OR Apache-2.0 `[VERIFIED crates.io 2026-12-02]`.

| plugin | what step 6 wires | notes / gotchas |
| --- | --- | --- |
| `tauri-plugin-single-instance` 2.5.5 | named mutex (Windows) / bundle-id lock (macOS); forwards `argv` + `cwd` + `codedon://` URL to the running instance through the init closure, then focuses the window | **"must be the first one to be registered"** `[PAIR v2.tauri.app/plugin/single-instance]`; requires Rust ≥1.94; the focus-on-new-instance behaviour is ours to call (`window.set_focus()`), it is not automatic; exit code 0 for the loser (architecture §2.5: engine loser exits 20, app loser exits 0) |
| `tauri-plugin-window-state` 2.5.1 | restores size/position/maximised per window label, saves on close | multi-monitor/DPI edge cases belong in a test; do not save on every resize event (write on close + debounced); the engine's own layout/`layout.json` is separate state |
| `tauri-plugin-deep-link` 2.6.3 | `codedon://` scheme; macOS `CFBundleURLTypes` (bundle config), Windows `HKCU\Software\Classes` per-user | registration is **per-user** on Windows and the OS lets the user override; the UI must state that truthfully and offer a toggle; the single-instance callback is the delivery path |
| `tauri-plugin-notification` 2.8.1 | Windows toast via WinRT; macOS `UNUserNotificationCenter` with an explicit first-use permission prompt | never a tray balloon pretending to be a notification; surface "notifications are off" as a state, not a failure |
| `tauri-plugin-dialog` 2.9.0 | native `IFileDialog`/`NSOpenPanel`/`NSSavePanel`, async, called from a Rust command | the webview asks for a *capability* ("choose a folder to open") and receives a workspace id, not a path it can then pass back without engine validation |
| `tauri-plugin-clipboard-manager` 2.5.0 | text/HTML read-write; **files** via `windows` `CF_HDROP` and `NSPasteboard` file URLs in our code | copy/paste guards are view-models (`pasteGuard.ts`) for the terminal and an editor command for the editor; the plugin is not the guard |
| `tauri-plugin-opener` 2.7.3 | `explorer /select,` / `open -R` reveal | reveal is the **only** allowed shell-out besides user-owned tools (architecture §9.1); never `osascript`/PowerShell for menus, dialogs, notifications, updates |
| `tauri-plugin-autostart` 2.7.0 | per-user `Run` key / login item, **off by default** | visible in Login Items on macOS; a settings toggle with the OS state read back |
| `tauri-plugin-updater` 2.14.1 | staging, verification, install, relaunch (§9.4) | Rust only; the UI sees `update_*` commands and a restart gate |
| `tauri-plugin-wdio-webdriver` / `-wdio` 1.5.1 | **test-only feature** `test-webdriver` (§8.4) | never in a release build; CI asserts the feature is absent and the release binary contains no embedded WebDriver symbols |

**Rejected:** `tauri-plugin-fs`, `tauri-plugin-shell`, `tauri-plugin-http`, `tauri-plugin-log` — not in
the tree at all. File access belongs to the engine (§2.6, step-5 fs gate); shell execution belongs to
the engine's argv-only job runner (step 5b); HTTP belongs to the engine's client; logging is
`tracing` in Rust and a structured event stream to the UI, not a JavaScript log API.
`tauri-plugin-process`/`-os` are also not installed: the shell knows the process it supervises and the
platform it is compiled for; exposing `os` to JS would be a fingerprinting surface for an XSS.

### 3.6 Menu, tray, window config

- **One role-based menu model in Rust** (a `MenuModel` enum with `about`, `preferences`, `quit`,
  `hide`, `zoom`, `copy`, `paste`, `undo`, `redo`, `start_speaking`, `emoji_and_symbols`, …) rendered
  by `tauri::menu`; on macOS the app menu, on Windows the window menu. 2.13's additional predefined
  items are what make the macOS `Edit`/`App` menus feel native `[PAIR 2.13.0 release notes]`.
  Menu events become `UiAction`s dispatched to the webview (`menu:action` event) or handled in Rust
  (window/quit/update). No menu item calls the engine directly.
- **Tray is optional and off by default** (`tray-icon` Cargo feature). If enabled, 2.13's
  `iconIsTemplate`/`autosaveName`/`showMenuOnLeftClick` options matter on macOS (template images
  recolour with the menu bar). Do not ship a tray icon that duplicates the window's actions.
- **Window config** for `main`: `label: "main"`, `decorations: true`, `resizable: true`,
  `minWidth/minHeight` (an IDE below ~800×600 is unusable), `visible: false` until the webview is
  ready (avoids a white flash and the WKWebView first-frame stall being *visible*), `titleBarStyle`
  default (no custom titlebar in step 6), `browserAcceleratorKeys` used to stop WebView2's default
  F5/Ctrl+R/Ctrl+F/Ctrl+P from reaching the page, `on_new_window` deny, navigation handler §3.3.
- **Drag and drop is a real decision, not a checkbox**: Tauri's OS file-drop events require
  `dragDropEnabled: true`, while HTML5 drag-and-drop inside the tree expects the opposite
  behaviour `[INFERENCE from Tauri config semantics; verify at step 6 with a spike]`. Decide once:
  OS drops → Tauri `DragDropEvent` → shell → engine/UI; internal tree drags → custom pointer-event
  implementation (or HTML5 DnD if the spike proves both can coexist). Do not let two DnD systems
  fight; gate G-9 lists drag in/out as a required native surface.
- **Multi-window** is out of scope for step 6 (architecture §2.5: one UI instance per user session,
  multi-window is F4 territory). The menu model and `UiAction` layer must not assume a single window,
  but no second window is built.

### 3.7 Menu/clipboard/dialog/notification are native because shelling out fails

Repeated from architecture §9.1 because step 6 is where it becomes code: the Orca PowerShell driver's
AMSI/Defender finding is the concrete reason a shipped `.ps1` is not acceptable for OS integration,
and `osascript` on macOS is the same class (untyped, slow, blocked in hardened contexts). The only
allowed shell-outs are **reveal** (`explorer /select,`, `open -R`) and user-owned tools invoked by the
engine's job runner (`git`, `cargo`). Everything the product calls a notification, dialog, menu,
clipboard, deep link or update is a Rust API or a plugin used from Rust.

### 3.8 Tauri 3.0 alpha: not adopted, budgeted

The UI decision's §7 rule stands: no alpha shell. Recorded so the migration is not a surprise:
v3 removes the Cargo-feature webview selection (apps choose a runtime crate; Chromium Embedded
Framework is an option), requires Rust ≥1.95, republishes crates as `3.0.0-alpha.x` and npm packages
under `next`, and requires community plugins to be updated by their authors
`[PAIR v3.tauri.app/start/migrate/from-tauri-2]`. Plan: a quarterly review; adopt only when
`tauri`, `tauri-build`, `tauri-cli` and every plugin in §3.5 have a stable 3.x; budget one engineer-
quarter including the webview-runtime change. Our own code survives: `src-tauri` is the only place
that names Tauri, and the web UI is portable to Electron or a browser (UI decision R22).

---

## 4. View framework: React 19.3.1 (with React Aria), Svelte 5 as fallback

The UI decision deliberately left this open ("Svelte 5 or React 19", §4 and §16 of the architecture
document lists it as the one open UI question). Step 6 cannot start without an answer; this is it.

### 4.1 Decision

**React 19.3.1 + react-dom 19.3.1 + `react-aria-components` 1.22.1 + `@tanstack/react-virtual` 3.14.31.**
Svelte 5.59.2 is the documented, pre-approved fallback (trigger in §4.5). Solid 2 and Vue are rejected
with reasons. The choice is confined to `apps/codedon/src/components/**` by the architecture's own
rule ("no framework imports in `src/lib/**`", §10 V1), so the fallback is a re-host of the components
layer, not a rewrite.

### 4.2 Measured: the same app in three frameworks

`[MEASURED 2026-12-02, Windows 11 26200, i9-12900KF 24T, Node 26.13.0, pnpm 12.9.1, Vite 8.4.1
(Rolldown 1.3.4), production build, `vite build` with default minification, gzip = GZipStream Optimal]`

Each app is the same 50-row list with a filter input, bindings/list rendered idiomatically
(`{#each}` + runes, `useState`/`useMemo`, `createSignal`/`For`), built from `index.html` + `main` +
`vite.config` only. The point is the runtime floor, not a benchmark of rendering.

| framework | package versions | JS raw | **JS gzip** | relative |
| --- | --- | --- | --- | --- |
| Svelte 5 | `svelte 5.59.2`, `@sveltejs/vite-plugin-svelte 7.3.2` | 45,646 B | **17,791 B** | 1.00× |
| Solid 2 | `solid-js 2.0.4`, `@solidjs/web 2.0.4`, `@solidjs/vite-plugin 3.0.1` | 34,261 B | **14,131 B** | 0.79× |
| React 19 | `react 19.3.1`, `react-dom 19.3.1`, `@vitejs/plugin-react 6.3.1` | 219,341 B | **68,649 B** | 3.86× |
| React 19 + the actual widget layer | + `react-aria-components 1.22.1`, `@tanstack/react-virtual 3.14.31`: a `Tree`, `Menu`, modal `Dialog`, `Tabs`, `Toolbar`, `Virtualizer` over 200 rows | 475,116 B | **144,140 B** | — |

**What the numbers mean, honestly.** React costs **+50.9 KiB gzip** over Svelte and **+54.5 KiB** over
Solid for the runtime alone, and the RAC widget layer adds **+75.5 KiB gzip** on top of bare React.
For the whole shell that is a rounding error next to the editor+terminal baseline measured in §13
(**301.6 KiB gzip**), and it is ~0.4 % of the 350 MB RSS budget (G-10). It is a real cost for
*startup parse* on a cold window, which is why §5.1 requires route-level code splitting: the terminal
and merge view are not in the initial chunk. It is **not** a reason to reject React.

**A second measured fact from the same probe, and it matters for §4.5:** the first Solid 2 attempt
used the ecosystem's `vite-plugin-solid` (latest `2.11.17`) and **failed to build** — the plugin
imports `solid-js`'s `./web` entry, which Solid 2 no longer exports under those conditions (the
runtime moved to `@solidjs/web`). It built only with the new `@solidjs/vite-plugin` 3.0.1 (published
2026-11-17, two weeks before this record) plus `@solidjs/web`. That is what "the ecosystem just reset"
means in practice.

### 4.3 Scorecard (weights: accessibility 30, ecosystem/durability 20, performance 15, bundle/memory 10, testing 10, lock-in 10, agent-friendliness 5)

Scores 1–10, higher is better. "Accessibility" here is specifically *the cost of shipping APG-correct
chrome widgets* (tree, menu, dialog, tabs, combobox, table), because the editor's and terminal's
accessibility come from CM6/xterm, not the framework.

| criterion (weight) | React 19.3 + RAC | Svelte 5.59 | Solid 2.0.4 | Vue 3.5 |
| --- | --- | --- | --- | --- |
| APG widget primitives (30) | **9** — RAC: Tree, Menu, Dialog, Tabs, Toolbar, Table, ComboBox, Virtualizer, all AT-tested by Adobe | 7 — compiler a11y warnings are excellent, but `bits-ui` 2.22.0 has no tree/grid; we would write the hardest widget ourselves | 5 — corvu/Kobalte are smaller still; new ecosystem split | 6 — no equivalent of RAC |
| ecosystem + durability (20) | **10** — largest UI ecosystem; React 19.3 stable, 19.x line mature | 8 — Svelte 5 mature (runes since 2024), MIT, strong growth | 4 — new major, plugin/package rename days old, `@solidjs/start` still on v1 peers | 9 |
| performance / streaming updates (15) | 7 — VDOM re-render discipline needed for agent/terminal-adjacent panels; editor and terminal are outside React | **9** — compiled fine-grained updates, no VDOM | **10** — finest-grained of the four | 8 |
| bundle / memory (10) | 5 — 68.6 KiB gzip measured; RAC +75.5 | **10** — 17.8 KiB | **10** — 14.1 KiB | 7 |
| testing (10) | **9** — RTL 16.3.3 + Vitest 5 + Playwright; largest corpus of component-test patterns | 8 — `@testing-library/svelte` 5.4.2 works with 5 | 6 | 8 |
| lock-in (10) | **9** — confined to components/**, portable idioms | 9 | 7 — smaller ecosystem is itself a lock-in when we need a widget | 8 |
| agent-friendliness (5) | **10** — by far the largest training corpus; agents write idiomatic React reliably | 7 | 4 | 6 |
| **weighted /100** | **85.5** | 81.0 | 63.0 | 74.5 |
| equal weights (sensitivity) | 8.43 | 8.29 | 6.57 | 7.43 |

**Reading the table.** React wins because the largest weight (accessibility, 30) is decided by the
availability of APG-complete primitives: a file tree with `aria-activedescendant`, roving tabindex,
typeahead, multi-select and expand/collapse is exactly the widget an agent-written codebase gets
subtly wrong, and it is the widget gate R8–R11 tests with NVDA/VoiceOver. Svelte's compiler a11y
warnings are genuinely valuable (they would catch the *other* half: click-without-key-handler,
unlabelled controls, bad roles) but they cannot supply a tree. The ordering is stable under equal
weights; only a framework whose a11y primitives matched RAC's *and* kept the 17.8 KiB floor would beat
React, and none does today.

### 4.4 What React Aria buys, concretely

`react-aria-components` 1.22.1 (Apache-2.0 `[VERIFIED npm 2026-12-02: licence
"Apache-2.0"; peer `react ^16.8 || ^17 || ^18 || ^19`]`) is Adobe's implementation of the ARIA
Authoring Practices, shipped as unstyled components. The components gate R11 names map directly:

| codedon surface | RAC component | why it matters |
| --- | --- | --- |
| file tree / workspace tree | `Tree`, `TreeItem`, `TreeSection` | keyboard nav, typeahead, selection modes, `aria-activedescendant`; virtualized via `Virtualizer` |
| command palette | `ComboBox`/`ListBox` + `Dialog` | the palette is an accessible combobox over a virtualized list, not a div with keydown |
| menus (context, menu bar backing) | `Menu`/`MenuItem`, `MenuTrigger` | native menu bar is Rust/Tauri; in-page context menus are RAC |
| dialogs, confirms, settings | `Dialog`, `Modal`, `DialogTrigger` | focus trap, `aria-modal`, escape/restore-focus semantics |
| tabs, panels, toolbar | `Tabs`/`TabList`/`TabPanel`, `Toolbar` | roving focus, `aria-controls`, orientation |
| agent chat list / settings tables | `ListBox`/`GridList`/`Table`, `Virtualizer` | virtualized + accessible selection |
| toasts / status | `Toast` region | `aria-live` politeness done once |

React 19.3 adds two things worth having: **stable View Transitions** (`<ViewTransition>`, including
`addTransitionType`) for panel/layout motion without a third animation library, and **Trusted Types
support** in react-dom, which is the prerequisite if step 6 ever wants to try
`require-trusted-types-for 'script'` in the CSP `[PAIR react.dev/blog/2026/09/09/react-19-3]`.
Fragment refs are stable (useful for measuring virtualized rows). React Server Components are
irrelevant here and must not creep in: there is no server.

**Why the "agent corpus" criterion is real and not a vibe.** The architecture's premise is that
agents write most of this repository (§10, and V1/V7 exist because of it). A framework with the
largest training corpus and the largest body of accessible-component examples reduces the rate of
subtly-wrong code that mutation tests and axe scans are least likely to catch. That is a durability
argument for the product, not a convenience argument for the authors.

### 4.5 Why not the others, and the Svelte fallback trigger

**Svelte 5.59.2 — pre-approved fallback.** It is a genuinely strong second: 17.8 KiB gzip, compiled
fine-grained updates (the best fit if the agent chat and terminal panes ever become update-bound),
compiler a11y warnings that are a build-time gate React does not have, MIT, official Vite plugin, and
a mature 5.x line (runes since 2024). It loses on the single highest weight: no APG tree/grid
primitive, so `Tree`/`CommandPalette`/`Table` accessibility would be ours to build and test, in the
exact place where an agent-built codebase is weakest. **Fallback trigger (pick any, then re-run this
section's scorecard before switching):** (a) React+RAC causes a measured G-1/G-9 regression the
component layer cannot fix (e.g. React's scheduling adds >4 ms p95 to a keystroke-adjacent panel);
(b) `react-aria-components` has no release for >12 months or a breaking 2.0 lands with no migration
path; (c) the measured idle-RSS budget (G-10) is exceeded and profiling attributes ≥40 MB to
React+RAC. Documented now, so the fallback is a decision rather than a rescue.

**Solid 2.0.4 — rejected, with a re-score trigger.** Best raw numbers (14.1 KiB gzip) and the most
interesting reactive model, but: Solid 2.0's stable is months old; the Vite path is a brand-new
package (`@solidjs/vite-plugin` 3.0.1, 2026-11-17) after `vite-plugin-solid` 1.x; the runtime split
into `solid-js` + `@solidjs/web`; `@solidjs/start` 2.2.4 still peers `solid-js ^1.9.15` (i.e. its own
meta-framework has not caught up). For a five-year product this is a framework bet made at the worst
moment. **Re-score trigger:** 12 months of a stable 2.x line, `@solidjs/start` on 2.x, and an APG
component library comparable to RAC (corvu is ~0.7.2, far smaller).

**Vue 3.5.46 — rejected.** Fine framework, but no RAC-equivalent accessible widget set, a third
template idiom for no product benefit, and no measurable advantage on any weight that matters here.

**What about "no framework" (vanilla/TS + web components)?** Rejected: it moves tree/tabs/dialog/
palette *and* their accessibility into app code, which is the opposite of R12 ("buy, don't invent")
and of the a11y gate. Web components would also bypass RAC's AT-tested behaviour. Not reconsidered.

### 4.6 Consequences the code must enforce

1. **Components render; they do not decide.** `src/components/**` may import React, RAC and
   `@tanstack/react-virtual`; it may not import `@tauri-apps/api`, may not call `invoke`, and may not
   read the DOM or `navigator`. All of that is in `src/lib/**` (framework-free view-models) and
   `src/lib/api/**` (typed command wrappers). Enforced by ESLint boundary rules (§5.4) and reviewed
   as strictly as the logic.
2. **`useSyncExternalStore` is the bridge** between framework-free stores and React; no state library
   (Redux/Zustand/Jotai) in step 6 — the 114-action `UiAction` reducer that survived the old repo is
   the model, and it is testable in Vitest without React.
3. **Banned constructs:** `dangerouslySetInnerHTML` (lint), `innerHTML` assignment (lint),
   `eval`/`new Function` (CSP would block it anyway), `any` in `src/lib/**`, non-null assertions
   without a comment, and `React.lazy` for anything on the keystroke path (editor/terminal are
   eagerly mounted once opened, but code-split by route).
4. **Do not adopt React Compiler, RSC, or a router** in step 6. The app is a single window with a
   handful of panels; a hand-written view switcher is smaller and more testable than React Router or
   TanStack Router. Revisit only when the panel count justifies it.

---

## 5. Build tooling: Vite 8 + TypeScript 6.0.3 + pnpm 12 (+ Vitest 5 / Playwright 1.65 / WDIO 10)

### 5.1 Vite 8.4.1 (Rolldown)

Vite **8.0** shipped 2026-03-12: Rolldown replaces *both* esbuild (dev pre-bundling) and Rollup
(production) as a single Rust bundler, with Oxc as the transformer/minifier, "up to 10–30× faster
builds while maintaining full plugin compatibility" `[PAIR vite.dev/blog/announcing-vite8]`. Current
patch line **8.4.1** (2026-12-02). This matters for an IDE repo for one reason beyond speed: one
bundler means dev and production resolve modules the same way, which removes a class of "works in
`tauri dev`, breaks in the bundle" defects that would otherwise surface at step 12.

**Configuration proposals:**

| concern | decision |
| --- | --- |
| entry | `apps/codedon/index.html` → `src/main.tsx`; `base: './'` so the bundled asset URLs are relative to the webview scheme (`tauri://localhost/` on macOS/Linux, `http://tauri.localhost/` on Windows; 2.13 fixed the trailing-slash mismatch) |
| build target | `build.target: ['chrome124', 'safari17.4']` — the floors implied by WebView2 Evergreen on Windows 11 and macOS 15's WebKit; failing here is a compile error instead of a runtime `undefined` on the oldest supported engine |
| chunking | route-level `manualChunks`: `vendor-react`, `editor` (CM6 + language packs, lazily imported per language), `terminal` (xterm + addons, loaded on first pane), `merge` (only when a diff opens). Initial shell chunk target ≤250 KiB gzip (the measured shell is 144.1 KiB with RAC, §4.2) |
| language packs | `@codemirror/language-data` loaders are dynamic imports; a 120-language `legacy-modes` import is forbidden (bundle + parse cost) |
| dev server | fixed port (e.g. `1420`), `strictPort: true`; Tauri `devUrl: "http://localhost:1420"`, `beforeDevCommand: "pnpm dev"`; HMR over the Vite websocket (gate G-11: view edit → visible ≤1 s) |
| assets | `assetsInlineLimit` default; fonts self-hosted and subset (no Google Fonts — CSP `font-src 'self'` and offline app) |
| sourcemaps | `hidden` in release, uploaded to the crash-symbol store at step 12; never served to the webview |
| env | only `import.meta.env.MODE`/`DEV`/`PROD`; no secrets in build env (the engine token is runtime state in the shell) |

**Dev vs release CSP is a config split, not a relaxation of release:** Tauri's `app.security.csp`
applies to the packaged app; `devCsp` (same shape, 2.x config) applies to `tauri dev` and must allow
the HMR websocket (`connect-src ws://localhost:1420`) and Vite's injected dev modules. The step-6 gate
asserts **zero CSP violations in the packaged build** (console listener) — that is the only policy
that ships.

### 5.2 TypeScript 6.0.3, not 7.0.2 (the API gap)

This is the least obvious version decision in the record and it is forced by the ecosystem, not taste.

- **TypeScript 7.0 GA shipped 2026-07-08** as the native-Go compiler ("Corsa", 8–12× faster builds).
  The `typescript` npm package 7.0.2 ships the native Go compiler as platform-specific binaries
  rather than the JS compiler API `[PAIR InfoQ 2026-08 "Microsoft Releases TypeScript 7.0 …" and the
  TS-7 migration write-ups in §17]`.
- **7.0 does not yet expose the programmatic compiler API.** The classic API surface is deferred to
  7.1; `require('typescript')` in 7.0 exposes only `{version, versionMajorMinor}` and the new API
  lives under `typescript/unstable/*` `[PAIR openreplay/trade-assistance write-ups of the 7.0
  announcement, both quoting the migration guidance]`. Independent compatibility reports state the
  same and name the affected tools (Volar/vue-tsc, `svelte-check`, Astro, MDX, Angular template
  checking, ts-node, ts-morph, `typescript-eslint`, typedoc) `[PAIR same; svelte-check PR #3073 adds
  an explicit TS-7 version check and supports TS 7 only through an npm alias]`.
- **`typescript-eslint` 8.74.0 peers `typescript >=4.8.4 <6.1.0`** `[VERIFIED npm registry
  2026-12-02]`. That excludes 7.0 *and* 7.1; the typed-lint layer cannot use TS 7 until a new
  typescript-eslint major supports it.

Therefore: **pin `typescript =6.0.3`** (the 6.x line is the JS-codebase release whose defaults 7.0
inherits — 6.0.3 is current `[VERIFIED unpkg typescript@6 → 6.0.3]`). Do not use TS 5.9.3: that
defers the 6.0 defaults migration for no gain.

**Staged 7.x plan** `[PLANNED]`: when typescript-eslint ships TS-7 support *and* 7.1 exposes the
compiler API, adopt 7.1 with a dual-install (`"typescript": "6.0.3"` for tooling and an npm alias
`"tsgo": "npm:typescript@7.1.x"` for `tsgo --noEmit` as a fast pre-push check), then drop 6.x once
every consumer supports 7.1. Gate for that migration: `pnpm typecheck` green with both, and no change
in output.

**tsconfig baseline** (workspace `apps/codedon/tsconfig.json`): `strict`, `noUncheckedIndexedAccess`,
`exactOptionalPropertyTypes`, `noImplicitOverride`, `noFallthroughCasesInSwitch`,
`verbatimModuleSyntax`, `isolatedModules`, `moduleResolution: "bundler"`, `jsx: "react-jsx"`,
`target: "ES2022"`, `lib: ["ES2023", "DOM", "DOM.Iterable"]`, `types: []` (no ambient Node types in
the webview; a separate `tsconfig.node.json` covers the tooling files). Type tests for the generated
bindings run through `vitest --typecheck` (`expectTypeOf`).

### 5.3 pnpm 12.25.1 and a supply-chain delay

`packageManager: "pnpm@12.25.1"`, `engines.node: ">=26.14.0"`. Two behaviours are adopted as policy,
one of them observed during this pass:

- **`minimumReleaseAge`** — pnpm 12 refuses (or excludes) versions published too recently, which is
  the cheapest defense against a hijacked maintainer publishing a malicious patch. During the probe,
  `pnpm install` auto-created `pnpm-workspace.yaml` entries excluding `vite@8.4.1` and
  `@vitejs/plugin-react@6.3.1` because they were published the same day, proving the feature is
  active by default in this version `[MEASURED, pnpm 12.9.1 install log]`. Policy: keep it on, set a
  documented window (1 day for the main registry, with an explicit `minimumReleaseAgeExclude` list for
  a version we deliberately adopt on release day), and record each exclusion in the PR that adds it.
- **`ignore-scripts: true`** with an explicit `onlyBuiltDependencies` allowlist (Rolldown's native
  binding, Playwright's browser download, esbuild if it ever returns). A dependency that needs a
  postinstall is a review event.

Also: `pnpm-lock.yaml` committed; `pnpm install --frozen-lockfile` in CI; `pnpm licenses list --prod`
against the deny allowlist (§12.3 of the architecture); `pnpm audit --prod` in the nightly job; no
`npm`/`yarn` lockfiles in the tree.

### 5.4 Lint and format

- **ESLint 10.16.0 + typescript-eslint 8.74.0** (typed rules on). The boundary rules are the point:
  - `src/components/**`: no import of `@tauri-apps/api`; no `invoke`; no `window.__TAURI__`; no
    `dangerouslySetInnerHTML`; no direct `fetch`.
  - `src/lib/**`: no React/DOM imports at all (the framework-free contract, §10 V1); no `any`; no
    non-null assertions without a reason comment; no `new Date()`/`Math.random()` in pure reducers
    (determinism for snapshots).
  - imports from `@tauri-apps/api` allowed only in `src/lib/api/**`.
  - no `console.log` (a structured logger is injected).
- **Prettier 3.10.1** for formatting; `prettier --check` in CI. No editor-config wars: one config.
- Optional fast pre-commit: `oxlint` (Oxc's linter) as a *supplement* for speed, never as the source of
  truth for type-aware rules (typescript-eslint owns those). Not adopted in step 6; listed so nobody
  adds a second lint stack without deciding.

### 5.5 Test stack and where each layer sits

| layer | tool | what it proves | speed |
| --- | --- | --- | --- |
| Rust contract tests (existing) | `cargo test` + `contract/v1` goldens | request/response/event shapes at the engine boundary | seconds |
| TS view-models | **Vitest 5.1.2**, no DOM needed | reducers, `UiAction`, palette ranking, paste guard, conflict state machine, SSE gap handling | ms |
| TS component tests | Vitest + **jsdom 31.0.1** + **@testing-library/react 16.3.3** + jest-dom 8.0.0 | rendering, roles/labels, keyboard handlers on RAC widgets; `mockIPC` at the invoke boundary | fast |
| Browser suite | **Playwright 1.65.2** against the Vite build, `invoke` mocked from the *contract fixtures* | routes, palette, aria snapshots (`toMatchAriaSnapshot`), axe scans, keyboard journeys | minutes |
| Real app | **WebdriverIO 10.2.0** + **`@wdio/tauri-service` 1.5.1** (embedded provider) on Windows and macOS | the packaged app: launch, engine state machine, menu actions, file open/save, terminal attach (step 9) | minutes (CI) |
| Terminal semantics | **`@xterm/headless` 6.0.0** in Vitest | feed PTY bytes → assert the grid, cursor, scrollback; `@xterm/addon-serialize` snapshots | ms |
| Accessibility (manual) | NVDA + Narrator + VoiceOver scripts (§8) | what automation cannot: speech, AT quirks, real focus behaviour | recorded per release |

**The invoke-boundary mock is a first-class contract, not a convenience.** `@tauri-apps/api/mocks`
provides `mockIPC` (intercepts `invoke`), `mockWindows` and `shouldMockEvents`
`[PAIR v2.tauri.app/develop/tests/mocking]`. The Playwright/Vitest mock is generated from the same
`contract/v1` fixtures the Rust side uses (architecture V2/V4), so the mock cannot silently drift from
the engine; a fixture change fails both the Rust golden and the TS mock. `mockIPC` is imported only in
test files (`import.meta.env.DEV` guard) — it must not reach the release bundle, and the step-6 gate
scans the bundle for it (§11).

**Why WebdriverIO on top of Playwright, and not instead of it.** Playwright cannot drive a WKWebView:
it has its own WebKit build, and Tauri's `tauri-driver` covers Windows/Linux only. `@wdio/tauri-service`
solves this with an embedded WebDriver server inside the app (`tauri-plugin-wdio-webdriver`) and
optionally IPC mocking/log capture (`tauri-plugin-wdio`), and it also offers a "browser mode" that runs
the frontend in plain Chrome against the Vite server with `invoke` intercepted
`[PAIR v2.tauri.app/develop/tests/webdriver]`. The split: Playwright = fast, broad, browser-level
(Chromium + WebKit proxies, axe, aria snapshots); WDIO = few, slow, real-binary smoke on both OSes
(the R1 mitigation). Both are needed; neither replaces the other.

### 5.6 Strict CSP: what is actually possible in a webview

The policy target for the **packaged** app (Tauri `app.security.csp`, with Tauri appending its own
nonces/hashes for bundled scripts/styles `[PAIR v2.tauri.app/security/csp]`):

```
default-src 'none';
script-src 'self';
style-src 'self';
img-src 'self' data:;
font-src 'self';
connect-src ipc: http://ipc.localhost;
media-src 'none'; object-src 'none'; frame-src 'none'; worker-src 'self' blob:;
base-uri 'none'; form-action 'none'; frame-ancestors 'none';
```

and the things that must be true for it to hold:

1. **No remote content, fonts or scripts.** Fonts are self-hosted; images are local or `data:`; no
   icon CDN. This is also offline-first behaviour the product wants.
2. **`script-src` must not contain `data:` or `blob:`** — a Tauri advisory states its CSP hardening
   "provides zero protection when an application includes `data:` or `blob:` in its `script-src`
   directive", because scheme sources stay active next to a nonce `[PAIR GHSA-757J-XRG3-9G6P]`. A
   `blob:` worker is allowed only in `worker-src`, never `script-src`; `wasm-unsafe-eval` is added
   only if a WASM dependency (e.g. a future libghostty experiment) is actually adopted.
3. **CodeMirror's runtime styles need the release nonce.** Tauri nonces its own bundled `<style>` in
   release builds; CM6 injects layout styles later via style-mod (a `<style>` element), and once
   `style-src` carries a hash/nonce, browsers ignore `'unsafe-inline'` (CSP3), so the injected sheet is
   blocked unless it carries the **same nonce**. CM6 exposes `EditorView.cspNonce` for exactly this
   `[VERIFIED codemirror.net/docs/ref]`, and the fix is established practice in a shipping
   Tauri+CodeMirror app `[PAIR zync-sh/zync 1bdd4a6: "Tauri nonces the bundled <style> in release
   builds. CodeMirror mounts its layout CSS later, so its generated <style> needs that same nonce"]`.
   Step 6 must (a) read the nonce Tauri put on the document's injected style/script at boot, and
   (b) pass it to `EditorView.cspNonce` before the first view; if Tauri's nonce is not readable from
   JS on a given webview, the fallback is `style-src 'unsafe-inline'` **documented as a
   deliberate, recorded exception with its reason and a console-violation gate** — not a silent copy of
   an example. `[UNVERIFIED on WKWebView: whether the nonce is readable via
   `document.querySelector('style[nonce]')?.nonce`; discharge in step 6 with a packaged-build probe on
   both OSes.]`
4. **React's inline `style` props are CSSOM property assignments, not style attributes**, and
   xterm sets styles via CSSOM too, so they are not blocked by `style-src`; a library that builds an
   `style="..."` string and assigns it via `setAttribute` would be blocked, which is another reason to
   keep the widget surface to RAC/xterm/CM6 rather than ad-hoc DOM libraries.
5. **`connect-src ipc: http://ipc.localhost`** is required for Tauri IPC's fetch-based paths; do not
   add `http:`/`https:` (the webview never talks to the engine directly — §2.3 of the architecture).
6. **Optional hardening, gated as a spike:** `require-trusted-types-for 'script'` (React 19.3 supports
   Trusted Types) and `freezePrototype: true` (Tauri config). Try Trusted Types in step 6; if a
   dependency breaks, record the reason and leave it out until the dependency is replaced — do not
   weaken `script-src` to compensate.

**The dev/release divergence is itself a test:** a Playwright test loads the packaged build and fails
if any CSP violation fires (a document-level `securitypolicyviolation` listener is installed by a
bootstrap script — the only inline script, and it carries Tauri's hash/nonce), and asserts the parsed
policy contains no `data:`/`blob:` in `script-src` and no `unsafe-eval`.

### 5.7 Dev loop

Two servers, one menu: `pnpm dev` (Vite only, browser at `http://localhost:1420`, `invoke` mocked via
`mockIPC` from contract fixtures — the fastest loop, no Rust rebuild) and `pnpm tauri dev` (real shell,
real engine, HMR over the Vite websocket, Rust rebuild on `src-tauri` change). Gate G-11 (view edit →
visible ≤1 s) is measured on `pnpm tauri dev` on both OSes, because that is the loop the team lives in.
Rust rebuild latency for `src-tauri` is accepted as a step-6 fact (incremental `tauri` builds are
tens of seconds; the engine is a separate binary and does not rebuild for UI work).

---

## 6. CodeMirror 6 (step 7): packages, a11y, bidi, IME, performance, diff, LSP seam

### 6.1 Decision

**CodeMirror 6, MIT, the package set pinned in §2.1.** This confirms the UI decision (§4) and
architecture §4.1 E1/E2 rather than re-litigating them; what this section adds is the exact package
set, the CSP interaction, the performance tier policy, the diff/merge configuration and the LSP seam.
CM6 owns the document, rope, layout, IME, bidi, multi-cursor, folds, search and Lezer parsing in the
webview; `codedon-document` owns only what crosses the process boundary (position mapping, encoding,
save/conflict, merge inputs — architecture E1.2/E1.3/E4).

### 6.2 Accessibility

- The project's own feature list states the property gate R8 needs: **"Works well with screen readers
  and keyboard-only users"**, and **"Bidirectional Text: support mixing of right-to-left and
  left-to-right text"** `[PAIR codemirror.net, Features]`.
- The editing surface is a real `contenteditable` DOM element, not a canvas, so the accessibility tree
  is the browser's normal editable-text tree; WKWebView/WebView2 expose it to NSAccessibility/UIA
  through the webview bridge (this is exactly what Monaco's paged-text mode replaces, and why CM6 is
  preferred).
- **Announcements** are first-class: `EditorView.announce` is a `StateEffect<string>` that puts text
  in a visually hidden `aria-live="polite"` element, "used to describe effects that are visually
  obvious but may not be noticed by screen reader users (such as moving to the next search match)"
  `[VERIFIED codemirror.net/docs/ref]`. Step 7 must use it for: search next/previous result and
  result count, go-to-line, diagnostic count changes, conflict/merge hunk navigation, and "file
  reloaded" (never a silent content swap).
- **Names and attributes** are configurable: `EditorView.contentAttributes` (the editable element) and
  `EditorView.editorAttributes` (the wrapper) take a `Facet<Object>`; step 7 sets
  `aria-label`/`aria-describedby` (editor name + file path + dirty state) and `role` only where CM6
  needs it. Do not override `role=textbox` semantics.
- **Keyboard-only completeness** is a checklist item in the step-7 gate: every action reachable without
  a pointer (open, save, find/replace, next/prev diagnostic, go to line, fold, multi-cursor add,
  comment toggle, rename, accept completion), and the palette is the universal fallback.
- **Screen-reader acceptance scripts are manual and recorded** (§8.3): CM6 passing axe and aria
  snapshots proves the DOM shape, not that NVDA can edit a line. That distinction is the whole of
  gates G-6 and step 7's "NVDA/VoiceOver text editing pass a written acceptance script" — the two
  tests the old editor never had.

### 6.3 Bidi (RTL)

- `EditorView.bidiSpans(line: Line): readonly BidiSpan[]` returns the line's bidirectional structure
  in visual order (rightmost spans first for RTL), and the editor maps caret/selection between logical
  text and visual position internally `[VERIFIED codemirror.net/docs/ref]`.
- Step 7's test (gate G-5) is behavioural, not API-shaped: a fixture with mixed Arabic/Hebrew/English
  lines; for logical column N, the caret's client rectangle must land inside the expected visual span;
  selections must paint correctly in both directions; `bidiSpans` is used by the test harness to
  compute expected spans (not by product code).
- Mixed-direction *files* (an RTL line inside an LTR document) are the stress case; CM6 handles
  direction per line. Add a `direction` setting in the editor config (auto/ltr/rtl) as a user
  preference only if a real need appears; default auto.

### 6.4 IME (R4)

- CM6 composes through the contenteditable element's native composition events; the browser owns the
  candidate window and marked text, which is the correct architecture on both OSes (the webview hosts
  the OS IME: IMM32/TSF via WebView2 on Windows, NSTextInputClient via WKWebView on macOS).
- The failure modes to test are the platform ones, not CM6's: candidate window position at the caret
  for multiline documents, `compositionstart/update/end` ordering, one undo step per committed
  composition, `keydown` during composition not being interpreted as a keybinding (`EditorView`
  already defers to composition; our keymap must not intercept while the view is composing), and IME
  + multi-cursor (composition applies to the primary selection only — assert secondary carets are
  untouched and no text is duplicated).
- Gate G-4: Japanese, Chinese and Korean composition on both OSes, recorded as an event trace plus a
  short screen capture; one undo step; candidate window at the caret. This is falsifier F2 (if IME
  cannot reach parity in the webview, the shell decision is in question).

### 6.5 Multi-cursor, rectangular selection, search, folding

- CM6 built-ins: `EditorSelection.cursor` lists, `drawSelection`, `rectangularSelection`,
  `crosshairCursor`, `dropCursor`; `@codemirror/commands` supplies `selectNextOccurrence`,
  `addCursorAbove/Below`, `selectLine`, etc. Gate G-3: 1,000 carets, one typed character, one undo
  step, no dropped frames; overlapping/shared-line carets and box selection on CRLF and CJK content.
- Search: `@codemirror/search` panel + `searchKeymap` + `highlightSelectionMatches`; workspace search is
  the engine's (`/v1/search`, step 8) and results jump into the editor through the same `Position`
  mapping as LSP. Announce result counts via `EditorView.announce` (§6.2).
- Folding/indentation/brackets come from `@codemirror/language` + the language pack; no custom parser.

### 6.6 Diff and merge: engine computes, CM6 renders

Architecture E1.2 decides the split: **three-way merge is computed in Rust (`similar`) from base/disk/
editor** and returned as hunks; CM6 renders them. Two rendering modes:

| mode | API | use |
| --- | --- | --- |
| inline conflict/change view | `unifiedMergeView({original, highlightChanges, gutter, syntaxHighlightDeletions, diffConfig})` | the default for "file changed on disk while you were editing" and for agent-edit review in the editor |
| side-by-side | `MergeView` (two editors) | the explicit "compare" surface and the merge-conflict resolution screen |

**The performance trap is `scanLimit`.** The merge view sets `diffConfig.scanLimit` to **500 lines by
default** `[VERIFIED codemirror.net/docs/ref: "By default, the merge view sets scanLimit to 500"]`;
beyond it the diff is approximate/one-sided, and community threads show both the incorrect-diff symptom
and that raising it is the fix (with the cost moving to the main thread)
`[PAIR discuss.codemirror.net "incorrect diff for large files in merge view"]`. Policy:

1. Product diffs (agent edits, VCS review, conflict hunks) are computed **in Rust** (`similar`, which
   is already a workspace dependency) and rendered as decorations — CM6's diff is a *view*, not the
   source of truth. This also gives one diff engine for the review UI and the editor.
2. `MergeView`/`unifiedMergeView` are used for interactive conflict resolution on bounded inputs;
   `scanLimit` is raised explicitly (e.g. 16,000) and if the file is beyond the interactive budget the
   UI falls back to "review the hunks in the diff panel" rather than freezing.
3. A test asserts that a 10k-line, 200-hunk diff renders without a long task >100 ms, and that the
   editor never blocks on diff computation during typing.

### 6.7 Performance tiers (R1, R2, E4) and what step 7 must prove

Architecture E4 defines three tiers; step 7 implements T1/T2 and defers T3 to the viewer work (§14 of
the architecture says the read-only viewer is not on the critical path). The mechanism inside CM6:

- **T1 normal** (≤8 MiB and ≤400k lines): full extensions. CM6 views only the visible lines, so
  per-keystroke layout cost is independent of document length; the parts that still scale are Lezer
  parsing (incremental, idled), whole-file decorations, folding and search indexing.
- **T2 degraded** (8–64 MiB or >400k lines): a `Compartment` reconfigure swaps out
  `foldGutter`/whole-document decorations/heavy language extensions and shows the status-bar note
  "large file: syntax features limited". Line numbers and basic editing stay.
- **T3 viewer** (>64 MiB): engine-streamed bounded window, plain text, no CM6 (or CM6 in read-only with
  no language). Not step 7.
- **Measured baseline** (`[MEASURED §13]`): the realistic CM6 + xterm bundle is **1,012,855 B raw /
  301,575 B gzip**; the initial route excludes it via code splitting. The step-7 gate records
  open/first-paint/keystroke/scroll numbers on the reference mid-tier hardware, not this dev box.
- **Parse stalls are a named risk** (`[PAIR discuss.codemirror.net, "syntax highlighting disappears if
  large documents are scrolled fast" — the symptom is real; CM6 exposes
  `forceParsing(view, upto, timeout)`, which must never run on the keystroke path]`). Policy: never
  force-parse on the keystroke path; let Lezer parse incrementally in idle; on a large jump (go to line
  300k) show the view immediately and parse around the viewport first.

### 6.8 LSP seam: engine is the client, CM6 is the renderer

Architecture E5 decides the LSP client lives in the engine. The UI therefore implements CM6
*extensions that call the command layer*, never protocol transports:

| CM6 extension | source of data | notes |
| --- | --- | --- |
| `autocompletion({override})` | `lsp_complete(documentId, position, trigger)` command → `CompletionResult` | coalesce requests (CM6 calls per keystroke); abort in-flight via `AbortSignal`; map server `textEdit` to `Completion.apply` ranges; `validFor` from the request's prefix |
| `linter(...)` | `lsp_diagnostics` pushed as events (engine owns the server's `publishDiagnostics`) | diagnostics converted from LSP ranges to CM6 offsets **through `codedon-document`'s UTF-16 position mapping** (E1.3), never by string arithmetic in TS |
| `hoverTooltip` | `lsp_hover` command | render markdown in a React portal (RAC popover); never inject server HTML (`dangerouslySetInnerHTML` banned) |
| `showTooltip`/panels for signature help, code actions, rename preview | `lsp_*` commands | rename/code-action *apply* re-reads and writes in the engine (edit-safety rules, E5); the UI only displays a preview and calls `lsp_apply_edit(plan_id)` |
| `@codemirror/lsp-client` 6.3.1 | — | **not shipped** (a second LSP client; wrong side of the fs boundary). Only its patterns inform the adapters. |

Completion latency budget through two hops: **keystroke → list painted p95 ≤120 ms** on a warm server
on a real project (architecture E5 falsifier). If it fails, the fix is a shell-side completion cache
and prefix prefetch, never moving the LSP client into TS.

### 6.9 Language coverage: Lezer first, legacy StreamLanguage second

R13 asks for 80+ languages. The stack provides it in two layers, both MIT:

- **`@codemirror/lang-*`** (Lezer grammars, incremental + structure-aware): javascript/typescript,
  python, rust, json, markdown, html, css, cpp, java, go, sql, xml, php, yaml and the rest of the
  official set — the Tier-1 shipped set for step 7.
- **`@codemirror/language-data` 6.5.2** dynamically imports per-language loaders (including
  `@codemirror/legacy-modes` StreamLanguage modes) for the long tail (~120 languages), so the initial
  bundle carries no grammar it does not need.
- **`@codemirror/legacy-modes` 6.5.5** covers languages without a Lezer grammar; those get
  highlighting and bracket matching but not incremental structure. That is an acceptable staged
  answer; architecture E2's falsifier (a required language with no Lezer grammar *and* no reasonable
  tree-sitter grammar gets a contained WASM bridge) does not fire for step 7's set.

### 6.10 Rejected alternatives (editor)

- **Monaco 0.58.0 (MIT).** Much larger bundle and worker/loader complexity in a Tauri webview; its
  accessibility strategy is "paging the text" in a screen-reader mode `[PAIR Monaco Accessibility
  Guide]`, a different (and for editing, weaker) model than a real editable tree; its diff editor is
  excellent, but we compute diffs in Rust anyway. Kept as the pre-approved fallback **only for the
  diff/merge surface** if CM6 merge fails its performance gate — not for the main editor.
- **Zed's text stack / GPUI editor.** Native, GPL-3.0 application, not embeddable in a webview; using
  it would mean adopting the shell the UI decision rejected. Out.
- **CodeMirror 5.** No bidi API, no modern accessibility model, maintenance mode. Out.
- **A Rust rope/editor rendered to canvas** (the pre-decision plan). Re-opens bidi and a11y as
  research and creates a second text model that can drift from the editor's — rejected in architecture
  E1 and not revisited.
- **`@replit/codemirror-vim` 6.4.0** (MIT) — not rejected, just not step 7: a Vim keymap is a later
  feature decision, and CM6's keymap layering makes it additive.

### 6.11 CodeMirror risks

- **Bidi caret edge cases** are the most likely correctness bug in the whole editor (logical/visual
  selection across direction boundaries). Mitigation: gate G-5 fixtures written *before* the feature;
  property tests for round-trips live in Rust (position mapping) and TS (span assertions).
- **IME on WKWebView** is the second (candidate window placement in long lines, composition across
  line wraps). Mitigation: gate G-4 recorded on real macOS, not only in Playwright WebKit.
- **Large-file memory** (CM6 holds the whole document in the webview; 64 MiB T2 is a webview memory
  event). Mitigation: tiers + heap measurement in the gate + the T3 viewer path.
- **CSP style nonce** (§5.6) can silently break editor styles in a packaged build while dev looks fine
  — the packaged-build CSP test is the mitigation.
- **Lezer grammar churn** for fast-moving languages: pin each `@codemirror/lang-*` exactly and record
  upgrades like Rust deps.

---

## 7. xterm.js 6 (step 9 prep): the terminal renderer

Step 9 builds the terminal, but step 6 must pin the renderer and design the IPC channel around it,
because the terminal is the largest byte stream in the product (architecture R2b) and a wrong IPC
choice at step 6 is a rewrite at step 9.

### 7.1 Decision

**`@xterm/xterm` 6.0.0 + addons (webgl 0.19.0, fit 0.11.0, search 0.16.0, web-links 0.12.0,
unicode11 0.9.0, serialize 0.14.0), plus `@xterm/headless` 6.0.0 for tests.** MIT, same as before.
The terminal daemon, PTY and VT snapshot policy stay in `codedon-terminald` (architecture §5.1);
xterm.js is only the renderer and the input surface.

**Package-name note:** the maintained package is scoped. `xterm` on npm is still at **5.3.0**; all
6.x releases are published as **`@xterm/xterm`** (and `@xterm/addon-*`). A step-6 install that writes
`"xterm": "6.x"` will fail or silently pin the legacy line — this is a real trap, recorded.

### 7.2 What 6.0.0 changed that matters here

Released 2025-12-22; still the current major on 2026-12-02 (next is `6.1.0-beta`). From the release
notes `[PAIR github.com/xtermjs/xterm.js/releases 6.0.0]`, the changes relevant to an IDE:

- **Synchronized output (DEC mode 2026)** — a TUI can mark a frame as atomic, so xterm renders it in
  one paint instead of tearing through partial updates. This is the biggest perceived-quality
  improvement for agentic CLIs, which emit heavily and redraw.
- **ESM build via esbuild** — imports cleanly under Vite 8/Rolldown; no CJS interop shims.
- **ANSI OSC 52** (clipboard), **detailed ligatures/variants**, **`reflowCursorLine`**,
  **`onWriteParsed`**, **overview-ruler/scrollbar rework** (VS Code base/platform integration), and a
  **progress addon** (new in 6.0) for terminal progress reporting.
- **Breaking changes to plan for:** the alt→ctrl+arrow key hack was removed (the embedder must add
  keybindings if Alt arrows should map to Ctrl arrows), deprecated `windowsMode` and
  `fastScrollModifier` were removed, `overviewRulerWidth` moved under `overviewRuler`, and the
  viewport/scrollbar behaves differently. Step 9 must pin these in a keybinding table test.

### 7.3 Accessibility

The option that gate R10 names is still present in 6.0.0's typings, with the exact sentence the UI
decision cited:

> "Whether screen reader support is enabled. When on this will expose supporting elements in the DOM to
> support NVDA on Windows and VoiceOver on macOS."
> `[VERIFIED @xterm/xterm@6.0.0 typings/xterm.d.ts, `screenReaderMode?: boolean`]`

Consequences and limits:

- `screenReaderMode: true` is **on by default in codedon** (cost: extra DOM and a slower renderer
  path; accessibility is a procurement gate, not an option). The option adds supporting DOM to expose
  the grid to AT; whether the WebGL renderer can remain active with it, and what the performance cost
  is, must be verified in step 9 on both OSes `[UNVERIFIED — step 9; the mode is the gate, not the
  renderer choice]`, so renderer selection is a settings toggle with an explicit "heavier" note.
- New output is announced through the screen-reader live region; the terminal must not also announce
  every line through our own `announce` (double speech). Policy: xterm owns terminal announcements;
  CM6/RAC own editor/chrome announcements.
- Grid reading is inherently verbose; the acceptance script (R10, G-8) asks the reader to find a
  command's output and navigate it, and records what NVDA/VoiceOver actually say — not "the DOM has
  aria attributes".
- `@xterm/headless` lets step 9 unit-test the *content* (bytes → grid/serialized text) without a
  browser; it does **not** test the a11y DOM, which is why the manual script exists.

### 7.4 Unicode and width

- `ITerminalOptions.unicode` is `IUnicodeHandling` (experimental) with `unicode.register` for version
  providers; the **Unicode11 addon** (`@xterm/addon-unicode11` 0.9.0) registers the Unicode 11 width
  tables and is the shipped default for correct emoji/CJK width `[VERIFIED xterm.d.ts + addon
  versions]`. `allowProposedApi: true` is set **only in tests**, never in the product.
- `screenReaderMode` + Unicode11 + CJK/emoji columns is a step-9 acceptance case: wide characters must
  occupy two cells in the grid and read correctly.

### 7.5 Performance and input latency

Targets are step-9 gates (architecture §14 step 9): **≥10 MB/s sustained through the Tauri IPC path**,
**60 fps at 200×60**, and **input latency unaffected** by output load. Design decisions from this pass:

- **Raw `Channel<InvokeResponseBody>` frames** (§3.4), 64 KiB chunks, coalesced by the shell to
  ≤60 flushes/s; the daemon's binary-v1 frames are forwarded, not re-encoded as JSON.
- **WebGL addon** for the normal path (`@xterm/addon-webgl` 0.19.0, published with 6.0.0); handle
  `webglcontextlost` by falling back to the DOM renderer with a visible (non-blocking) notice.
- **DEC 2026** means fewer frames per visual update; do not defeat it by splitting writes inside the
  shell.
- **Input** goes webview → invoke (`terminal_input`) → shell → daemon; the path must be a single round
  trip per keystroke with no debounce. Measure p95 keystroke → echo on both OSes.
- **Backpressure** is ours: a bounded per-pane channel with typed drop + resync (`terminal_resync`
  asks the daemon for a grid snapshot) rather than unbounded memory — the same failure shape as the
  engine's SSE ring gaps.

### 7.6 Alternatives (and why not)

- **libghostty-vt / ghostty-vt (WASM or Rust).** Ghostty now exposes a reusable terminal engine (MIT; a
  browser WASM build under 1 MiB; official Rust bindings `ghostty-vt 0.9.0` / `libghostty-vt 0.2.2`
  published 2026-09/11). But it is a **VT parser + grid**, not a renderer: adopting it means writing
  the renderer, selection model, scrollback UI, IME host, link handling, search and the accessibility
  bridge (the `screenReaderMode` equivalent) ourselves. That is precisely the work xterm.js has
  already done and tested with NVDA/VoiceOver. **Rejected for the renderer**; recorded as the named
  alternative if xterm.js fails the step-9 a11y or latency gate. (For `terminald`'s headless VT grid
  the architecture already considered libghostty-vt and chose `alacritty_terminal`; that decision is
  step 9's to re-check now that official bindings exist — not this step's.)
- **VS Code's terminal implementation.** Not a consumable library; it is welded to the VS Code
  workbench. Using it would mean adopting the UI framework the UI decision rejected.
- **`node-pty` + a custom canvas renderer in the webview.** Rejected: a canvas grid has no
  accessibility tree, which is the R10 failure mode.
- **The old `xterm` 5.x package.** Legacy name; 6.0's synchronized output and ESM are worth having, and
  starting on 5.x schedules a migration for no benefit.

### 7.7 xterm risks

- **WebGL context loss** under driver resets/remote desktop — the fallback path must be tested (force
  `webglcontextlost` in a test).
- **Screen-reader mode performance** on high output (extra DOM churn): the step-9 gate must measure
  with `screenReaderMode: true` and 10k lines/s, not only the WebGL path.
- **6.0 keybinding removals** (alt/ctrl arrow) are a real behavioural regression if not reimplemented
  — the release notes say so explicitly.
- **Package-name drift** (`xterm` vs `@xterm/xterm`) is a build-time trap; a CI check asserts the
  dependency graph contains no `xterm` package.

---

## 8. Accessibility testing (gates G-6, G-7, R8–R11)

### 8.1 Target and policy

**WCAG 2.2 Level AA** for the app shell and editor; the terminal's live output is judged against
4.1.3 (status messages) and 1.3.1 (structure) with the documented limitation that a terminal is a text
grid. Policy is three-layered and all three are release gates:

1. **Automated** — Playwright `toMatchAriaSnapshot()` structural snapshots + `@axe-core/playwright`
   scans (zero violations on shell surfaces; documented exceptions only where a canvas-mode path
   exists, and the terminal is not one).
2. **Semi-automated** — keyboard-only journeys in Playwright (no pointer), focus-order assertions,
   live-region presence.
3. **Manual, recorded** — NVDA + Narrator (Windows) and VoiceOver (macOS) scripts in `docs/a11y/`,
   versioned with the AT and OS versions, run per release (gate G-6) and stored with the release
   receipt.

### 8.2 Playwright aria snapshots and axe

- **`expect(page).toMatchAriaSnapshot(template)`** asserts the accessibility tree against a template
  with roles, names, levels and links `[PAIR playwright.dev/docs/aria-snapshots]`. It is deterministic,
  readable in review diffs, and catches the class of regression screenshots cannot (a role lost, a
  label changed, a menu no longer announced). Step 6 creates snapshots for the shell (window chrome,
  activity bar, tree, tabs, palette, status bar); step 7 for the editor surface; step 9 for the
  terminal region.
- **`@axe-core/playwright` 4.14.1** runs axe-core in the page and fails on violations. Playwright's own
  documentation is explicit about the limit: "Automated accessibility tests can detect some common
  accessibility problems … many accessibility problems can only be discovered through manual testing"
  `[PAIR playwright.dev/docs/accessibility-testing]`. Treat axe as a floor, not a certificate.
- **Licence position:** axe-core is MPL-2.0; the architecture's written exception allows unmodified
  MPL **dev-only** dependencies. It must never appear in the installer payload; the §12.3 bundle scan
  asserts that, and the step-6 gate greps the built bundle for axe (§11).
- **Snapshot discipline:** aria snapshots are reviewed like code and updated in the same PR as the UI
  change; a snapshot regenerated without a reason is a review reject (the "golden updated in the same
  PR" smell V6/V7 guard against).

### 8.3 Screen-reader matrix and what automation cannot do

| AT | OS | what it proves | what it cannot |
| --- | --- | --- | --- |
| **NVDA** (current) | Windows 11 + WebView2 | browse/focus modes over the shell; editing a contenteditable CM6 line; terminal output via `screenReaderMode`; menus/dialogs/palette | speech quality/clarity, verbosity settings, real latency under load |
| **Narrator** | Windows 11 + WebView2 | UIA exposure, scan mode over the app, basic editing | some ARIA patterns are interpreted differently than NVDA; scan mode changes what "navigate" means |
| **VoiceOver** | macOS 15/26 + WKWebView | NSAccessibility exposure, rotor navigation, contenteditable editing, terminal live region | the WKWebView/AT bridge is the least predictable part of the stack; must be tested on hardware |

**Hard limits, stated so no gate overclaims:** automated tests read the *browser's* accessibility tree;
screen readers consume the *platform* AT bridge (UIA/NSAccessibility) and apply their own heuristics.
A green axe run and a matching aria snapshot do not prove a screen reader can complete a journey. That
is why G-6 is a recorded manual script with named AT/OS versions, and why the step-7 gate calls out
NVDA/VoiceOver text editing specifically — the two tests the previous editor never had
(architecture §14 step 7).

**Recorded script shape** (per journey): setup (OS build, AT version, app build hash), steps
(keyboard only), expected announcement(s) quoted, actual announcement(s), pass/fail, recording path.
Journeys: open a workspace; open a file; edit and save; navigate the tree; open the palette and run a
command; read the terminal output; review a diff; approve an agent action; hear a notification;
recover from an engine restart.

### 8.4 macOS: three different "WebKit"s, and the one that matters

| what | is | what it proves |
| --- | --- | --- |
| Playwright **WebKit** | a separately built WebKit (Playwright's own), not the system WKWebView | layout/JS/CSS behaviour close to Safari; **not** the app's actual webview, and not the AT bridge |
| system **WKWebView** in the packaged app | the real engine on the user's macOS | the real target — reached by the WDIO real-app suite (below), not by Playwright |
| **VoiceOver** | the AT that consumes WKWebView's NSAccessibility tree | the actual accessibility outcome — manual only |

**The macOS real-app automation that now exists.** Tauri's docs recommend `@wdio/tauri-service`
(1.5.1, MIT), which "works on Windows, Linux, and macOS" and by default runs an **embedded WebDriver
server inside your app** via `tauri-plugin-wdio-webdriver`, with `tauri-plugin-wdio` adding
`browser.tauri.execute()`, IPC mocking and log capture; it also offers an external `tauri-driver`
provider on Windows/Linux and a CrabNebula provider (paid key) on all platforms
`[PAIR v2.tauri.app/develop/tests/webdriver]`. This directly changes the repo's top risk (R1: macOS
never actually run). Rules for adopting it:

1. Both plugins are **test-only Cargo features** (`test-webdriver`), never in release builds. CI
   asserts: release `cargo metadata`/`cargo tree` has no `tauri-plugin-wdio*`; the release binary and
   installer contain no embedded WebDriver symbols/port strings; a `cfg!(debug_assertions)` guard
   refuses to start the server in a release build even if the feature were accidentally enabled.
2. The embedded server binds loopback only, in tests only, and the harness tears it down; a leaked
   server in a shipped build would be a local control surface for any process on the machine.
3. The WDIO suite is small (launch, engine-state, menu, open/save, terminal attach at step 9) and runs
   on `windows-2025`, `macos-15` and `macos-26`. Playwright remains the broad suite.
4. The "browser mode" (frontend in Chrome with `invoke` intercepted) is a fast pre-check, not a
   substitute for the real app.

**Fallback if the embedded driver proves unstable:** macOS real-app coverage degrades to a scripted
launch + screenshot + AX-tree dump via the computer-use driver (`codedon-computerd`, built in phase 2
for the product anyway) plus the recorded VoiceOver script. That is honest but weaker; it is why the
WDIO path is preferred and budgeted now.

### 8.5 WCAG mapping for the shell (what the gates actually assert)

| criterion | surface | assertion |
| --- | --- | --- |
| 2.1.1 Keyboard | everything | every action reachable keyboard-only; Playwright journey with no pointer |
| 2.4.3 Focus order / 2.4.7 focus visible | shell, palette, dialogs | focus-order snapshot; focus ring visible in screenshots and computed styles |
| 2.4.11 Focus not obscured | dialogs/palette | focused element not covered by sticky chrome |
| 1.3.1 Info and relationships | tree, tabs, status bar | aria snapshot roles/structure |
| 4.1.2 Name, role, value | all widgets | RAC/CM6 inspect + axe |
| 4.1.3 Status messages | engine state, save state, search results, terminal output | live-region assertions (announce/aria-live) |
| 1.4.3 Contrast | themes | token contrast test in both themes (light/dark) at build time |
| 2.5.7 Dragging movements | tree DnD, splitter | keyboard alternative for every drag (move/copy via menu, resize via keys) |
| 2.2.2 Pause/stop/hide | streaming agent output | never auto-scroll away from the user's position; a "pause follow" control |

---

## 9. Packaging, signing and updates (the step-6 pipeline shape, built at step 12)

Step 6 produces a runnable app, not a release; but the *shape* of the pipeline is fixed here because
the Tauri bundler and updater determine which artifacts step 6's launch tests run against, and because
architecture R13 says signing procurement starts in week 1.

### 9.1 Artifacts

| platform | primary | secondary | notes |
| --- | --- | --- | --- |
| Windows | **NSIS per-user `-setup.exe`** (`bundle.windows.nsis.installMode: "currentUser"`) | optional MSI (WiX v3, only buildable on Windows) + portable zip | NSIS is the format `tauri-plugin-updater` installs with passive progress and no elevation; WiX v3 is the enterprise secondary (the updater's MSI path is `[UNVERIFIED — confirm at step 12]`) |
| macOS | **universal `.app` in a signed DMG** (`--target universal-apple-darwin`) with the standard drag-to-Applications layout | zip for the CLI/binaries and for the updater payload (`.app.tar.gz`) | universal because macOS 26 is the last Intel-supporting release; helpers inside the bundle; `bundle.macOS.hardenedRuntime` defaults **true** `[VERIFIED config reference]` |
| both | the engine (`codedond`), `codedon-mcp`, `codedon-terminald` and the computer-use helper ship **inside** the installer/`.app` and are signed with it | — | agents spawn binaries by path; they must never need the user's `PATH` |

WebView2 distribution stays at the default **`downloadBootstrapper`** (small installer; the runtime is
part of Windows 11). `offlineInstaller` (~127 MB) and `fixedVersion` (~180 MB) are rejected for the
default channel; they exist as an enterprise request, not a plan. The CLI 2.13 NSIS uninstaller gained
`/DELETEAPPDATA` `[PAIR @tauri-apps/cli@2.13.0 release notes]` — use it in the uninstall test so
"uninstall leaves no data" is a tested claim, and document that it is destructive.

### 9.2 Windows signing

- **OV/EV code-signing certificate or Azure Trusted Signing**, with the order: sign every binary →
  build installer → sign installer → checksums → sign checksums. Tauri's built-in options are
  `certificateThumbprint`, `digestAlgorithm`, `timestampUrl` (and `tsp`), or a `signCommand` for
  Azure Key Vault / Azure Artifact Signing `[PAIR v2.tauri.app/distribute/sign/windows]`.
- Proof in the release: `Get-AuthenticodeSignature` = `Valid` on the exe **and** the installer, with
  thumbprint/issuer recorded in the receipt. SmartScreen reputation is earned over time; an unsigned
  build is a warning plus a `::warning::`, and the release job refuses to publish a channel declared
  signed without that proof (architecture §9.5).
- The MSI, when built, is signed after `candle`/`light` but must embed already-signed binaries — the
  order above is the only one that produces a valid chain.

### 9.3 macOS signing and notarization

- **Developer ID Application** identity; `signingIdentity`/`APPLE_SIGNING_IDENTITY`; certificate
  exported as base64 into `APPLE_CERTIFICATE` + `APPLE_CERTIFICATE_PASSWORD` + `KEYCHAIN_PASSWORD` for
  CI `[PAIR v2.tauri.app/distribute/sign/macos]`.
- **Notarization credentials**: `APPLE_ID` + `APPLE_PASSWORD` (app-specific) + `APPLE_TEAM_ID`, or the
  App Store Connect API key path (`APPLE_API_ISSUER`, `APPLE_API_KEY`, `APPLE_API_KEY_PATH`)
  `[PAIR same page]`. Prefer the API key: it is revocable without touching the Apple ID password.
- Order: sign helpers → frameworks → `.app` (inside-out) → notarize → **staple** → build DMG → sign
  DMG → notarize + staple DMG. Proof: `codesign --verify --deep --strict`, `spctl -a -vv`,
  `stapler validate` on both the `.app` and the `.dmg`, recorded in the release receipt.
- **TCC is a product surface, not a build detail.** Only the computer-use helper asks for
  Accessibility and Screen Recording; the app itself asks for neither. Updating the app must keep the
  helper's code identity stable (same bundle id + Team ID) or users re-grant permissions on every
  update — a documented consequence and a test in phase 2.
- CI runners: `macos-15` and `macos-26` (arm64) for the gates; a single universal build needs both
  SDK slices, which the Tauri CLI handles on one machine. One Intel Mac on a desk is required by
  architecture R1 regardless of CI.

### 9.4 Updater: minisign **and** platform signature

`tauri-plugin-updater` 2.14.1 depends on `minisign-verify ^0.3`
`[VERIFIED crates.io dependency list 2026-12-02]`; keys are generated with
`tauri signer generate -w ~/.tauri/codedon.key` and supplied to the build as
`TAURI_SIGNING_PRIVATE_KEY` (+`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`); `.env` files are not read
`[PAIR v2.tauri.app/plugin/updater]`. With `bundle.createUpdaterArtifacts: true` the bundle emits the
updater artifact **and its `.sig`** (`*-setup.exe.sig`, `*.msi.sig`, `*.app.tar.gz.sig`); the
`v1Compatible` value is legacy and slated for removal in v3 — start on the v2 format.

The product's rule (architecture L3, kept): **two checks, both required.**

1. The plugin verifies the **minisign signature** over the update artifact (integrity + publisher
   identity against a key held in the release environment).
2. `codedon-platform` verifies the **platform signature** of the downloaded artifact — `WinVerifyTrust`
   plus the signer subject/publisher on Windows, `SecStaticCodeCheckValidity` against the expected Team
   ID plus the notarization ticket on macOS. SHA-256 alone is integrity, not authenticity.

Behaviour: `installMode: "passive"` on Windows (Tauri's default: small progress window, no interaction
`[PAIR updater guide]`); stage into `<data-dir>/update/<version>/`, verify both signatures, install and
relaunch; on failure restore `<data-dir>/update/previous/` and report the reason; keep exactly one
previous version. TLS is enforced (`dangerousInsecureTransportProtocol` never set). Channels `stable`
and `nightly`, both signed the same way; no silent forced update; restart is **gated on idleness**
(architecture §2.4): an update downloaded mid-agent-turn waits until work is quiescent, with the reason
shown.

### 9.5 What step 6 must already get right for packaging

- The app's bundle identifier, product name, icons (`icon-ico`/`icon-png` features) and version are
  set from one source; version comes from the workspace, not a second hand-edited file.
- `src-tauri/tauri.conf.json` has `csp`, `devCsp`, `withGlobalTauri: false`,
  `app.security.freezePrototype: true`, `bundle.createUpdaterArtifacts: true`, and per-OS bundle config.
- The shell can run **unsigned** locally and in PR CI with a visible warning; the signed/notarized path
  is a release job with secrets — never a fake signature.
- A `pnpm tauri build` on a clean VM produces the NSIS installer and a DMG that install, launch and
  reach `ready` (this is the step-6 packaging smoke; full signing proof is step 12).
- `webviewInstallMode` and `minimumWebview2Version` are documented in the app's doctor/support bundle.

---

## 10. UI architecture: view-models, command layer, generated bindings, token boundary

### 10.1 Layers and the one rule that makes the fallback cheap

```
apps/codedon/
  index.html                     entry only
  src/
    main.tsx                     React root; mounts providers; no product logic
    components/                  React + RAC only (see §4.6); no Tauri imports, no invoke, no DOM APIs
    lib/
      api/                       typed command wrappers + generated bindings + event schema  ← the only @tauri-apps/api importer
      model/                     framework-free view-models/reducers (UiAction, stores, selectors)  ← no React/DOM
      platform/                  the ONLY place webview-engine differences may branch (§9.1 of the UI decision)
    styles/                      tokens, themes, global CSS (self-hosted)
  src-tauri/
    src/main.rs, lib.rs          app builder, plugins (Rust only), menu model, single instance
    src/engine/                  EngineClient (token in memory), supervision/restart state machine, SSE client
    src/commands/                thin typed proxies; one module per domain; no domain rules
    build.rs                     AppManifest::commands, capabilities
    capabilities/main.json       the single capability for the main window
  tests/                         Vitest (unit/component), Playwright (browser), wdio (real app)
```

**The rule:** `src/lib/**` and `src-tauri/src/commands/**` are thin, testable, and framework-free;
`src/components/**` renders. No product rule may exist in both languages, and no rule may exist only in
TypeScript if it can affect persisted state or the fs (architecture W1 rule 6, E7, V1). The lint
boundaries in §5.4 enforce the direction; the Rune fallback's cheapness (UI decision §6.2) depends on
it.

### 10.2 The command layer

- **One discriminated union, `UiAction`**, is the only way a user intent enters the system
  (114 actions in the old repo proved the shape). Menus, keybindings, palette, buttons and engine
  events all dispatch `UiAction`s to a reducer/store; the store decides whether an action needs the
  engine, local UI state, or nothing.
- **Commands are explicit, typed and few.** The step-6 surface is small (`engine_health`,
  `workspace_*`, `settings_*`, `window_*`, `menu_*`, `app_*`, plus stubs for `terminal_*`,
  `fs_*`, `lsp_*` that step 9/8 fill). Each has: a Rust handler, a `tauri::command` attribute, a
  `ts-rs` argument/return type in `codedon-api` (or a small shell-local type), a TS wrapper in
  `lib/api/`, a contract fixture and a Vitest test with `mockIPC`.
- **No cancellation in `invoke`.** Tauri commands cannot be cancelled from JS; long operations take an
  explicit request id and a `*_cancel` command, and every command declares an idempotency key where
  retries are possible. This is a step-6 design rule, not a per-feature decision.
- **Error mapping is mechanical.** The engine's closed `ErrorCode` vocabulary is projected to HTTP
  status and wrapped by the shell in the same envelope; the TS layer exposes a typed
  `ApiError { code, message, retryable, details? }`. Unknown codes fail a test (a new engine code must
  be added to the contract first).
- **Loading/refresh is a view-model concern** with an explicit staleness rule (architecture E7
  falsifier: if a shell hop dominates a keystroke-scoped action, coalesce or cache in the view-model —
  never move the rule to TS).

### 10.3 Generated bindings: ts-rs 12 + `command_metadata!`, and the drift gate

The architecture (E7, W2, V2) requires one source of truth and a CI drift check. Concretely:

1. **Types** derive `ts_rs::TS` in `codedon-api` (and shell-local command payload types), with
   `#[ts(export_to = "…")]` and a uniform `Option<T>` → `T | null` policy (or `#[ts(optional)]` where
   the wire truly omits the field — pick one and test it).
2. **Export** happens in a `cargo test -p codedon-api export_bindings` (ts-rs generates a test per
   `#[ts(export)]` type that writes the file) into
   `apps/codedon/src/lib/api/generated/`; `TS_RS_EXPORT_DIR` makes the destination explicit.
3. **Command signatures** are checked against `tauri::command_metadata!(cmd)` inside a Rust test: the
   macro returns name, docs and **argument names** `[VERIFIED docs.rs tauri 2.13.0]`, and the test
   asserts they equal the checked-in TS command registry (name + argument keys). This is why 2.13 is
   the floor: without it the argument-name check is hand-maintained.
4. **CI drift gate:** `cargo test -p codedon-api export_bindings && git diff --exit-code
   apps/codedon/src/lib/api/generated` plus the command-registry test. A Rust type change without a
   regenerated binding fails.
5. **Contract goldens still rule the shapes:** `contract/v1` fixtures drive (a) the Rust router test,
   (b) the Vitest mock at `mockIPC`, and (c) a schema-diff job (architecture V2). Bindings prove *types*;
   goldens prove *values*.
6. **Rejected:** `tauri-specta`/`specta` 2.0.0-rc (RC dependency), `typeshare` (separate CLI pass), a
   hand-maintained TS client (§2.2, E46).

### 10.4 The engine token never enters JavaScript

The boundary is only real if it is tested, so step 6 ships tests that fail if it leaks:

- The shell reads `<data-dir>/engine.json` and `engine.token` in Rust; the token lives in a
  `secrecy::SecretString`-style wrapper (or a zeroize-on-drop newtype) inside `EngineClient`; no
  command returns it, no log line prints it, no error detail includes it.
- The webview has **no fetch** path to the engine: `connect-src` allows only `ipc:`/`http://ipc.localhost`
  (§5.6), and the engine's own security model expects **no `Origin` header** from the shell (§2.3).
- Tests: (a) grep the built webview bundle and source maps for `engine.token`/`engine.json`/the token
  format; (b) a runtime assertion that no `window`-reachable object contains a 64-hex token; (c) a Rust
  test enumerating the command registry and failing if any return type contains the token type; (d) the
  step-6 gate's Playwright run attempts a `fetch('http://127.0.0.1:<port>/v1/health')` from the page and
  asserts it is blocked by CSP and/or the engine's Host/Origin rules.
- The shell's engine client is the only thing that can restart the engine, and it is also the only
  component that can be tricked by the webview — so its command surface is the *typed proxy*, never a
  generic "call this URL" escape hatch.

### 10.5 State, events and the restart state machine

- The shell holds a `ConnectionState ∈ {connecting, ready, restarting, failed}` (the step-6 gate's
  observable), driven by health checks + SSE liveness + spawn results. Backoff 1, 2, 4, 8, 16, 30 s
  cap; five failures in 60 s → `failed`, one dialog with the log path, last 20 stderr lines and a
  **Copy diagnostics** button (architecture §2.4). No silent loop.
- Engine SSE is consumed in Rust (reconnect + `Last-Event-ID` + gap classification already specified
  in step-5 §9), and forwarded to the webview as `Channel<ApiEvent>` (§3.4). The UI reducer applies
  events and **renders gaps honestly** ("events were missed; refreshing…"), never pretends continuity.
- The editor buffer never crosses the IPC hop on the keystroke path: CM6 owns it locally; saves are
  explicit/debounced commands with the E1.2 stamp protocol; the engine is the on-disk authority.

### 10.6 Capabilities file (the single window)

`src-tauri/capabilities/main.json` grants, by identifier, only: the app's own command allowlist
(generated by `AppManifest::commands`), and `core:event:allow-listen`/`allow-unlisten` for the event
channel. It references **no plugin permission**. `build.rs` sets the manifest; `build.removeUnusedCommands`
prunes anything not referenced. The file is generated/checked in CI (the app manifest list and the
capability list must agree; a test parses both).

### 10.7 Test strategy (summary — the layers are in §5.5, the gates in §11–§12)

The pyramid is inverted on purpose for an agent-built codebase: **most tests are on pure view-models
and Rust contracts**, the browser layer covers integration and accessibility, and the real-app layer is
small and slow. Every UI feature ships with: a reducer test, a component test (roles + keyboard), a
Playwright journey (mocked invoke from contract fixtures, aria snapshot, axe), and — for anything
native — a WDIO case. Performance budgets live in §12 (step 7) and the architecture's V8.

---

## 11. Step-6 gate (what must be proven before step 7 starts)

The architecture's step-6 gate is the baseline; these are its measurable form plus the additions this
research shows are needed to de-risk step 7/9. **All on Windows 11 and macOS 15+**, on the reference
mid-tier hardware where a threshold says "measured".

| # | gate | threshold / evidence |
| --- | --- | --- |
| G6-1 | App launches on both OSes and shows connection state | visible state machine `connecting → ready`; screenshot + test id on both OSes |
| G6-2 | Engine kill mid-run | UI moves `ready → restarting → ready`, window survives, backoff observed, crash-loop stop after 5/60 s shows the dialog with log path + Copy diagnostics; recorded trace |
| G6-3 | Bindings drift | change a Rust type without regenerating → `git diff --exit-code` gate fails; command argument-name check fails when a `tauri::command` arg is renamed |
| G6-4 | Renderer suite | Playwright (Chromium + WebKit) runs the shell with `invoke` mocked from contract fixtures: aria snapshot on the shell, axe zero violations, keyboard-only journey of the 10 core actions |
| G6-5 | Licence gate | `pnpm licenses list --prod` passes the allowlist; `cargo deny` unchanged/passing; `THIRD_PARTY-WEB.md` generated and drift-free; **axe absent from the built bundle**; no `xterm` (unscoped) package in the graph |
| G6-6 | IPC harness (the early step-9 de-risk) | raw `Channel<InvokeResponseBody>` measured: 4 MiB payload p95 ≤100 ms, 64 KiB chunks sustained ≥100 MB/s, ordering preserved, explicit end-of-stream observed, and a **negative test** that `Channel<Vec<u8>>` is not used anywhere (type/lint check); invoke round-trip p95 ≤5 ms for a 1 KiB JSON payload |
| G6-7 | Packaged-build CSP | zero `securitypolicyviolation` events on shell surfaces after walking the UI; parsed policy has no `data:`/`blob:` in `script-src`, no `unsafe-eval`; CM6 mounts under the release nonce (or the documented fallback is recorded and gated); dev/prod CSP split verified |
| G6-8 | Command allowlist is enforced | a command not in `AppManifest::commands` is rejected from the webview; a capability that omits it is rejected; the release build prunes unreferenced commands |
| G6-9 | Token boundary | built bundle contains no token/engine.json reference; page `fetch` to the engine port blocked by CSP; no command returns the token; Rust registry test passes |
| G6-10 | No plugin JS | dependency graph contains no `@tauri-apps/plugin-*`; the only webview Tauri package is `@tauri-apps/api` |
| G6-11 | Single instance | second launch forwards argv + a `codedon://` URL to the running instance, focuses it, and the loser exits **0**; no second engine (engine still exits 20 — step-3 test remains green) |
| G6-12 | Real-app smoke (both OSes) | WDIO + embedded provider: launch packaged app, assert `ready` in the UI, run one menu action, open/close a workspace; `macos-15`/`macos-26`+`windows-2025` jobs |
| G6-13 | Test driver cannot ship | release profile: `cargo tree` excludes `tauri-plugin-wdio*`; release binary/installer scan finds no embedded WebDriver server/port; `cfg!(debug_assertions)` guard refuses to start it |
| G6-14 | Startup and memory | cold start to interactive ≤2 s, warm ≤1 s; idle RSS ≤350 MB; **50 packaged launches** record the WKWebView first-frame distribution (no launch >3 s; the 8–80 s stall class observed in the cited harness does not reproduce) |
| G6-15 | Hot reload | view edit → visible ≤1 s on `pnpm tauri dev`, both OSes |
| G6-16 | Window state + menu model | size/position restored across relaunch; the role-based menu renders correctly on macOS (app menu) and Windows; predefined items (undo/redo/cut/copy/paste/select all/zoom/emoji) work and are routed through `UiAction` |
| G6-17 | Toolchain gates | `pnpm typecheck` (TS 6.0.3), `pnpm lint`, `pnpm test` (Vitest), `pnpm fmt:check`, `cargo fmt/clippy/test`, DAG gate, MSRV check, all green on both OS jobs |
| G6-18 | HMR/loop documented | `docs/ui-dev.md` describes the two loops and what each proves; `pnpm dev` (mock) and `pnpm tauri dev` (real) both work from a clean checkout |

**Explicitly not step 6:** signing/notarization proofs (step 12), crash reporting (step 12), updater
install/rollback (step 12), the terminal renderer (step 9), LSP panels (step 8), completion latency
(step 8), computer use (phase 2). Step 6 may *wire* the updater Rust dependency and the menu model, but
the release pipeline is step 12's gate.

---

## 12. Step-7 gate (what must be proven before step 8 starts)

The architecture's step-7 gate is the baseline; this is its measurable form. **All on Windows 11 and
macOS 15+**, recorded with numbers and stored under `docs/evidence/step7/`.

| # | gate | threshold / evidence |
| --- | --- | --- |
| G7-1 | Position mapping (Rust) | property tests over mixed ASCII/CJK/emoji/CRLF: `Position{line, utf16_col} ↔ ByteOffset ↔ CharIndex` round-trips; a surrogate-pair split is refused, not truncated; windows line endings preserved |
| G7-2 | Save/conflict matrix | `ok`, `conflict_external` (UI offers Merge / Reload (discard) / Overwrite (explicit)), `conflict_base` (UI re-reads), three-way merge hunks; **no auto-overwrite of an externally changed file; no silent reload of a dirty buffer**; each path has a test and a receipt-style log line |
| G7-3 | 50k-line document | first paint ≤300 ms; p95 keystroke→paint ≤16 ms; scroll ≥55 fps; measured on the mid-tier reference machine with the packaged app |
| G7-4 | 10 MB file | opens ≤1.5 s; no layout stall >100 ms; T2 degradation note visible; **save round-trip byte-identical (no truncation, ever)**; heap recorded |
| G7-5 | IME | Japanese + Chinese + Korean composition, both OSes: candidate window at the caret, marked text, commit/cancel, one undo step, secondary carets untouched; recorded event trace + capture |
| G7-6 | Bidi | mixed Arabic/Hebrew/English fixture: caret at logical column N lands in the expected visual span; selection paints correctly both directions; logical↔visual mapping assertions from `bidiSpans` |
| G7-7 | Multi-cursor | 1,000 carets, one edit, one undo, no dropped frames; box selection on shared lines, CRLF and CJK; ≥1,000 carets is the UI decision's R3 |
| G7-8 | Screen-reader editing | NVDA + VoiceOver complete the written edit script unaided on a real build (not Playwright WebKit); `EditorView.announce` fires for search result count, go-to-line, diagnostic count, file reload; aria snapshot + axe zero on the editor surface |
| G7-9 | Diff/merge | Rust-computed hunks rendered by `unifiedMergeView`/`MergeView`; a 10k-line/200-hunk diff renders without a long task >100 ms; `scanLimit` is set explicitly; conflict resolution applies exactly the chosen hunks |
| G7-10 | Completion through two hops (stub LSP in step 7; real in step 8) | editor adapter returns results within 120 ms p95 with the fake LSP; in-flight requests abort on a new keystroke; no whole-file scan on the keystroke path (profiler marker) |
| G7-11 | CSP with the editor mounted | packaged build with CM6 mounted: zero CSP violations, style nonce applied (or documented fallback), no CSP errors after theme change / language switch / merge view open |
| G7-12 | Bundle discipline | initial route excludes editor/terminal chunks; language packs load dynamically (bundle analysis in CI); no `@codemirror/legacy-modes` barrel import |
| G7-13 | Editor memory | 50k-line and T2 (10 MB) documents: webview heap recorded; T2 stays under the memory budget agreed with the 350 MB idle-RSS target; no leak across 100 open/close cycles |
| G7-14 | Determinism | the step-7 Vitest/Playwright suites run 20 consecutive times with zero flakes (UI decision G-12) |

**What this gate deliberately does not prove:** terminal behaviour (step 9), real LSP (step 8), the T3
read-only viewer (later), or the full 10 screen-reader journeys (G-6 spans shell + editor + terminal and
is re-run at each step; step 7 owns the editor journeys).

---

## 13. Measured summary (one place)

**Host** `[MEASURED 2026-12-02]`: Windows 11 26200, i9-12900KF (16C/24T), 68.5 GB RAM, NTFS; Node
`v26.13.0`, npm 11.13.0, pnpm 12.9.1; Vite 8.4.1 with `@rolldown/binding-win32-x64-msvc@1.3.4`.
**No Rust toolchain on PATH in this session**, so no Tauri binary could be built here; the Tauri IPC
numbers in §3.4 are cited from a reproducible third-party macOS harness, not measured locally.
**No macOS machine in this session**, so nothing in this record is a WKWebView measurement; every
macOS claim is either a config/document fact or labelled `[UNVERIFIED]`.

**Framework bundle probe** (three apps, same 50-row list+filter; production build, default minify;
gzip computed with .NET `GZipStream(Optimal)` over the emitted asset):

| build | JS raw | JS gzip | notes |
| --- | --- | --- | --- |
| Svelte 5.59.2 + `@sveltejs/vite-plugin-svelte` 7.3.2 | 45,646 | **17,791** | |
| Solid 2.0.4 + `@solidjs/web` 2.0.4 + `@solidjs/vite-plugin` 3.0.1 | 34,261 | **14,131** | first attempt with `vite-plugin-solid` 2.11.10 **failed** (`./web` not exported by solid-js 2) — ecosystem-reset evidence |
| React 19.3.1 + `@vitejs/plugin-react` 6.3.1 | 219,341 | **68,649** | |
| React 19.3.1 + `react-aria-components` 1.22.1 (`Tree`, `Menu`, `Dialog`, `Tabs`, `Toolbar`, `Virtualizer`) + `@tanstack/react-virtual` 3.14.31, 200 virtualized rows | 475,116 | **144,140** | the realistic shell baseline |

**Editor + terminal probe** (one module importing the step-7/9 set: CM6 state/view/commands/search/
language/autocomplete/lint + `lang-javascript` + the default extension stack; `@xterm/xterm` 6.0.0 +
webgl/fit/search/unicode11/serialize addons, one 1,000-line JS document initialized, `screenReaderMode:
true`): **1,012,855 B raw / 301,575 B gzip** in a single chunk. This is why §5.1 mandates route-level
code splitting and lazy language/terminal chunks; it is not the initial-route budget.

**Third-party measured facts quoted above** (reproducible harness, MIT, macOS): Tauri 2.12.5 vs
Electron 45.2.3 idle 59.5 vs 86.0 MiB all processes; 50 MiB raw `ipc::Response` 112 ms vs `Vec<u8>`
JSON 1,080 ms and 2,450 MiB page RSS; `Channel<&[u8]>` 938 ms vs `Channel<Response>` 115 ms;
`invoke()` resolved with 0 chunks in 9/9 channel calls; channel time independent of 64 KiB/1 MiB/8 MiB
chunks; WKWebView first frame stalled 8–80 s in 4/50 launches
`[PAIR michalwolinski/tauri-vs-electron-ipc-memory, repo README + runs/*.jsonl]`.

**Registry transcript** (2026-12-02): Tauri `2.13.0` (2026-11-28, MSRV 1.92, edition 2024);
`tauri-build 2.8.0`; `tauri-cli 2.13.0`; `wry 0.58.2`; `tao 0.38.0`; `tauri-bundler 2.11.0`;
plugins as pinned in §2.1; `ts-rs 12.0.1`; `typeshare-cli 1.13.4`; `tauri-specta 1.0.2` stable /
`2.0.0-rc.29`; TypeScript `7.0.2` latest / `6.0.3` 6.x latest; `typescript-eslint 8.74.0` peer
`<6.1.0`; Vite `8.4.1`; Vitest `5.1.2`; Playwright `1.65.2`; React `19.3.1`; Svelte `5.59.2`;
Solid `2.0.4`; Vue `3.5.46`; `@xterm/xterm 6.0.0` (+addons on the same 2025-12-22 release);
`@codemirror/view 6.44.2` / `state 6.7.6` / `merge 6.13.0`; `react-aria-components 1.22.1`;
`@wdio/tauri-service 1.5.1`; WebdriverIO `10.2.0`; Node LTS `26.14.0` (Lithium) and `24.23.0`
(Krypton).

---

## 14. Risks (each with a falsifier)

Ranked by probability × cost. "Falsifier" is what shows the mitigation is not working.

| # | risk | P | impact | mitigation | falsifier |
| --- | --- | --- | --- | --- | --- |
| R6-1 | **A11y widgets regress** (React/RAC used loosely: custom divs re-introduced for tree/menus, snapshots updated blindly) | medium | high (procurement gate) | RAC-only widget rule + lint ban on `role=tree`/`role=menu` in app code; aria snapshots reviewed; manual AT script per release; gate G6-4/G7-8 | a screen-reader script fails on a widget, or an aria snapshot loses a role/name with no explanation |
| R6-2 | **macOS WebKit divergence** (IME, focus rings, text metrics, AX, first-frame stalls) | high | high (half the market) | Playwright WebKit proxy + **real WKWebView via WDIO** + macOS hardware on a desk; `src/platform/` is the only branch point; §8.4; gate G6-12/G6-14 | a bug reproducible only in WKWebView; a fix requiring `-webkit-` branches in shared components; first-frame stalls recurring |
| R6-3 | **macOS startup stall** (WKWebView first frame) | medium | high (looks broken) | show-on-ready config, a splash until first frame, pre-warm in `setup`, 50-launch distribution gate; record the result | any packaged launch >3 s to first frame on the reference macOS machine |
| R6-4 | **CSP breaks the editor in packaged builds** (style nonce/hash interaction, `'unsafe-inline'` ignored once hashes exist) | medium | high (editor unusable) | `EditorView.cspNonce` wiring + packaged-build CSP test + documented fallback; §5.6/G6-7/G7-11 | a packaged build with unstyled/broken editor while dev is fine; a CSP violation console entry in release |
| R6-5 | **Raw-channel mistake re-enters** (`Channel<Vec<u8>>`, JSON arrays for terminal bytes) | medium | high (2.4 GB RSS / 8× latency) | type alias + lint + code review + the negative test in G6-6; §3.4 | a terminal/bytes path whose measured throughput is an order of magnitude below the harness baseline |
| R6-6 | **Channel backpressure** (slow consumer, ordering buffer grows unbounded) | medium | medium (memory) | bounded per-pane queue, coalescing, typed drop + resync; §3.4/§7.5 | a pane whose RSS grows without bound under sustained output; missing end-of-stream handling |
| R6-7 | **Test-only WebDriver ships** (embedded server in a release build = local control surface) | low if gated, **critical** if not | critical (security) | feature-gated plugins + release graph/scan assertion + debug guard; G6-13 | `tauri-plugin-wdio*` present in a release `cargo tree`/binary, or a listening port in a shipped build |
| R6-8 | **TypeScript 7 arrives and the toolchain cannot move** (ecosystem stuck <6.1; typed lint blocked) | medium | medium (dev velocity) | pin 6.0.3; staged 7.1 plan with dual install; §5.2 | a required tool (typescript-eslint/tsc plugin) still cannot consume 7.1 twelve months after GA, blocking the upgrade |
| R6-9 | **Tauri 2.14/3 churn** (patch breakage in a young 2.13 line; v3 migration) | medium | medium | exact pins + quarterly upgrade window with the step-6/7 suites as the gate; §3.8 | an upgrade that needs changes outside `src-tauri/` or breaks the WebDriver/CSP gates |
| R6-10 | **Windows signing procurement** (Azure Trusted Signing / EV cert lead time; SmartScreen) | medium | high (can't ship) | start in week 1; unsigned artifacts with a visible warning + `::warning::`; never a fake signature; architecture R13 | a release blocked on a certificate after everything else is ready |
| R6-11 | **Updater path differs by artifact** (NSIS passive works; MSI update path unverified; rollback) | medium | medium (trust) | NSIS primary; updater install/rollback test at step 12; both signatures; §9.4 | an update that fails to install/rollback on a clean VM; a "signed" channel without proof |
| R6-12 | **Terminal throughput through Tauri IPC** (the R2b risk, moved earlier into step 6 harness) | medium | high (terminal feel) | raw channel + 64 KiB chunking + coalescing + backpressure; measured at G6-6 before step 9 | sustained <10 MB/s or <60 fps at 200×60 in the packaged app; input latency >1 frame under load |
| R6-13 | **axe/aria snapshots overclaim** (green tests, unusable with a screen reader) | medium | high (procurement) | three-layer policy, recorded manual scripts, named AT versions; §8 | a recorded NVDA/VoiceOver journey failing while all automated gates are green |
| R6-14 | **CM6 bidi/IME defects** in the files users care about | medium | high (IDE quality) | gates G7-5/G7-6 written before the feature; property tests for mapping; real macOS IME trace | a cursor/selection bug in a non-ASCII file, or IME composition landing in the wrong place |
| R6-15 | **Large-file memory/stalls** (CM6 holds the document; 64 MiB tier) | medium | medium | tiers + T3 viewer + heap gate + parse-idle policy; §6.7 | a 10 MB file that stalls >100 ms or pushes webview RSS past budget; save truncation (never) |
| R6-16 | **Isolation-pattern omission** (a webview XSS reaches IPC) | low | high (local code exec) | four boundaries (no plugin JS, AppManifest allowlist, strict CSP, no token) + navigation denial; isolation deferred with a named re-open trigger; §3.3 | an injection finding, or a capability that does more than its command proxy |
| R6-17 | **Agent-written UI drift** (product rules creeping into TS, hand-written IPC types) | medium | medium (fallback becomes a rewrite) | boundary lint + generated bindings + drift gate + review of tests; §10 | a business rule with two implementations; a PR editing a checked-in binding by hand |
| R6-18 | **xterm 6 breakage** (removed Alt→Ctrl mapping, scrollbar rework, screen-reader perf) | medium | medium | keybinding table test; 6.0 notes in §7.2; screenReaderMode performance measured at step 9 | a terminal behaviour regression users notice; SR mode dropping frames under load |
| R6-19 | **Vite 8/Rolldown ecosystem edge** (a plugin not yet 8-ready; minifier differences) | medium | low-medium | plugin set queried for Vite 8 support; lockfile + exact pins; browser suite runs the built output | a build that differs from dev only after bundling; a plugin needing a downgrade |
| R6-20 | **Dependency supply chain** (npm/pnpm compromise, typosquat like `xterm`) | medium | high | pnpm `minimumReleaseAge`, `ignore-scripts` + allowlist, lockfile, `pnpm licenses list`, `cargo deny`/`cargo vet`, no unscoped `xterm` | a new dependency with a postinstall script; a package name that resolves to an unexpected publisher |

---

## 15. What changed since the architecture and UI documents (E40–E56)

*Numbered findings of this pass. Each is either a version/behaviour fact the governing documents could
not know (they were written before 2.13.0 and before the TS 7 GA fallout) or a decision they left open.
The proposed edits in §16 carry them into the governing documents.*

**E40 — OS and engine floors are now explicit, and macOS moves up to 15.** Windows 11 23H2+ only
(Windows 10 EOL 2025-10-14); macOS 15 Sequoia+ as `minimumSystemVersion` (Tauri's default 10.13 is
untestable in CI and would ship a 2021-era WebKit); universal macOS binary because macOS 26 is the last
Intel release; WebView2 default `downloadBootstrapper` with an explicit minimum version. (§3.2)

**E41 — Tauri is 2.13.0, not 2.12.x, and two 2.13 APIs are load-bearing for step 6.**
`tauri::command_metadata!` (name/docs/argument names for the bindings drift check) and
`tauri_build::AppManifest::commands` (auto-generated `allow-*`/`deny-*` permissions + `removeUnusedCommands`).
MSRV 1.92 (repo: 1.98/1.99, fine). `browser_accelerator_keys` and the new predefined menu items are
step-6 conveniences. Tauri 3 alpha not adopted. (§3.1, §3.8)

**E42 — The IPC streaming shape is a step-6 decision, and the obvious API is wrong.**
`Channel<Vec<u8>>` is a JSON array of numbers; only `Channel<InvokeResponseBody>` +
`InvokeResponseBody::Raw` yields an `ArrayBuffer`, measured elsewhere at 115 ms vs 938 ms for 50 MiB
(and a 2,450 MiB page for the JSON path). `invoke()` resolves before channel chunks in 9/9 measured
calls → every stream needs an explicit end. Channel ordering is guaranteed but backpressure is not;
bounded queues and typed gaps are ours. (§3.4)

**E43 — The view framework is React 19.3.1 + react-aria-components 1.22.1; Svelte 5.59.2 is the
fallback.** Measured production bundles: Svelte 17,791 B gzip, Solid 14,131 B, React 68,649 B, React+RAC
widgets 144,140 B. React is chosen on APG-complete primitives (Tree/Menu/Dialog/Tabs/Toolbar/Table/
Virtualizer) and agent/hiring corpus; the bundle delta is 51 KiB gzip against a 301.6 KiB editor+
terminal baseline and a 350 MB RSS budget. Solid 2 is rejected on ecosystem reset (new plugin package
2026-11-17, split runtime, `@solidjs/start` still on v1 peers). (§4)

**E44 — Build tooling moves to Vite 8.4.1 (Rolldown + Oxc), Node 26 LTS and pnpm 12 with a supply-chain
delay.** Vite 8 replaced esbuild+Rollup with one Rust bundler; `build.target` is set to the webview
floors (`chrome124`/`safari17.4`) so unsupported syntax fails at build; pnpm 12's `minimumReleaseAge`
was observed actively excluding same-day releases and is kept as policy; `ignore-scripts` with an
allowlist. (§5.1, §5.3)

**E45 — TypeScript is pinned to 6.0.3 because 7.0 GA has no compiler API.** TS 7.0.2 (latest) exposes
only `{version, versionMajorMinor}`; `typescript-eslint` 8.74 peers `<6.1.0`; tooling that embeds the
compiler (tsc plugins, ts-node/ts-morph, Volar-family checkers) cannot run on 7.0. Plan a 7.1 staged
migration. (§5.2)

**E46 — Bindings = ts-rs 12.0.1 + `command_metadata!` + contract goldens; specta/typeshare rejected.**
Types export under `cargo test` into `src/lib/api/generated`; a Rust test compares `command_metadata!`
names/args with the TS command registry; `git diff --exit-code` is the drift gate. `tauri-specta` 2 is
RC, `typeshare` is a second CLI pass. (§10.3)

**E47 — The strict CSP has three non-obvious requirements.** (a) CodeMirror's runtime `<style>` must
carry Tauri's release nonce via `EditorView.cspNonce`, because once `style-src` holds a hash,
`'unsafe-inline'` is ignored; (b) `script-src` must exclude `data:`/`blob:` — Tauri's nonce hardening
is void with those scheme sources (advisory GHSA-757J-XRG3-9G6P); (c) the isolation pattern is deferred
with a named re-open trigger (per-message crypto vs the terminal stream). (§3.3, §5.6)

**E48 — Accessibility testing is explicitly three-layered, with the automation limits written down.**
`toMatchAriaSnapshot` + axe are the floor; axe is MPL-2.0 **dev-only**; recorded NVDA/Narrator/VoiceOver
scripts are the gate; the browser AX tree is not the platform AT output. WCAG 2.2 AA target with a
per-surface mapping. (§8)

**E49 — macOS real-app automation now exists: `@wdio/tauri-service` + embedded WebDriver.** Tauri
documents WebdriverIO + `tauri-plugin-wdio-webdriver`/`tauri-plugin-wdio` as working on Windows, Linux
**and macOS**; this converts R1 from "manual only" to a CI job. The plugins are a local control
surface: test-only Cargo feature, excluded from release and asserted absent. (§8.4)

**E50 — The command allowlist must be machine-enforced, and the webview must have zero plugin JS.**
Tauri allows every `invoke_handler` command to every window by default; `AppManifest::commands` +
capabilities + `removeUnusedCommands` are required, not optional. `@tauri-apps/api` is the only Tauri
npm package in the webview; `fs`/`shell`/`http`/`log` plugins are not installed at all. (§3.3, §3.5,
§10.6)

**E51 — CM6 diff/merge has a 500-line default scan limit; product diffs are computed in Rust.**
`diffConfig.scanLimit` defaults to 500 in the merge view; the fix is explicit limits, and the product
uses `similar`-computed hunks rendered as decorations so CM6's diff is a view, not the engine of record.
CM6's a11y/ bidi facts (`EditorView.announce`, `bidiSpans`, `cspNonce`) are now pinned as APIs the
step-7 gate tests. (§6.2, §6.6)

**E52 — xterm.js is a scoped package at 6.0.0, and 6.0 changed the keys.** `xterm` (unscoped) is legacy
5.3.0; `@xterm/xterm@6.0.0` (2025-12-22) has synchronized output (DEC 2026), ESM, OSC 52, a scrollbar
rework, and **removed** the alt→ctrl+arrow mapping plus `windowsMode`/`fastScrollModifier`. The
`screenReaderMode` contract sentence is unchanged and on by default in codedon. (§7)

**E53 — Packaging/updater facts that shape step 6's config.** NSIS per-user primary with
`installMode: "passive"` for updates; MSI (WiX v3) secondary and updater-MSI path unverified;
`createUpdaterArtifacts: true` (v2 format), minisign via `tauri signer generate`,
`TAURI_SIGNING_PRIVATE_KEY(_PASSWORD)`; macOS notarization via Apple ID trio or App Store Connect API
key; hardened runtime default true. (§9)

**E54 — The measured budget is now concrete.** Shell (React+RAC) 144,140 B gzip; editor+terminal
301,575 B gzip; framework-only 17.8/14.1/68.6 kB gzip. Combined initial+deferred well inside the
installer/RSS gates once route-split; the risk is *startup parse*, not disk, so §5.1 mandates chunk
discipline. Third-party measured Tauri idle 59.5 MiB and WKWebView first-frame stalls inform G6-14. (§4.2,
§13)

**E55 — The UI architecture is a command layer + framework-free view-models + token boundary with
tests, not a convention.** `UiAction` dispatch, typed command proxies, `mockIPC` from contract
fixtures, `useSyncExternalStore`, boundary lint rules, restart state machine, and concrete no-token
tests (bundle grep, page fetch, return-type registry). (§10)

**E56 — The licence footprint does not grow for the shipped tree.** Rust crates and npm packages chosen
here are MIT/Apache-2.0 except `@axe-core/playwright` (MPL-2.0, dev-only, written exception
re-confirmed); the scoped `@xterm/*` packages are MIT; `THIRD_PARTY-WEB.md` becomes a required artifact
at step 6 and the installer scan asserts axe is absent. (§2.2, §11 G6-5)

---

## 16. Proposed edits to the governing documents (proposed, **not applied**)

Each is keyed to a finding above. The governing documents are the architecture record and the UI
decision; editing them is a separate deliberate act.

**To `docs/rebuild-ui-foundation.md`**

- **§0 TL;DR and §3.2/§3.4 version lines:** Tauri **2.13.0** (2026-11-28), not "2.12.x"; add "view
  framework = React 19.3.1 + react-aria-components 1.22.1 (Svelte 5 fallback)"; xterm.js as
  `@xterm/xterm` **6.0.0** (not "xterm.js" generically); Vite 8.4.1; TypeScript 6.0.3.
  (E41, E43, E44, E45, E52)
- **§4 component table:** "File tree / panels / chat" row resolves to **React Aria Components +
  `@tanstack/react-virtual`**; add a row for **state/view-model layer** ("framework-free reducers +
  `UiAction`; no state library") and a row for **terminal package name** (`@xterm/xterm`, not `xterm`).
  (E43, E50, E52)
- **§6.1 architecture sketch:** add `src/lib/api/` (generated bindings + typed command wrappers) and
  `src/lib/model/` (framework-free view-models) to the `ui/` tree; note React Aria as the widget layer.
  (E43, E46, E55)
- **§8.2 gates:** add G-13 (IPC streaming harness: raw channel throughput, explicit end-of-stream,
  backpressure), G-14 (packaged-build CSP zero violations incl. CM6 style nonce), G-15 (real-app WDIO
  smoke on Windows + macOS), and extend G-6/G-7 to name aria-snapshot + axe layering and the recorded
  AT scripts' locations. Add a note to G-10 that macOS 15+ is the floor. (E40, E42, E47, E48, E49)
- **§8.3 falsifiers:** add F7 — "a packaged build's CSP blocks editor/terminal styles or a JS-dependent
  widget while `tauri dev` is clean"; add F8 — "macOS real-app automation cannot run in CI and the
  manual AT script is the only macOS evidence". (E47, E49)
- **§9.7 pinning policy:** quarterly upgrade cadence applies to the Tauri line **and** the web stack;
  the step-6/7 suites are the upgrade gate; TypeScript stays on 6.0.x until the 7.1 toolchain plan
  (E45) is executed.

**To `docs/rebuild-core-architecture.md`**

- **§2.3 IPC:** add the streaming rules from E42 — `Channel<InvokeResponseBody>` + `Raw` for bytes
  (never `Channel<Vec<u8>>`), explicit `end`, bounded per-pane queues with typed `gap`, and the measured
  cost of the JSON path; note `invoke()` resolving before chunks.
- **§4.1 E1/E2/E3:** record CM6's a11y/bidi/CSP APIs the gate depends on (`EditorView.announce`,
  `bidiSpans`, `cspNonce`), the `scanLimit` default of 500 for merge and the "engine computes diffs"
  rule; add the tier thresholds already in E4 to the step-7 gate text.
- **§4.2 dependency table:** add `@codemirror/state/view/commands/search/language/autocomplete/lint/
  merge`, `language-data`, `legacy-modes`, `@lezer/*`; `@xterm/xterm` 6.0.0 + addons; React/RAC/
  `@tanstack/react-virtual`; Vite 8.4.1; TypeScript 6.0.3; Vitest 5.1.2; Playwright 1.65.2;
  `@wdio/tauri-service` 1.5.1 (test-only).
- **§5.4 terminal UI surface:** pin `@xterm/xterm` 6.0.0 and name the 6.0 changes that affect
  keybindings/renderer; `screenReaderMode` on by default; headless used for content tests.
- **§9.2/§9.3 platform tables:** plugins are **Rust-only** (no `@tauri-apps/plugin-*` in the webview);
  add `window-state` to the plugin list; drop `fs`/`shell`/`http`/`log` from the tree; record
  `AppManifest::commands` + `removeUnusedCommands` as the enforcement mechanism; add
  `browser_accelerator_keys`, `on_new_window` deny, navigation handler.
- **§9.5 packaging:** NSIS per-user primary with updater `installMode: "passive"`;
  `createUpdaterArtifacts: true` (v2 format); minisign keys via `tauri signer generate`; macOS
  notarization via Apple ID trio or API key; MSI updater path `[UNVERIFIED]`; add the
  `/DELETEAPPDATA` uninstall test.
- **§10 V4/V5:** add the WDIO embedded-WebDriver layer (test-only feature, macOS included) beside
  Playwright; add `mockIPC` from contract fixtures as the invoke boundary; add `@xterm/headless`.
- **§12.1/§12.1b:** replace the `ts-rs`/`typeshare` "UNVERIFIED — choose" row with **`ts-rs =12.0.1`**;
  add the npm rows and the `@axe-core/playwright` dev-only MPL exception; add `THIRD_PARTY-WEB.md` as a
  step-6 deliverable.
- **§14 steps 6–7:** replace the gate sentences with §11/§12 of this document (same intent, thresholds
  and evidence named).
- **§15 risks:** add R17 (CSP/style nonce breaks packaged editor), R18 (raw-channel misuse), R19
  (test-only WebDriver shipped), R6-3 macOS first-frame stall; cross-reference R1/R2.
- **§16 open question 6 ("Svelte 5 vs React 19"):** **resolved** — React 19.3.1 + RAC, Svelte 5.59.2
  fallback with the §4.5 trigger.

**To `docs/DECISIONS.md`:** record the framework decision, the Tauri 2.13.0 pin, the TypeScript 6.0.3
pin (with the 7.1 plan), and the React-Aria widget rule; point at this document.

---

## 17. Sources

**Registry/API transcripts (2026-12-02)** — `crates.io/api/v1/crates/<name>` and
`/api/v1/crates/<name>/<version>/dependencies`; `registry.npmjs.org/<pkg>/latest`,
`registry.npmjs.org/-/package/<pkg>/dist-tags`, `registry.npmjs.org/-/v1/search`;
`unpkg.com/<pkg>@<version>/package.json`; `nodejs.org/dist/index.json`; `docs.rs/<crate>/<version>/…`;
`bundlephobia.com/api/size` (used only as a cross-check; the figures quoted are the local builds).

**Tauri** — [2.13.0 release notes](https://v2.tauri.app/release/tauri/v2.13.0/) ·
[tauri 2.13.0 docs: `ipc::Channel` (ordering, raw payloads)](https://docs.rs/tauri/2.13.0/tauri/ipc/struct.Channel.html) ·
[`ipc::Response`](https://docs.rs/tauri/2.13.0/tauri/ipc/struct.Response.html) ·
[`command_metadata!`](https://docs.rs/tauri/2.13.0/tauri/macro.command_metadata.html) ·
[`tauri_build::AppManifest`](https://docs.rs/tauri-build/2.8.0/tauri_build/struct.AppManifest.html) ·
[CSP guide](https://v2.tauri.app/security/csp/) · [Capabilities](https://v2.tauri.app/security/capabilities/) ·
[Permissions](https://v2.tauri.app/security/permissions/) ·
[Isolation pattern](https://v2.tauri.app/concept/inter-process-communication/isolation/) ·
[Calling Rust from the frontend (channels)](https://v2.tauri.app/develop/calling-rust/) ·
[Mock Tauri APIs](https://v2.tauri.app/develop/tests/mocking/) ·
[WebDriver (WebdriverIO + `@wdio/tauri-service`, macOS)](https://v2.tauri.app/develop/tests/webdriver/) ·
[Windows installer / WebView2](https://v2.tauri.app/distribute/windows-installer/) ·
[macOS signing/notarization](https://v2.tauri.app/distribute/sign/macos/) ·
[Windows signing](https://v2.tauri.app/distribute/sign/windows/) ·
[Updater](https://v2.tauri.app/plugin/updater/) ·
[Single instance](https://v2.tauri.app/plugin/single-instance/) ·
[Config reference](https://v2.tauri.app/reference/config/) · [App size / `removeUnusedCommands`](https://v2.tauri.app/concept/size/) ·
[Tauri 3 migration](https://v3.tauri.app/start/migrate/from-tauri-2/) ·
[CSP advisory GHSA-757J-XRG3-9G6P](https://vulnerability.circl.lu/vuln/ghsa-757j-xrg3-9g6p).

**CodeMirror** — [reference: `cspNonce`, `bidiSpans`, `announce`, merge/`scanLimit`](https://codemirror.net/docs/ref/) ·
[features: accessibility, bidi](https://codemirror.net/) ·
[discuss: incorrect diff for large files in merge view](https://discuss.codemirror.net/t/incorrect-diff-for-large-files-in-merge-view/7411) ·
[discuss: syntax highlighting disappears on fast scroll of large documents](https://discuss.codemirror.net/t/syntax-highlighting-disappears-if-large-documents-are-scrolled-fast/5569).

**xterm.js** — [6.0.0 release notes](https://github.com/xtermjs/xterm.js/releases/tag/6.0.0) ·
[`@xterm/xterm@6.0.0` typings (`screenReaderMode`)](https://unpkg.com/@xterm/xterm@6.0.0/typings/xterm.d.ts) ·
[`ITerminalOptions` docs](https://xtermjs.org/docs/api/terminal/interfaces/iterminaloptions/).

**Playwright / a11y** — [aria snapshots (`toMatchAriaSnapshot`)](https://playwright.dev/docs/aria-snapshots) ·
[accessibility testing (axe, manual-testing disclaimer)](https://playwright.dev/docs/accessibility-testing) ·
[WCAG 2.2](https://www.w3.org/TR/WCAG22/).

**Frameworks/tooling** — [Vite 8 announcement (Rolldown)](https://vite.dev/blog/announcing-vite8) ·
[React 19.3 release](https://react.dev/blog/2026/09/09/react-19-3) ·
[Svelte compiler warnings (a11y)](https://svelte.dev/docs/svelte/compiler-warnings) ·
[Solid 2.0 announcement](https://www.solidjs.com/blog/solid-2-0-the-long-hold/) ·
[TypeScript 7.0 coverage](https://www.infoq.com/news/2026/08/typescript-7-released/) and the TS-7 API-gap
migration write-ups ([openreplay](https://blog.openreplay.com/upgrade-typescript-7/),
[trade-assistance](https://trade-assistance.com/blog/typescript-7-ga-staged-rollout-api-gap/)) ·
[Monaco accessibility guide](https://github.com/microsoft/monaco-editor/wiki/Monaco-Editor-Accessibility-Guide).

**Measured third-party harness** — [Tauri vs Electron: memory, start-up and IPC, measured](https://wolinski.com/blog/tauri-vs-electron-ipc-memory.html)
and [the companion repo](https://github.com/michalwolinski/tauri-vs-electron-ipc-memory) (MIT; run files
quoted in §3.4/§13).

**Prior art for the CSP nonce fix** — [zync-sh/zync commit 1bdd4a6 ("apply release style nonce"):
CodeMirror's generated `<style>` under Tauri's packaged CSP](https://github.com/zync-sh/zync/commit/1bdd4a6) ·
[opengeos/GeoLibre commit 66da673 (style-src hash makes `'unsafe-inline'` ignored)](https://github.com/opengeos/GeoLibre/commit/66da6733f67d875dd9be5d75665f7f7d7cb2e965).

**This repository** — [`../rebuild-ui-foundation.md`](../rebuild-ui-foundation.md) ·
[`../rebuild-core-architecture.md`](../rebuild-core-architecture.md) ·
[`step-5-core-fs-stack.md`](step-5-core-fs-stack.md) · `Cargo.toml`, `rust-toolchain.toml`, `deny.toml`,
`contract/v1`, `crates/*`, `THIRD_PARTY.md`.

---

## 18. Unverified and open items (each names the step that discharges it)

| # | item | why it is unresolved | discharge at |
| --- | --- | --- | --- |
| U1 | Whether Tauri's release CSP nonce is readable from JS on **WKWebView** (for `EditorView.cspNonce`) | the mechanism is configured but the DOM shape Tauri injects is per-webview; the prior-art commit is Chromium-side evidence | step 6 (G6-7 / G7-11), both OSes |
| U2 | Windows WebView2 IPC throughput for raw `Channel<InvokeResponseBody>` | the quoted harness is macOS only; WebView2's structured-clone/postMessage path differs | step 6 (G6-6) |
| U3 | `Channel` ordering-buffer memory behaviour under sustained terminal output | documented ordering, unmeasured buffer growth | step 6 harness + step 9 gate |
| U4 | macOS real-app WDIO embedded provider stability/leaks | the service is 1.5.1 and the embedded server is new; no local macOS run in this pass | step 6 (G6-12/G6-13) |
| U5 | NSIS updater install/rollback on a clean VM; MSI update path | the docs describe both artifacts; upgrade/rollback behaviour is environment-dependent | step 12 |
| U6 | macOS first-frame stall distribution on this product's bundle | the 8–80 s stalls were measured on another app; our pre-warm/show-on-ready design may remove them | step 6 (G6-14), 50 launches |
| U7 | CM6 behaviour on 10 MB single-line/minified content and on 64 MiB T2 | step 7's gate is the measurement; the tier thresholds are architecture decisions, not yet observed | step 7 (G7-4/G7-13) |
| U8 | IME composition on WKWebView for CJK + multi-cursor | no macOS hardware in this pass | step 7 (G7-5) |
| U9 | VoiceOver + WKWebView contenteditable quality | AT release/OS dependent; manual only | step 7 (G7-8) + G-6 |
| U10 | `@solidjs/*` 2.x ecosystem maturity (if the Svelte fallback is ever taken, this is a different bet) | the ecosystem changed in the two weeks before this record | re-score only if §4.5 trigger fires |
| U11 | Tauri 3.0 stable date and plugin readiness | alpha.6 on 2026-11-06; no stable date announced | quarterly review (§3.8) |
| U12 | typescript-eslint TS-7 support date and TS 7.1 compiler API | both are upstream schedules | when the 7.1 plan (§5.2) executes |
| U13 | `tauri-plugin-wdio*` 2.0 (`next.0`) — whether the 2.x line changes the embedded-server model | 2.0.0-next.0 exists; 1.5.1 is what the docs describe | step 6 at adoption time |
| U14 | Whether `dragDropEnabled` and HTML5 internal DnD can coexist in WebView2 and WKWebView | config semantics suggest a trade-off; not tested here | step 6 spike (G6-16 area) |
| U15 | pnpm 12 `minimumReleaseAge` exact default window (the probe proved it is active, not its configured value) | `pnpm-workspace.yaml` is auto-generated by the tool | step 6 setup, recorded in the config |
| U16 | Installer size and idle RSS for this product (G-10) | depends on the built app; the cited Tauri/Electron numbers are another app | step 6 (G6-14) and step 12 |

**How to re-verify this document.** Every `[VERIFIED]` names its evidence; every `[PAIR]` cites a
document; every `[MEASURED]` names the host and command class; every `[UNVERIFIED]` names the step that
discharges it. The version lines are a snapshot of 2026-12-02 and this field moves weekly — re-run the
registry queries and the bundle probes before treating §2 as current.



