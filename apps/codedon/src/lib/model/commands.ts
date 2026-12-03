/**
 * The command vocabulary (phase B6) — the TypeScript half of `codedon-config::CommandId`.
 *
 * The Rust enum is the source of truth: `contract/commands.json` is generated from it and this
 * module must be **exhaustive** over the `CommandId` union (a missing spec is a compile error, a
 * missing implementation is a Vitest failure). Chords are never literals here: the palette and the
 * keybinding editor read the resolved snapshot (or `contract/default-keymap.json` for defaults), so
 * the old three-disagreeing-chord-sources defect (research §3.3 D1) is structurally impossible.
 *
 * `when` is a small closed set, not a boolean expression language (research §6.1). The palette hides
 * a command that cannot run; the menu shows it disabled with the same reason.
 */

/** Every command id; drift-gated against `contract/commands.json`. */
export type CommandId =
  | "command.palette"
  | "command.palette.unified"
  | "quick.open"
  | "file.save"
  | "tab.close"
  | "tab.next"
  | "tab.previous"
  | "workspace.open"
  | "workspace.refresh"
  | "workspace.trust"
  | "sidebar.focus"
  | "sidebar.toggle"
  | "view.explorer"
  | "view.search"
  | "view.home"
  | "view.doctor"
  | "editor.minimap.toggle"
  | "activity.agents"
  | "activity.library"
  | "activity.receipts"
  | "activity.jobs"
  | "activity.problems"
  | "activity.workflows"
  | "activity.changes"
  | "activity.tools"
  | "dock.debug"
  | "dock.tasks"
  | "dock.tools"
  | "dock.output"
  | "dock.terminal"
  | "settings.open"
  | "settings.openFile"
  | "settings.reset"
  | "keymap.open"
  | "keymap.openFile"
  | "keymap.inspect"
  | "keymap.reset"
  | "keymap.importOld"
  | "theme.toggle"
  | "appearance.motion.toggle"
  | "appearance.density.toggle"
  | "help.shortcuts"
  | "help.copyDiagnostics"
  | "help.revealLogs"
  | "help.resetOnboarding"
  | "about.open"
  | "about.licences"
  | "engine.restart"
  | "onboarding.skip";

/** The small closed availability set. */
export type CommandWhen =
  "always" | "whenTab" | "whenWorkspace" | "whenWorkspaceTrusted" | "whenEngineReady";

/** One palette/menu entry's presentation metadata (the Rust side owns ids and chords). */
export interface CommandSpec {
  label: string;
  category: string;
  description: string;
  keywords: readonly string[];
  when: CommandWhen;
  /** Repeatable commands are allowed to fire on key auto-repeat (research §5.2). */
  repeatable: boolean;
  /** Affordance text for the keybinding editor (what the command does to state). */
  action: string;
}

