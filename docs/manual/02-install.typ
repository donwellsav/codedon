#import "lib.typ": *

#heading[Installation, first launch and data layout]

#heading(level: 2)[Choosing an artifact]

| Artifact | Scope | Typical use |
| --- | --- | --- |
| NSIS `codedon_0.1.0_x64-setup.exe` | per-user, installs under `%LOCALAPPDATA%\codedon` | normal desktop install; no admin required |
| MSI `codedon_0.1.0_x64_en-US.msi` | per-machine | managed deployment where an administrator installs for all users |

The installers are built from the same tree and contain the shell, five sidecars and the web bundle.
They are currently *unsigned*. Windows SmartScreen may show an unknown-publisher warning; verify the
artifact hash recorded in `docs/build-installers.md` if you downloaded it from somewhere else.

#heading(level: 2)[What the installer writes]

The installer owns only the application tree. Your data is elsewhere:

#diagram("diagrams/data-layout.svg", [Install tree versus mutable root. The app never writes user data into the install tree.])

| Location | Windows | macOS |
| --- | --- | --- |
| Application | `%LOCALAPPDATA%\codedon` | `codedon.app` |
| Mutable root | `%LOCALAPPDATA%\dev.codedon.desktop` | `~/Library/Application Support/dev.codedon.desktop` |
| Engine data | `<root>\data` | `<root>/data` |
| Settings/keymap | `<root>\settings.json`, `<root>\keymap.json` | same |
| Logs | `<root>\logs` | `<root>/logs` |
| Staged sidecars | `<root>\runtime\<sha8>` | `<root>/runtime/<sha8>` |
| MCP binary | `<root>\bin\codedon-mcp.exe` | `<root>/bin/codedon-mcp` |

The shell stages sidecars into the runtime directory on first launch and executes those copies. This
means an upgrade can replace the installed sidecars without killing a live terminal daemon: the
running process keeps its old copy, and a new launch uses the new one.

#heading(level: 2)[First launch]

1. Start codedon. The shell starts or attaches to `codedond` and shows the window.
2. The Home activity appears. If the engine is still starting, the status bar and Home show the real
   state; no workspace is invented.
3. Choose *Open folder* (or a recent workspace). The folder must be trusted before edits, Git,
   terminals, tools or agents can touch it.
4. Open a file from Explorer or the command palette. The editor chunk is loaded on demand.

#shot("../evidence/ux/after-home.png", [Home after first launch: recents, start checklist, receipts strip and library starter cards.])

#heading(level: 2)[Permissions and antivirus]

- The app is per-user and does not request elevation. The MSI can be installed by an administrator.
- The shell writes outside the install tree: mutable root, logs, runtime staging, crash records.
- On macOS, Inspect additionally needs Accessibility and Screen Recording; declining them leaves the
  rest of the app usable and Inspect shows the exact permission refusal.
- Antivirus can slow the first staging of the large engine sidecar. This is one-time per version; the
  runtime copy is content-addressed.

#heading(level: 2)[Upgrading]

Close codedon and run the newer installer. The install tree and sidecars are replaced; the mutable
root is preserved. On next launch the shell:

1. compares the sidecar hashes with `runtime/<sha8>`;
2. stages any new sidecar version;
3. attaches to an already-running engine/daemon where possible instead of killing it;
4. updates the settings/schema files through their migration paths.

If you keep a terminal daemon alive across an upgrade, that daemon continues to serve its old
sessions. New terminals use the new runtime copy.

#heading(level: 2)[Uninstalling]

- NSIS: uninstall removes the application, shortcuts and ARP entry. It keeps the mutable root by
  default. The installer's *delete app data* option removes the identifier-named mutable root too.
- MSI: standard Windows Installer uninstall. Back up the mutable root first if you want the
  workspaces, receipts, settings and history.
- Uninstalling never touches your project folders.

#heading(level: 2)[macOS]

Build the app on macOS with Xcode command-line tools. The repository's release workflow stages
universal sidecars with `lipo`, builds an `.app`/`.dmg`, and can sign/notarize when credentials are
provided. On a Mac:

```bash
pwsh -NoProfile -File tools/stage-sidecars.ps1 -Triple universal-apple-darwin
cd apps/codedon
pnpm tauri build --target universal-apple-darwin --bundles app,dmg --ci \
  --config src-tauri/tauri.release.conf.json
```

The app data path is `~/Library/Application Support/dev.codedon.desktop`. Grant Accessibility and
Screen Recording only for Inspect. Terminal, editor, Git and agents work without those grants.

#heading(level: 2)[Building from source]

Prerequisites: Rust 1.99.0, Node 26.13+, pnpm 12.9+, WebView2 on Windows, Xcode CLT on macOS.

```powershell
cargo build --workspace --locked
cd apps/codedon
pnpm install
pnpm tauri dev
```

For an installer:

```powershell
pwsh -NoProfile -File tools/stage-sidecars.ps1
cd apps/codedon
pnpm tauri build --bundles nsis --bundles msi --ci
```

The detailed developer workflow is in the developer manual.

#heading(level: 2)[Installation troubleshooting]

#table(
  columns: (1.3fr, 2.7fr),
  stroke: 0.5pt + luma(205),
  inset: 5pt,
  table.header([Symptom], [What to do]),
  [Installer blocked by SmartScreen], [The artifact is unsigned; verify its SHA-256 against `docs/build-installers.md` and use *More info → Run anyway* only if it matches.],
  [App starts but engine says unavailable], [Open About/Diagnostics; run `codedond doctor` from the installed `bin` or the bundled sidecar; inspect `<root>/logs`.],
  [Window never appears], [The shell starts hidden until the webview is ready; check logs and the engine record. A stale `engine.json` is detected by the supervisor and reported.],
  [Upgrade loses the terminal daemon], [The daemon may still be alive under the old runtime copy; open the terminal dock, attach if offered, or start a new session. Restore offers Relaunch.],
  [Uninstall leaves data], [That is intentional. Remove the mutable root manually only after backing up what you need.],
)
