#import "lib.typ": *

#heading[Operating codedon]

This chapter is for the day-to-day operator: starting/stopping the engine, finding logs, backing up,
recovering, resetting, and understanding the security and performance envelope.

#heading(level: 2)[Processes and ports]

codedon runs:

- the shell process (`codedon.exe`/app);
- the engine (`codedond`) on a loopback port;
- optionally the terminal daemon (`codedon-terminald`);
- the crash monitor (`codedon-crashmon`);
- language servers, debug adapters and agent CLIs as child processes.

On Windows every child process is created with `CREATE_NO_WINDOW`: the shell, engine, jobs, Git, language servers, debug adapters, agents, tools and sidecars must never flash a console window. A console window appearing is a bug, not expected behaviour.

The engine binds loopback only. Its discovery record `<root>/data/engine.json` names the endpoint,
contract, pid and start time; `<root>/data/engine.token` is the bearer token. The shell reads both.
Do not expose the port or copy the token into a shared location.

#heading(level: 2)[Status, stop, doctor]

```powershell
codedond status [--json]       # running? exit 0/3/4
codedond stop [--wait 20]      # authenticated shutdown
codedond doctor [--json]       # installation checks; exit 0/5
```

Exit codes: 0 success/running/pass; 1 fatal; 3 no engine; 4 refused (bad token/contract); 5 doctor
failure; 20 another engine owns the data directory. There is no pid signalling.

If the shell is running but the engine is not, use About/Diagnostics → Restart engine rather than
killing processes. The supervisor restarts with backoff and keeps the reason.

#heading(level: 2)[Data backup]

Back up the mutable root while codedon is closed (or at least with no writes in flight):

- Windows: `%LOCALAPPDATA%\dev.codedon.desktop`
- macOS: `~/Library/Application Support/dev.codedon.desktop`

The important children:

| Path | Contents |
| --- | --- |
| `data/codedon.db` (+`-wal`, `-shm`) | workspace registry, jobs, sessions, receipts index, settings state |
| `data/receipts/` | receipt/2 documents and DSSE artifacts |
| `data/stages/` | staged workspaces + apply journal/backups |
| `data/jobs/` | job logs |
| `data/sessions/` | agent/terminal session records |
| `data/drafts/` | crash drafts |
| `data/logs/` | engine logs |
| `settings.json`, `keymap.json` | user configuration |
| `lsp.json`, `.codedon/lsp.json` | LSP config |
| `runtime/` | staged sidecars (rebuildable) |
| `logs/` | shell logs |

`runtime/` is rebuildable and can be excluded from a backup to save space. Do not restore a `data/`
directory into a different user's profile and expect permissions/tokens to work; the token/identity
are local.

#heading(level: 2)[Restore]

1. Close codedon and ensure no `codedond`/`codedon-terminald` is using the directory.
2. Restore the mutable root (or the `data/` child) to the same path.
3. Start codedon. The engine validates/migrates the database, recovers drafts, reconciles stages/jobs
   and publishes a new token.
4. If the restore is from an older schema, migrations run before ready. If a migration fails, the
   engine exits with a typed error; keep the backup and do not retry destructively.

A restore does not restore the install tree/sidecars; rebuild/install the app separately. If you
restore only `data/` but not `settings.json`, settings revert to defaults.

#heading(level: 2)[Reset and recovery]

- *Reset onboarding* affects the welcome state only.
- *Reset settings/keymap* restores defaults; it does not delete workspaces/receipts.
- *Delete app data* (NSIS uninstall option or manual root removal) is destructive; back up first.
- *Interrupted stage apply*: restart and open Changes; reconcile reports recovered/stale. Do not
  hand-edit `apply-journal.json`; the engine validates it and refuses tampering.
- *Corrupt library index*: the per-book index is quarantined and can be rebuilt.
- *Crash records* live locally in the mutable root; export/copy them from Diagnostics for a report.

#heading(level: 2)[Logs and diagnostics]

- Shell logs: `<root>/logs`.
- Engine logs: `<root>/data/logs`; also visible through diagnostics.
- Job logs: `<root>/data/jobs`; bounded and redacted.
- Diagnostics copies build/version/paths/limits/doctor results; it never includes the token.
- For a bug report: include CODEDON_LOG=debug output, the failing surface, the error code, the command
  (without secrets), and the relevant log tail. Redact paths if needed.

#heading(level: 2)[Security operations]

- Keep the mutable root private to the OS user. The engine token is a credential.
- Trust only folders you would run build scripts/agents in. Checks/tests execute project commands.
- Inspect T2 input is consented per call; review the audit log after automation.
- Agents get explicit permission cards and a recorded sandbox tier; the network is open at every
  shipped tier, so review untrusted agents.
- The updater is fail-closed without a trusted signing key; do not bypass signature verification.
- Do not run codedon as administrator/root. It is a per-user app and does not need elevation.

#heading(level: 2)[Performance]

The app is designed to stay responsive while jobs run:

- long operations are jobs with logs, not blocking requests;
- the engine uses bounded pools and spawn_blocking for filesystem work;
- log tails and search have measured budgets;
- the editor has a 50k-line keystroke/scroll gate;
- stage apply is journaled and measured (under 2 s on the reference host after the I/O work).

If the machine is slow: check Diagnostics counters, job phase, disk free space and antivirus exclusions
for the data/runtime roots. Do not disable security controls globally; exclude the codedon data root
only if your policy allows it.

#heading(level: 2)[Disk usage]

The biggest consumers are:

- `runtime/<sha8>/` sidecars (rebuildable);
- `data/stages/` retained stages and backups;
- `data/jobs/` logs (capped);
- `data/receipts/` and agent transcripts;
- repository clones under the data root;
- `target/` if you build from source (not app data).

Delete stale stages through the UI where possible; removing directories by hand can leave index rows.
The engine reaps orphan logs/stages on startup/idle, but a manual cleanup after a crash should be
followed by a restart.

#heading(level: 2)[Updates and rollback]

Signed updates are not enabled in this unsigned build. The release workflow builds installers with
`tauri.release.conf.json`; a stable feed requires minisign + platform signature verification. Rollback
policy is "discard downloaded bytes on failure"; the bundle itself is not downgraded automatically.
For a manual rollback, keep the previous installer and a backup of the mutable root; install the old
version and restore data only if the schema is compatible.

#heading(level: 2)[Multi-user machines]

codedon is per-user. Each OS user gets a separate mutable root/token/database. A system-wide MSI
installs the application for all users but does not share workspace/receipt data. Do not point two
users at one mutable root: the engine lock and token are per-user, and file permissions will not match.

#heading(level: 2)[Operational checklist]

```text
[ ] engine status/doctor green; no stale lock
[ ] workspace trusted only where intended
[ ] backup of mutable root before upgrade/reset
[ ] logs/diagnostics copied for any incident
[ ] adapters/LSP servers installed intentionally, versions visible
[ ] receipts signed with a trusted key where evidence matters
[ ] no secrets in screenshots/logs/issues
```
