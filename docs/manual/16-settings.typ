#import "lib.typ": *

#heading[Settings, keys, help and diagnostics]

Settings are data, not a special code path. The `codedon-config` crate owns the schema, defaults,
layers, validation and atomic writes; the shell and engine read the same files.

#shot("../evidence/ux/after-settings.png", [Settings after the UX pass: a compact section rail, searchable rows and controls aligned to the schema.])

#heading(level: 2)[Scopes and layers]

Settings can be user-scoped or workspace-scoped (where a row declares `userandworkspace`). The
resolution order is the user layer, then the workspace layer. Values are validated against the
schema; an invalid value is a typed refusal, not a silently dropped setting. Writes are atomic and
the shell debounces them.

Files:

- `<mutable root>/settings.json` — settings (JSONC);
- `<mutable root>/keymap.json` — user keymap overrides (JSONC);
- `<workspace>/.codedon/lsp.json` — workspace LSP layer;
- `<mutable root>/lsp.json` — user LSP layer;
- `desktop.json` / webview storage — layout/session facts, not policy.

#heading(level: 2)[Sections]

| Section | What it controls |
| --- | --- |
| Appearance | theme, density, motion, editor font/size/line height, minimap, breadcrumbs |
| Editor | tab behaviour, format-on-save where supported, minimap, large-file tiers, autosave (if enabled) |
| Files | encoding/EOL handling, exclude rules, save conflict behaviour |
| Terminal | shell/argv defaults, daemon/fallback behaviour, transcript caps |
| Language servers | per-server enable/path/args/env/init options, user/workspace layer, detect/import |
| Adapters | debug adapter install/update/remove and detection status |
| Keys | every command, current chord/context, recorder, conflicts, import/export |
| Update | update state; unconfigured in the unsigned build |
| About/Doctor | build, commit, data paths, limits, checks, logs, crash records |

Settings search searches the catalog/schema and jumps to the matching section. A row with no
control is not rendered; deferred/platform rows are data-only with a reason.

#heading(level: 2)[Keys]

The Keys section is the authoritative keymap editor:

- commands grouped by category, with current chord and `when` context;
- search by command/chord/context;
- *record*: press the new chord, Enter commits, Escape cancels, Backspace resets;
- *conflict inspector*: conflicts, resolution problems, reserved chords with reasons, and "which
  command runs for this chord";
- import/export JSON (`codedon-keymap/1`);
- per-row reset and import of an old keymap file.

The default keymap binds all 49 command ids (57 default bindings). `Mod` is platform-aware (`Ctrl`/`Cmd`). Some chords are
reserved by the OS/webview and are listed with the reason; a reserved chord cannot be recorded into
the app. A rebind rebuilds the native menu accelerators and takes effect on the next keypress.

#heading(level: 2)[Language servers and adapters]

Language servers: enable/disable, choose layer, edit the JSON, detect installed servers, import old
configuration, and see the observed state/version. Adapters: install/update/remove digest-verified
debug adapters; `lldb-dap` is detected but not installed because upstream has no standalone artifact.

#heading(level: 2)[Help]

#shot("../evidence/gaps-api-families/ide-help.png", [Help: an offline, searchable topic catalog; no network is required.])

Help is an embedded topic catalog (keyboard, terminal, agents, receipts, library, projects, search,
debug, computer) with search. It is compiled into the engine/UI, so it works offline. It links to
this manual and to the operational topics where relevant.

#heading(level: 2)[About and Doctor]

#shot("../evidence/parity/ide-settings-about.png", [About/Doctor: build/commit, engine/data paths, limits, checks and actions.])

About/Diagnostics shows:

- app version and build commit (when stamped);
- engine version, data directory, pid/uptime and limits from `/v1/engine`;
- doctor checks (paths, lock, token permissions, port, contract, log);
- data/log/record paths, crash records, update state;
- actions: copy diagnostics, reveal logs, restart engine, run doctor.

Doctor is also a CLI: `codedond doctor [--json]` returns exit 0 or 5. The app never replaces a failed
doctor check with a green badge.

#heading(level: 2)[Updates]

The updater is configured for signed release feeds in the packaging phase. In the unsigned local
build it reports `unconfigured`/unavailable and does not pretend to check. A signed feed
(`latest.json` + minisign signature + platform signature verification) is required before enabling
updates; without a trusted key the update path is fail-closed.

#heading(level: 2)[Settings troubleshooting]

#table(
  columns: (1.3fr, 2.8fr),
  stroke: 0.5pt + luma(205),
  inset: 5pt,
  table.header([Symptom], [Action]),
  [Setting not applied], [Check its scope/layer; a workspace value may override user. Reopen the surface if it is cached.],
  [Invalid value rejected], [The schema rejected it; the message names the field/constraint. Reset to the default or use a valid type.],
  [Keybinding does nothing], [Check the chord conflict/reserved list and the context; some chords are OS-reserved.],
  [Menu and keymap disagree], [A rebind rebuilds the menu; restart if the native menu did not update (report the versions).],
  [LSP config ignored], [Wrong layer (user vs workspace), disabled server, or a parse error in the JSON. Check Settings/diagnostics.],
  [Doctor fails], [The failing check names the cause (paths/lock/token/port/contract/log). Fix before trusting the build.],
)
