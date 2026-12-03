/**
 * The phase-B6 test fixtures: the resolved settings snapshot, the schema document (catalog +
 * defaults), the keymap snapshot, the update status and the quick-open feeds.
 *
 * The keymap bindings are generated from the committed `contract/default-keymap.json` by
 * `tools/gen_b6_fakes.mjs` (single source; a rebind changes the artifact and regenerates this
 * fixture), so a component test never hard-codes a chord.
 */
import type { KeymapBinding, KeymapSnapshot } from "../lib/model/keymap";
import type { CatalogRow, Settings, SettingsSchemaDocument, SettingsSnapshot } from "../lib/model/settings";
import type { UpdateStatus } from "../lib/api/generated/UpdateStatus";
import type { ToolView } from "../lib/api/generated/ToolView";
import { DEFAULT_KEYMAP_ROWS } from "./b6DefaultKeymap";

export const SETTINGS_DEFAULTS: Settings = {
  version: 1,
  appearance: { theme: "dark", density: "comfortable", motion: "system" },
  editor: { tabSize: 2, insertSpaces: true, wordWrap: false },
  workspace: { restoreSession: true, confirmDestructive: true },
  session: { version: 1, tabs: [], active: 0, recentCommands: ["command.palette"] },
  onboarding: { version: 1, completed: ["open-workspace", "trust-workspace"], skipped: false },
  diagnostics: { lastRunAt: "2026-12-02T11:41:42.123Z", lastCounts: { checks: 14, ok: 12, warnings: 1, failing: 1, skipped: 0 } },
};

