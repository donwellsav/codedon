# Installing, updating and uninstalling codedon

*Phase B7 user/operator document. The design record is
[`research/phase-b7-packaging.md`](research/phase-b7-packaging.md); the build/release checklist is
[`RELEASE.md`](RELEASE.md).*

## What you download

| platform | file | what it is |
| --- | --- | --- |
| Windows | `codedon_<version>_x64-setup.exe` | per-user NSIS installer, no administrator rights, no UAC |
| Windows (managed/enterprise) | `codedon_<version>_x64_en-US.msi` | per-machine WiX MSI for Intune/SCCM-style deployment |
| macOS | `codedon_<version>_universal.dmg` | one universal `.app` (arm64 + x86_64) in a signed, notarized, stapled disk image |

The NSIS installer is the normal Windows install. The MSI exists for machine-wide deployment and is
a **different install family**: do not install both on one machine (this build does not block it; the
doctor reports "two codedon installations detected" when it finds both).

## Windows

**Install.** Run the installer. It installs to `%LOCALAPPDATA%\codedon` for the current user, adds a
Start Menu shortcut (the finish page can add a desktop shortcut), one Add/Remove Programs entry, and
no service, no PATH change and no autostart entry.

The installer may ask to close a running codedon window (Windows Restart Manager). The engine, the
terminal host and the MCP server are **never** closed by the installer: they do not run from the
install directory, so an upgrade cannot leave a locked file behind.

**Where your data lives.** After the first launch, everything mutable is under
`%LOCALAPPDATA%\dev.codedon.desktop`:

```
data\          engine database, settings.json, keymap.json, sessions, receipts, drafts, backups, logs
terminald\     terminal host token/pid/log
runtime\       versioned copies of the engine, terminal host/CLI and crash monitor the app runs
bin\           codedon-mcp.exe — the stable path agent configs point at
crashes\       local crash records (nothing is uploaded)
update\        downloaded update artifacts and verification state
run\           shell lock, update cohort and crash-monitor socket
```

Nothing mutable is inside `%LOCALAPPDATA%\codedon` (the install directory), so repairing or
upgrading the app never touches your work.

**Update.** The app checks the signed update feed only when you ask it to (About → Updates → Check).
It tells you what it found; downloading and installing are separate buttons, and the restart waits
until the engine is idle. The terminal host keeps running from its staged build and the new window
attaches to it; sessions are never silently killed. If an update fails verification, the downloaded
bytes are deleted and the app stays on the working version.

**Uninstall.** Settings → Apps → codedon → Uninstall, or the uninstaller in the install directory.
It removes the program, the shortcuts and the Add/Remove Programs entry. **It keeps your data.**
The uninstaller's **Delete app data** checkbox (or `/DELETEAPPDATA` in a scripted install) removes
`%LOCALAPPDATA%\dev.codedon.desktop` and `%APPDATA%\dev.codedon.desktop` — the real directories. The
app never claims to delete data it did not delete.

**WebView2.** codedon uses the Microsoft Edge WebView2 Evergreen runtime. If it is missing or older
than the supported floor, the installer downloads and runs Microsoft's bootstrapper (this needs a
network connection; an offline machine needs a WebView2 installer). The runtime is shared and is not
removed by uninstalling codedon.

**SmartScreen.** An unsigned build shows "Unknown publisher" and may need "More info → Run anyway".
A signed build shows the publisher name but **still** warns on first download until reputation
accumulates; signing removes "unknown publisher" and makes the bytes verifiable, it does not remove
the first-download warning. An unsigned development build says so in About and doctor.

## macOS

**Install.** Open the DMG, drag **codedon** to **Applications**, eject the DMG, then open it. A
signed, notarized and stapled build opens with no prompt. An unsigned or ad-hoc build is blocked by
Gatekeeper; the local-development path is right-click → Open, and About/doctor says "not notarized".
Do not run the app from the mounted DMG: the updater cannot replace a bundle on a read-only volume.

**Data.** `~/Library/Application Support/dev.codedon.desktop` (same layout as Windows' data root).
Dragging the app to the Trash removes the bundle only. Use **Settings → Remove codedon data…**
(confirmation names the path and size) or delete the directory yourself.

**Requirements.** macOS 15 or newer; the app and every sidecar are built for that deployment target.
No camera, microphone, screen-recording or accessibility permission is requested in this build.

## Updates: channels, staged rollout, rollback

- **Channels:** `stable` and `nightly`; both are signed the same way. The installed channel is shown
  in Settings and changing it is an explicit action.
- **Staged rollout:** the feed's `rollout` percent is a local cohort gate for the automatic check; a
  manual check always sees the release.
- **Kill switch:** `rollout: 0` stops offering a release; `min_supported_version` marks an older
  install as security-required and says why (still a dialog, never a silent update).
- **No downgrade button.** `allowDowngrades` is `false` in the updater and in the NSIS installer.
  To go back to a previous version, reinstall its archived installer (your data is kept, and a
  database from a newer version refuses to open with a stable error rather than being corrupted).
  A bad release is handled by a forward fix plus the feed switches — see
  [`DISTRIBUTION.md`](DISTRIBUTION.md).

## First launch: what the app does

1. Resolves and creates the mutable root; if it cannot write there, it shows the path and exits
   rather than half-starting.
2. Starts the local crash monitor (local-only; see `docs/scaffold-phase-b7-evidence.md`).
3. Stages the engine/terminal/crash-monitor builds into `runtime/<sha8>/` and the MCP server into
   `bin/`, verifying every copy's SHA-256.
4. Starts the engine with the explicit data directory and waits for `ready`.
5. Shows the window only when the engine is ready (or the failure dialog is up).

There is no telemetry. The only network request the app makes by itself is the update check, and
only after you enable/ask for it; it sends the current version, OS and architecture to the configured
feed and nothing else (see [`DISTRIBUTION.md`](DISTRIBUTION.md#privacy)).
