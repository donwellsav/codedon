# Developing the codedon shell (`apps/codedon`)

*Step-6 dev guide (gate G6-18). Versions and the reasoning are in
[`research/step-6-ui-stack.md`](research/step-6-ui-stack.md); the step evidence is
[`scaffold-step6-evidence.md`](scaffold-step6-evidence.md).*

## Prerequisites

| tool | version | why |
| --- | --- | --- |
| Node | 26.13.0 (`engines: >=26.13.0 <27`) | Vite 8 / Vitest 5 |
| pnpm | 12.9.1 (`packageManager`) | `minimumReleaseAge`, `ignore-scripts` |
| Rust | 1.99.0 via `rust-toolchain.toml` | Tauri 2.13 needs ≥1.92 |
| WebView2 | current (Windows 11 ships it) | the runtime; nothing is redistributed |

## The two loops

### 1. `pnpm dev` — the web UI alone (fast, no Rust rebuild)

```powershell
cd apps/codedon
pnpm install
pnpm dev            # http://localhost:1420
```

This is the fastest loop for components, view-models and styles (HMR). It runs the shell in a
**plain browser**, which has no desktop shell behind it: the status bar says `no shell` and the
engine panels explain that no engine can be reached. That is deliberate — the UI never fabricates
connectivity. For the same reason the Vitest component tests and the Playwright suite drive the
**command layer** through an injectable transport rather than pretending to be Tauri.

### 2. `pnpm tauri dev` — the real shell, the real engine

```powershell
cd apps/codedon
pnpm tauri dev
```

This launches the Tauri window, starts/attaches `codedond` (a dev build in `<repo>/target/debug` is
found automatically, or pass `--` flags via the Tauri CLI), and gives HMR over the Vite websocket.
View edits are visible well under a second; `src-tauri` edits need a Rust rebuild.

**Building the shell by hand** (e.g. to run the launch smoke or a debugger):

```powershell
cd apps/codedon
pnpm build                              # writes apps/codedon/dist (required: it is embedded at compile time)
cd src-tauri
cargo build --bins --features custom-protocol
```

`--features custom-protocol` is what makes a debug build behave like the packaged app (embedded
assets instead of the dev-server URL); `tauri build` passes it for you.

## Useful commands

All from `apps/codedon`:

| command | what it does |
| --- | --- |
| `pnpm typecheck` | TypeScript 6.0.3 on the app, the tests and the tooling |
| `pnpm lint` | ESLint with the boundary rules (`src/lib/**` framework-free; components never call Tauri) |
| `pnpm test` | Vitest view-model + component tests |
| `pnpm test:e2e` | Playwright Chromium + WebKit (production build, command layer mocked through the E2E bridge) |
| `pnpm build` | Vite production build |
| `pnpm licenses:check` | the npm licence allow-list gate |
| `pnpm third-party:web` / `:check` | regenerate / verify `docs/THIRD_PARTY-WEB.md` |
| `pnpm bindings:export` | regenerate the TypeScript bindings + `commands.json` |
| `pnpm bindings:check` | fail if the committed bindings are stale |
| `pnpm tauri …` | the Tauri CLI (dev/build/bundle) |

Rust side, from `apps/codedon/src-tauri`:

| command | what it does |
| --- | --- |
| `cargo test --features custom-protocol` | unit + integration tests (supervisor spawns/kills a real child engine) |
| `cargo clippy --all-targets --features custom-protocol -- -D warnings` | lints |
| `cargo deny --config ../../../deny.toml check` | licence/bans/sources/advisories for the shell graph |

## What lives where (the one rule)

```
src/components/**   render only (React + React Aria). No @tauri-apps/api, no invoke, no fetch.
src/lib/api/**      the only @tauri-apps/api importer (transport.ts), the typed command client,
                    the generated bindings, the SSE subscription helper.
src/lib/model/**    framework-free view-models and reducers (no React, no DOM, no window).
src-tauri/**        the only OS-facing layer: engine client/token/supervisor, menus, plugins,
                    the typed command proxies.
```

Adding a command is five edits and one command:

1. the `#[tauri::command]` handler in `src-tauri/src/commands/<domain>.rs`;
2. the name in `src-tauri/src/commands/allowlist.rs`;
3. the path in `src-tauri/src/commands/mod.rs` (`codedon_commands!`);
4. the metadata entry in `src-tauri/tests/bindings.rs`;
5. the wrapper + types in `src/lib/api/commands.ts`.

Then `pnpm bindings:export` regenerates `commands.json` and the TypeScript types; CI
(`ui` job) runs `pnpm bindings:check` and fails if anything is stale.

## Testing the engine connection without the real daemon

`src-tauri/src/bin/fake-engine` is a tiny `codedond`-shaped test double used by
`src-tauri/tests/supervisor.rs` (and by `--engine-bin` for the launch smoke). It writes the real
`engine.json`/`engine.token` and speaks `/v1/health`; environment flags simulate crashes, contract
mismatches and degraded health. It is not part of the product path.

## Troubleshooting

| symptom | cause / fix |
| --- | --- |
| `error: failed to read asset at .../dist/...` when compiling `src-tauri` | `dist` is stale or missing. Run `pnpm build` (and repeat after a web-build change that alters asset hashes; the shell embeds assets at compile time). |
| the window never appears | it starts hidden and is shown by `app_ready` (with a 4 s fallback); check the webview console — a CSP violation or a JS error will be in `%LOCALAPPDATA%\codedon\engine.log`'s sibling logs and the app's stderr. |
| engine stuck in `restarting`/`failed` | the status bar/banner shows the code; the diagnostics dialog has the data dir, record and log paths, and the last 20 stderr lines ("Copy diagnostics" puts them on the clipboard). |
| `ERR_PNPM_NO_MATURE_MATCHING_VERSION` | a dependency is younger than `minimumReleaseAge`; add the exact pin to `minimumReleaseAgeExclude` in `pnpm-workspace.yaml` with a reason, or wait. |
| Playwright cannot reach `http://127.0.0.1:4173` | `vite preview` binds IPv6 `localhost` by default; the config passes `--host 127.0.0.1`. |