export const SETTINGS_CATALOG: CatalogRow[] = [
  { id: "appearance.theme", section: "appearance", label: "Theme", description: "Dark, light, or follow the operating system.", keywords: ["theme", "dark", "light", "system"], scope: "userandworkspace", control: "segmented", values: [["system", "System"], ["dark", "Dark"], ["light", "Light"]], status: { kind: "shipped" }, hidden: false },
  { id: "appearance.density", section: "appearance", label: "Density", description: "Comfortable spacing, or compact rows for small screens.", keywords: ["density", "compact"], scope: "user", control: "segmented", values: [["comfortable", "Comfortable"], ["compact", "Compact"]], status: { kind: "shipped" }, hidden: false },
  { id: "appearance.motion", section: "appearance", label: "Motion", description: "Follow the OS reduced-motion setting.", keywords: ["motion", "reduce"], scope: "userandworkspace", control: "segmented", values: [["system", "System"], ["reduce", "Reduce"], ["full", "Full"]], status: { kind: "shipped" }, hidden: false },
  { id: "editor.tabSize", section: "editor", label: "Tab width", description: "The number of spaces a tab renders as.", keywords: ["tab", "indent"], scope: "userandworkspace", control: "segmented", values: [["2", "2"], ["4", "4"], ["8", "8"]], status: { kind: "shipped" }, hidden: false },
  { id: "editor.insertSpaces", section: "editor", label: "Insert spaces", description: "Pressing Tab inserts spaces.", keywords: ["tab", "spaces"], scope: "userandworkspace", control: "switch", values: [], status: { kind: "shipped" }, hidden: false },
  { id: "editor.wordWrap", section: "editor", label: "Word wrap", description: "Wrap long lines at the editor's width.", keywords: ["wrap", "line"], scope: "userandworkspace", control: "switch", values: [], status: { kind: "shipped" }, hidden: false },
  { id: "editor.formatOnSave", section: "editor", label: "Format on save", description: "Run the formatter before writing.", keywords: ["format"], scope: "user", control: "switch", values: [], status: { kind: "deferred", reason: "the save-flow formatter path is not wired", owner: "B7" }, hidden: false },
  { id: "keys.editor", section: "keys", label: "Keybinding editor", description: "Rebind commands, resolve conflicts, and reset a binding.", keywords: ["key", "keymap", "shortcut"], scope: "user", control: "keymap", values: [], status: { kind: "action" }, source: "command:keymap.open", hidden: false },
  { id: "keys.openFile", section: "keys", label: "Open keymap.json", description: "Edit the user keymap file directly.", keywords: ["keymap", "json"], scope: "user", control: "action", values: [], status: { kind: "action" }, source: "command:keymap.openFile", hidden: false },
  { id: "keys.importOld", section: "keys", label: "Import old keymap", description: "One-time import of the previous keymap.", keywords: ["import"], scope: "user", control: "action", values: [], status: { kind: "action" }, source: "command:keymap.importOld", hidden: false },
  { id: "keys.reset", section: "keys", label: "Reset keymap", description: "Remove every user binding.", keywords: ["reset"], scope: "user", control: "action", values: [], status: { kind: "action" }, source: "command:keymap.reset", hidden: false },
  { id: "workspace.restoreSession", section: "workspace", label: "Restore session", description: "Reopen the tabs from the last session.", keywords: ["session", "restore"], scope: "user", control: "switch", values: [], status: { kind: "shipped" }, hidden: false },
  { id: "workspace.confirmDestructive", section: "workspace", label: "Confirm destructive actions", description: "Ask before resetting settings.", keywords: ["confirm"], scope: "user", control: "switch", values: [], status: { kind: "shipped" }, hidden: false },
  { id: "workspace.index", section: "workspace", label: "Index", description: "The workspace index's state and file count.", keywords: ["index"], scope: "user", control: "fact", values: [], status: { kind: "fact" }, source: "route:/v1/index/status", hidden: false },
  { id: "workspace.trust", section: "workspace", label: "Workspace trust", description: "An untrusted workspace's settings are ignored.", keywords: ["trust"], scope: "userandworkspace", control: "action", values: [], status: { kind: "action" }, source: "command:workspace.trust", hidden: false },
  { id: "agents.limits", section: "agents", label: "Agent limits", description: "The engine's per-session limits.", keywords: ["agent"], scope: "user", control: "fact", values: [], status: { kind: "fact" }, source: "route:/v1/agents/limits", hidden: false },
  { id: "agents.harnesses", section: "agents", label: "Agent harnesses", description: "Detected ACP adapters.", keywords: ["agent"], scope: "user", control: "fact", values: [], status: { kind: "fact" }, source: "route:/v1/agents/harnesses", hidden: false },
  { id: "agents.mcp", section: "agents", label: "MCP server", description: "The mounted MCP endpoint.", keywords: ["mcp"], scope: "user", control: "fact", values: [], status: { kind: "fact" }, source: "route:/v1/mcp", hidden: false },
  { id: "help.doctor", section: "help", label: "Check my setup", description: "Run the shell-composed doctor.", keywords: ["doctor"], scope: "user", control: "action", values: [], status: { kind: "action" }, source: "command:view.doctor", hidden: false },
  { id: "help.shortcuts", section: "help", label: "Keyboard shortcuts", description: "Every binding with the live chord.", keywords: ["shortcuts"], scope: "user", control: "action", values: [], status: { kind: "action" }, source: "command:help.shortcuts", hidden: false },
  { id: "help.copyDiagnostics", section: "help", label: "Copy diagnostics", description: "Copy a redacted support document.", keywords: ["diagnostics"], scope: "user", control: "action", values: [], status: { kind: "action" }, source: "command:help.copyDiagnostics", hidden: false },
  { id: "help.revealLogs", section: "help", label: "Reveal logs", description: "Open the shell's log folder.", keywords: ["logs"], scope: "user", control: "action", values: [], status: { kind: "action" }, source: "command:help.revealLogs", hidden: false },
  { id: "help.resetSettings", section: "help", label: "Reset settings", description: "Restore every setting to its default.", keywords: ["reset"], scope: "user", control: "action", values: [], status: { kind: "action" }, source: "command:settings.reset", hidden: false },
  { id: "help.resetOnboarding", section: "help", label: "Reset onboarding", description: "Show the start checklist again.", keywords: ["onboarding"], scope: "user", control: "action", values: [], status: { kind: "action" }, source: "command:help.resetOnboarding", hidden: false },
  { id: "about.version", section: "about", label: "Shell version", description: "The desktop shell's version.", keywords: ["version"], scope: "user", control: "fact", values: [], status: { kind: "fact" }, source: "shell:app_info", hidden: false },
  { id: "about.commit", section: "about", label: "Build commit", description: "The git commit the shell was built from.", keywords: ["commit"], scope: "user", control: "fact", values: [], status: { kind: "fact" }, source: "shell:app_info", hidden: false },
  { id: "about.contract", section: "about", label: "Wire contract", description: "The contract version/revision.", keywords: ["contract"], scope: "user", control: "fact", values: [], status: { kind: "fact" }, source: "shell:app_info", hidden: false },
  { id: "about.engine", section: "about", label: "Engine", description: "The engine daemon's state and version.", keywords: ["engine"], scope: "user", control: "fact", values: [], status: { kind: "fact" }, source: "shell:engine_status", hidden: false },
  { id: "about.platform", section: "about", label: "Platform", description: "The operating system and architecture.", keywords: ["platform"], scope: "user", control: "fact", values: [], status: { kind: "fact" }, source: "shell:app_info", hidden: false },
  { id: "about.dataDir", section: "about", label: "Data directory", description: "Where settings and state live.", keywords: ["data"], scope: "user", control: "fact", values: [], status: { kind: "fact" }, source: "shell:app_info", hidden: false },
  { id: "about.licences", section: "about", label: "Third-party licences", description: "Bundled licence texts.", keywords: ["licence"], scope: "user", control: "action", values: [], status: { kind: "action" }, source: "command:about.licences", hidden: false },
  { id: "about.updates", section: "about", label: "Updates", description: "Update status.", keywords: ["update"], scope: "user", control: "fact", values: [], status: { kind: "fact" }, source: "shell:update_status", hidden: false },
  { id: "about.doctor", section: "about", label: "Doctor summary", description: "The last setup check's counts.", keywords: ["doctor"], scope: "user", control: "action", values: [], status: { kind: "action" }, source: "command:view.doctor", hidden: false },
];