/** Every command, exhaustively (TypeScript fails the build on a missing id). */
export const COMMANDS: Record<CommandId, CommandSpec> = {
  "command.palette": {
    label: "Command Palette",
    category: "View",
    description: "Search every command, file and symbol.",
    keywords: ["palette", "commands", "actions"],
    when: "always",
    repeatable: false,
    action: "opens the command palette",
  },
  "command.palette.unified": {
    label: "Unified Quick Access",
    category: "View",
    description: "Commands, files and symbols in one list (the historical Ctrl/Cmd+K).",
    keywords: ["palette", "quick", "unified"],
    when: "always",
    repeatable: false,
    action: "opens the unified palette",
  },
  "quick.open": {
    label: "Quick Open File…",
    category: "Go",
    description: "Open a file by name, ranked from the index's candidates.",
    keywords: ["file", "open", "quick", "goto"],
    when: "whenWorkspace",
    repeatable: false,
    action: "opens quick open",
  },
  "file.save": {
    label: "Save File",
    category: "File",
    description: "Save the focused editor buffer.",
    keywords: ["save", "write", "file"],
    when: "whenTab",
    repeatable: false,
    action: "saves the active document",
  },
  "tab.close": {
    label: "Close Editor",
    category: "File",
    description: "Close the active tab.",
    keywords: ["close", "tab", "editor"],
    when: "whenTab",
    repeatable: false,
    action: "closes the active tab",
  },
  "tab.next": {
    label: "Next Tab",
    category: "View",
    description: "Activate the next open tab.",
    keywords: ["tab", "next", "cycle"],
    when: "whenTab",
    repeatable: true,
    action: "activates the next tab",
  },
  "tab.previous": {
    label: "Previous Tab",
    category: "View",
    description: "Activate the previous open tab.",
    keywords: ["tab", "previous", "cycle"],
    when: "whenTab",
    repeatable: true,
    action: "activates the previous tab",
  },
  "workspace.open": {
    label: "Open Workspace…",
    category: "File",
    description: "Choose a folder and register it as a workspace.",
    keywords: ["folder", "open", "add", "register"],
    when: "always",
    repeatable: false,
    action: "opens the folder chooser",
  },
  "workspace.refresh": {
    label: "Refresh Workspaces and Files",
    category: "Workspace",
    description: "Reload the workspace list and file listings.",
    keywords: ["reload", "refresh", "resync"],
    when: "whenEngineReady",
    repeatable: false,
    action: "refreshes workspaces and files",
  },
  "workspace.trust": {
    label: "Trust Workspace",
    category: "Workspace",
    description: "Trust the active workspace so jobs and workspace settings apply.",
    keywords: ["trust", "workspace", "security"],
    when: "whenWorkspace",
    repeatable: false,
    action: "trusts the active workspace",
  },
  "sidebar.focus": {
    label: "Focus Sidebar",
    category: "View",
    description: "Move focus to the workspace/file sidebar.",
    keywords: ["sidebar", "explorer", "focus"],
    when: "always",
    repeatable: false,
    action: "focuses the sidebar",
  },
  "sidebar.toggle": {
    label: "Toggle Sidebar",
    category: "View",
    description: "Hide or show the sidebar.",
    keywords: ["sidebar", "hide", "show"],
    when: "always",
    repeatable: false,
    action: "toggles the sidebar",
  },
  "view.explorer": {
    label: "Show Explorer",
    category: "View",
    description: "Switch the sidebar to the file explorer.",
    keywords: ["explorer", "files", "tree"],
    when: "always",
    repeatable: false,
    action: "shows the explorer",
  },
  "view.search": {
    label: "Show Search",
    category: "View",
    description: "Switch the sidebar to quick open/search.",
    keywords: ["search", "find", "files"],
    when: "always",
    repeatable: false,
    action: "shows search",
  },
  "view.home": {
    label: "Show Home",
    category: "Go",
    description: "The welcome surface: recent workspaces, start checklist, setup.",
    keywords: ["home", "welcome", "start"],
    when: "always",
    repeatable: false,
    action: "shows Home",
  },
  "view.doctor": {
    label: "Check My Setup",
    category: "Help",
    description: "Run the doctor checks: engine, contract, data dir, settings, keymap.",
    keywords: ["doctor", "diagnostics", "check", "setup", "health"],
    when: "always",
    repeatable: false,
    action: "runs the doctor",
  },
  "activity.agents": {
    label: "Show Agents",
    category: "View",
    description: "Open the Agents activity.",
    keywords: ["agents", "acp", "chat"],
    when: "always",
    repeatable: false,
    action: "shows agents",
  },
  "activity.library": {
    label: "Show Library",
    category: "View",
    description: "Open the scrap library.",
    keywords: ["library", "scraps", "records"],
    when: "always",
    repeatable: false,
    action: "shows the library",
  },
  "activity.receipts": {
    label: "Show Receipts",
    category: "View",
    description: "Open the receipts list.",
    keywords: ["receipts", "claims", "evidence"],
    when: "always",
    repeatable: false,
    action: "shows receipts",
  },
  "activity.jobs": {
    label: "Show Jobs",
    category: "View",
    description: "Open durable jobs.",
    keywords: ["jobs", "queue", "logs"],
    when: "always",
    repeatable: false,
    action: "shows jobs",
  },
  "activity.problems": {
    label: "Show Problems",
    category: "View",
    description: "Open check results.",
    keywords: ["problems", "diagnostics", "errors"],
    when: "always",
    repeatable: false,
    action: "shows problems",
  },
  "activity.workflows": {
    label: "Show Workflows",
    category: "View",
    description: "Open workflow runs and gates.",
    keywords: ["workflows", "gates", "runs"],
    when: "always",
    repeatable: false,
    action: "shows workflows",
  },
  "activity.changes": {
    label: "Show Changes",
    category: "View",
    description: "Open staged changes.",
    keywords: ["changes", "stage", "diff", "apply"],
    when: "always",
    repeatable: false,
    action: "shows changes",
  },
  "activity.tools": {
    label: "Show Tools",
    category: "View",
    description: "Open the tools activity (tasks, tools, convert, recipes, scan).",
    keywords: ["tools", "tasks", "convert", "recipes"],
    when: "always",
    repeatable: false,
    action: "shows tools",
  },
  "dock.debug": {
    label: "Toggle Debug Dock",
    category: "View",
    description: "Open or close the debug dock.",
    keywords: ["debug", "dock", "breakpoints"],
    when: "always",
    repeatable: false,
    action: "toggles the debug dock",
  },
  "dock.tasks": {
    label: "Toggle Tasks Dock",
    category: "View",
    description: "Open or close the tasks dock.",
    keywords: ["tasks", "dock", "runner"],
    when: "always",
    repeatable: false,
    action: "toggles the tasks dock",
  },
  "dock.tools": {
    label: "Toggle Tools Dock",
    category: "View",
    description: "Open or close the tools dock.",
    keywords: ["tools", "dock"],
    when: "always",
    repeatable: false,
    action: "toggles the tools dock",
  },
  "dock.output": {
    label: "Toggle Output Dock",
    category: "View",
    description: "Open or close the output dock.",
    keywords: ["output", "dock", "log"],
    when: "always",
    repeatable: false,
    action: "toggles the output dock",
  },
  "dock.terminal": {
    label: "Toggle Terminal Dock",
    category: "View",
    description:
      "Open the durable terminal: sessions, the agent/TUI launcher, the needs-you inbox and transcripts.",
    keywords: ["terminal", "shell", "agents", "pty", "dock"],
    when: "always",
    repeatable: false,
    action: "toggles the terminal dock",
  },
  "settings.open": {
    label: "Settings",
    category: "Preferences",
    description: "Open the settings surface.",
    keywords: ["settings", "preferences", "options", "configure"],
    when: "always",
    repeatable: false,
    action: "opens settings",
  },
  "settings.openFile": {
    label: "Open settings.json",
    category: "Preferences",
    description: "Edit the user settings file directly.",
    keywords: ["settings", "json", "file"],
    when: "always",
    repeatable: false,
    action: "opens settings.json",
  },
  "settings.reset": {
    label: "Reset Settings",
    category: "Preferences",
    description: "Restore every setting to its compiled default.",
    keywords: ["reset", "settings", "defaults"],
    when: "always",
    repeatable: false,
    action: "resets settings",
  },
  "keymap.open": {
    label: "Keyboard Shortcuts",
    category: "Preferences",
    description: "Open the keybinding editor.",
    keywords: ["keyboard", "shortcuts", "keymap", "bindings"],
    when: "always",
    repeatable: false,
    action: "opens the keybinding editor",
  },
  "keymap.openFile": {
    label: "Open keymap.json",
    category: "Preferences",
    description: "Edit the user keymap file directly.",
    keywords: ["keymap", "json", "file"],
    when: "always",
    repeatable: false,
    action: "opens keymap.json",
  },
  "keymap.inspect": {
    label: "Developer: Inspect Key Binding",
    category: "Developer",
    description: "Record a chord and see every binding, its context and which one wins.",
    keywords: ["inspect", "chord", "binding", "developer"],
    when: "always",
    repeatable: false,
    action: "opens the key binding inspector",
  },
  "keymap.reset": {
    label: "Reset Keymap",
    category: "Preferences",
    description: "Remove every user binding, keeping the compiled defaults.",
    keywords: ["reset", "keymap", "defaults"],
    when: "always",
    repeatable: false,
    action: "resets the keymap",
  },
  "keymap.importOld": {
    label: "Import Old Keymap",
    category: "Preferences",
    description: "One-time non-destructive import of the previous codedon keymap.",
    keywords: ["import", "keymap", "old", "migrate"],
    when: "always",
    repeatable: false,
    action: "imports the old keymap",
  },
  "theme.toggle": {
    label: "Toggle Theme",
    category: "Preferences",
    description: "Cycle the theme: system, dark, light.",
    keywords: ["theme", "dark", "light", "system", "appearance"],
    when: "always",
    repeatable: false,
    action: "cycles the theme",
  },
  "appearance.motion.toggle": {
    label: "Toggle Reduced Motion",
    category: "Preferences",
    description: "Cycle motion: system, reduce, full.",
    keywords: ["motion", "animation", "reduce", "accessibility"],
    when: "always",
    repeatable: false,
    action: "cycles the motion preference",
  },
  "appearance.density.toggle": {
    label: "Toggle Density",
    category: "Preferences",
    description: "Cycle density: comfortable, compact.",
    keywords: ["density", "compact", "spacing"],
    when: "always",
    repeatable: false,
    action: "cycles the density preference",
  },
  "editor.minimap.toggle": {
    label: "Toggle Minimap",
    category: "View",
    description: "Show or hide the document overview on the editor's right edge.",
    keywords: ["minimap", "overview", "map", "editor", "navigate"],
    when: "always",
    repeatable: false,
    action: "toggles the editor minimap setting",
  },
  "help.shortcuts": {
    label: "Keyboard Shortcuts Reference",
    category: "Help",
    description: "Every binding, grouped by category, with the live chord.",
    keywords: ["shortcuts", "keyboard", "reference"],
    when: "always",
    repeatable: false,
    action: "opens the shortcut reference",
  },
  "help.copyDiagnostics": {
    label: "Copy Diagnostics",
    category: "Help",
    description: "Copy a redacted support document to the clipboard.",
    keywords: ["diagnostics", "copy", "support"],
    when: "always",
    repeatable: false,
    action: "copies the diagnostics document",
  },
  "help.revealLogs": {
    label: "Reveal Logs",
    category: "Help",
    description: "Open the shell's log folder in the platform file manager.",
    keywords: ["logs", "reveal", "folder"],
    when: "always",
    repeatable: false,
    action: "reveals the logs",
  },
  "help.resetOnboarding": {
    label: "Reset Onboarding",
    category: "Help",
    description: "Show the five-step start checklist again.",
    keywords: ["onboarding", "reset", "start"],
    when: "always",
    repeatable: false,
    action: "resets onboarding",
  },
  "about.open": {
    label: "About codedon",
    category: "Help",
    description: "Version, commit, contract, licences and update status.",
    keywords: ["about", "version", "licences", "support"],
    when: "always",
    repeatable: false,
    action: "opens About",
  },
  "about.licences": {
    label: "Third-Party Licences",
    category: "Help",
    description: "The bundled licence texts and attributions.",
    keywords: ["licence", "license", "attribution"],
    when: "always",
    repeatable: false,
    action: "opens the licences",
  },
  "engine.restart": {
    label: "Restart Engine",
    category: "Engine",
    description: "Restart the engine daemon (subject to the idle gate).",
    keywords: ["engine", "daemon", "restart", "reconnect"],
    when: "always",
    repeatable: false,
    action: "restarts the engine",
  },
  "onboarding.skip": {
    label: "Skip Start Checklist",
    category: "Help",
    description: "Hide the start checklist; it can be shown again in Settings.",
    keywords: ["onboarding", "skip", "hide"],
    when: "always",
    repeatable: false,
    action: "skips onboarding",
  },
};

/** Every command id, in declaration order (the palette's fallback ordering). */
export const COMMAND_IDS = Object.keys(COMMANDS) as CommandId[];

/** Look up a spec (unknown ids from a stale snapshot are ignored, never invented). */
export function commandSpec(id: string): CommandSpec | undefined {
  return (COMMANDS as Record<string, CommandSpec>)[id];
}

/** The label for a command id (falls back to the id so a debug row is never blank). */
export function commandLabel(id: string): string {
  return commandSpec(id)?.label ?? id;
}

/** Does this command category appear in the keybinding editor? */
export function commandCategories(): string[] {
  const seen: string[] = [];
  for (const id of COMMAND_IDS) {
    const category = COMMANDS[id].category;
    if (!seen.includes(category)) {
      seen.push(category);
    }
  }
  return seen;
}