const USER_DIGEST = "aaaa1111bbbb2222cccc3333dddd4444eeee5555ffff6666aaaa7777bbbb8888";

export const SETTINGS_SNAPSHOT: SettingsSnapshot = {
  schema: "codedon-settings-snapshot/1",
  effective: SETTINGS_DEFAULTS,
  provenance: Object.fromEntries(
    SETTINGS_CATALOG.map((row) => [row.id, { source: "default" as const }]),
  ),
  errors: [],
  warnings: [],
  files: [
    { scope: "user", path: "C:/Users/Dev/AppData/Local/codedon/settings.json", exists: true, digest: USER_DIGEST, errors: 0, warnings: 0, ignored: false },
    { scope: "workspace", path: "C:/work/.codedon/settings.json", exists: false, errors: 0, warnings: 0, ignored: false },
  ],
  summary: "3 user, 0 workspace, 30 default",
};
SETTINGS_SNAPSHOT.provenance["editor.tabSize"] = { source: "user", path: SETTINGS_SNAPSHOT.files[0]!.path };

export const SETTINGS_SCHEMA_DOCUMENT: SettingsSchemaDocument = {
  schema: "codedon-settings-schema/1",
  json_schema: { $schema: "https://json-schema.org/draft/2020-12/schema", title: "Settings", type: "object" },
  catalog: SETTINGS_CATALOG,
  defaults: SETTINGS_DEFAULTS,
  files: { user: "settings.json", workspace: ".codedon/settings.json" },
  layers: ["default", "user", "workspace"],
};

/** Build a keymap snapshot from the compiled default table (see tools/gen_b6_fakes.mjs). */
export { DEFAULT_KEYMAP_ROWS } from "./b6DefaultKeymap";

export function keymapSnapshot(platform = "windows"): KeymapSnapshot {
  const bindings: KeymapBinding[] = DEFAULT_KEYMAP_ROWS.map((row) => ({
    command: row.command,
    sequence: row.sequence,
    display: platform === "macos" ? row.display_macos : row.display_windows,
    accelerator: row.accelerator,
    context: "global",
    source: "default",
    group: 0,
  }));
  const menuAccelerators: Record<string, string> = {};
  for (const row of DEFAULT_KEYMAP_ROWS) {
    if (!(row.command in menuAccelerators)) {
      menuAccelerators[row.command] = row.accelerator;
    }
  }
  return {
    schema: "codedon-keymap-snapshot/1",
    platform,
    bindings,
    menu_accelerators: menuAccelerators,
    conflicts: [],
    problems: [],
    sources: [
      { layer: "defaults", present: true, bindings: bindings.length },
      { layer: "user", path: "C:/Users/Dev/AppData/Local/codedon/keymap.json", digest: USER_DIGEST, present: true, bindings: 0 },
    ],
    user_binding_count: 0,
  };
}

export const KEYMAP_SNAPSHOT = keymapSnapshot();

export const UPDATE_STATUS: UpdateStatus = {
  state: "unconfigured",
  currentVersion: "0.1.0",
  reason: "the updater is wired by the packaging phase (B7); this build has no update channel",
};

export const RECENT_FILES = {
  workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
  files: [
    { path: "README.md", opened_at: "2026-12-02T11:41:42.123Z" },
    { path: "src/main.rs", opened_at: "2026-12-02T11:40:42.123Z" },
  ],
  stale: 0,
  truncated: false,
};

export const PATH_CANDIDATES = {
  candidates: [
    { path: "README.md", lang: "markdown" },
    { path: "src/main.rs", lang: "rust" },
    { path: "src/model/settings.rs", lang: "rust" },
  ],
  truncated: false,
};

export const SYMBOL_HITS = {
  hits: [{ path: "src/main.rs", name: "main", kind: "function", line: 1 }],
  truncated: false,
  duration_ms: 2,
};

export const TOOL_CARDS: ToolView[] = [
  {
    id: "rea",
    name: "REA",
    summary: "Reverse-engineering analysis over an MCP server.",
    status: "installed",
    source: "installed",
    version: "1.0.0",
    last_run: null,
    consent_granted: true,
    actions: [],
    docs: [],
  } as unknown as ToolView,
];
