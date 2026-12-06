/**
 * The command runtime (phase B6): the one place that turns a `CommandId` into side effects.
 *
 * Menu clicks (`command:invoke`), palette rows and keypresses all reach `run()`; the dispatcher's
 * dedupe window makes one physical keypress run a command exactly once even when both the renderer
 * keydown and the native menu accelerator fire. Settings/keymap/doctor/home side effects also live
 * here so the components stay render-only (the repo's boundary rule: `lib/model/**` is
 * framework-free, `components/**` renders).
 */
import type { CommandClient } from "../api/commands";
import type { Action, Activity, ShellState } from "./shellReducer";
import { COMMANDS, type CommandId } from "./commands";
import { composeDoctor, diagnosticsDocument, type DoctorInput } from "./doctor";
import { markOnboardingStep, ONBOARDING_STEPS } from "./home";
import {
  chordFromEvent,
  SequenceMatcher,
  type KeymapContext,
  type KeymapSnapshot,
  type KeyboardEventLike,
} from "./keymap";
import type { DispatchSource } from "./keymapDispatcher";
import { CommandDispatcher } from "./keymapDispatcher";
import { parsePrefix, type PaletteMode } from "./quickOpen";
import { stepSwitcher, switcherOrder } from "./mru";
import { keymapExportDocument, parseKeymapImport } from "./keymapEditor";
import type { SettingsSnapshot } from "./settings";

/** The controller surface the runtime needs (implemented by `shellController`). */
export interface CommandHost {
  client: CommandClient;
  dispatch(action: Action): void;
  getState(): ShellState;
  announce(text: string): void;
  openWorkspaceDialog(): Promise<void>;
  openFile(workspace: string, path: string): Promise<void>;
  activateTab(id: string): Promise<void>;
  closeTab(id: string): Promise<void>;
  saveActive(): Promise<void>;
  refreshWorkspaces(): Promise<void>;
  restartEngine(): Promise<void>;
  trustWorkspace(workspace: string): Promise<void>;
  setActivity(activity: Activity): void;
  openSettingsAbout(): void;
  closeAbout(): void;
}

const DEDUPE_WINDOW_MS = 50;
const PRECISION_WINDOW_MS = 2_000;

/** The workspace whose settings scope applies: the active tab's, else the most recently opened. */
export function activeWorkspaceId(state: ShellState): string | null {
  if (state.activeWorkspace !== null) {
    return state.activeWorkspace;
  }
  const active = state.tabs.tabs.find((tab) => tab.id === state.tabs.activeId) ?? null;
  if (active !== null) {
    return active.workspace;
  }
  const open = state.workspaces.openIds.at(-1);
  if (open !== undefined) {
    return open;
  }
  return state.workspaces.items.at(-1)?.id ?? null;
}

/** The context stack for the keymatcher (which surface has focus). */
export function contextStack(state: ShellState): KeymapContext[] {
  const stack: KeymapContext[] = ["global"];
  if (state.workspaces.items.length > 0) {
    stack.push("workspace");
  }
  if (state.paletteOpen || state.activity === "settings") {
    stack.push("panel");
  }
  if (state.activity === "search") {
    stack.push("search");
  }
  if (state.aboutOpen) {
    stack.push("dialog");
  } else if (
    state.tabs.tabs.length > 0 &&
    (state.activity === "explorer" || state.activity === "search")
  ) {
    stack.push("editor");
  }
  if (state.bottom === "terminal") {
    stack.push("terminal");
  }
  return stack;
}

/** The outcome of importing a keymap file through the editor. */
export interface KeymapImportResult {
  applied: number;
  refused: number;
  problems: string[];
}

/** The command runtime. */
export interface CommandRuntime {
  run(command: string, source?: DispatchSource): void;
  handleKeyDown(event: KeyboardEventLike): boolean;
  tick(): void;
  loadSettings(): Promise<void>;
  refreshKeymap(): Promise<void>;
  applyAppearance(snapshot: SettingsSnapshot | null): void;
  setSetting(id: string, value: unknown, scope?: "user" | "workspace"): Promise<void>;
  removeSetting(id: string, scope?: "user" | "workspace"): Promise<void>;
  resetSettings(): Promise<void>;
  resetKeymap(): Promise<void>;
  setBinding(command: string, sequence: string, context: string): Promise<boolean>;
  removeBinding(command: string): Promise<void>;
  importKeymap(): Promise<void>;
  importKeymapDocument(text: string): Promise<KeymapImportResult>;
  exportKeymap(): Promise<void>;
  inspectKeymap(sequence: string, contexts: string[]): Promise<void>;
  runDoctor(): Promise<void>;
  /** Re-read `update_status` and dispatch it (after an update action). */
  refreshUpdate(): Promise<void>;
  copyDiagnostics(): Promise<void>;
  revealLogs(): Promise<void>;
  markStep(step: string): void;
  skipOnboarding(): Promise<void>;
  resetOnboarding(): Promise<void>;
  toggleTheme(): Promise<void>;
  toggleMotion(): Promise<void>;
  toggleDensity(): Promise<void>;
  paletteSearch(mode: PaletteMode, query: string): Promise<void>;
  refreshHome(): Promise<void>;
  persistSession(): void;
  restoreSession(): Promise<void>;
}

/** Build the runtime over the controller's host surface. */
export function createCommandRuntime(host: CommandHost): CommandRuntime {
  const dispatcher = new CommandDispatcher((command) => {
    execute(command);
  });
  let matcher: SequenceMatcher | null = null;
  /** The snapshot the matcher was built from: a rebind/reset replaces it, so the matcher must too. */
  let matcherSnapshot: KeymapSnapshot | null = null;
  let sessionTimer: ReturnType<typeof setTimeout> | null = null;
  let paletteRequest = 0;
  let pendingListFetch: ReturnType<typeof setTimeout> | null = null;

  const state = (): ShellState => host.getState();

  const announce = (text: string): void => {
    host.announce(text);
  };

  const activeWorkspace = (): string | null => activeWorkspaceId(state());

  const trustedWorkspace = (): boolean => {
    const id = activeWorkspace();
    if (id === null) {
      return false;
    }
    return state().workspaces.items.find((workspace) => workspace.id === id)?.trusted ?? false;
  };

  /**
   * The runtime is DOM-free (`src/lib/**` runs in Vitest/node): the AppShell's effect watches the
   * settings snapshot and applies `data-theme`/`data-density`/`data-motion`. Kept as a no-op here so
   * the call sites stay one line.
   */
  const applyAppearance = (_snapshot: SettingsSnapshot | null): void => {
    // The AppShell effect owns the DOM (see `AppShell.tsx`).
  };

  const markStep = (step: string): void => {
    const snapshot = state().settings;
    if (snapshot === null) {
      return;
    }
    const onboarding = snapshot.effective.onboarding;
    if (onboarding.completed.includes(step)) {
      return;
    }
    const next = markOnboardingStep(onboarding, step);
    if (next.completed.length === onboarding.completed.length) {
      return;
    }
    void host.client
      .settingsSet({
        id: "onboarding.completed",
        value: next.completed,
        scope: "user",
        workspaceTrusted: false,
      })
      .then((fresh) => {
        host.dispatch({ type: "settings/snapshot", snapshot: fresh });
        announce(
          `Start checklist: ${ONBOARDING_STEPS.find((candidate) => candidate.id === step)?.label ?? step} done.`,
        );
      })
      .catch(() => undefined);
  };

  const persistSession = (): void => {
    if (sessionTimer !== null) {
      clearTimeout(sessionTimer);
    }
    sessionTimer = setTimeout(() => {
      const snapshot = state().settings;
      if (snapshot === null || !snapshot.effective.workspace.restoreSession) {
        return;
      }
      const tabs = state()
        .tabs.tabs.map((tab) => ({ workspace: tab.workspace, path: tab.path }))
        .slice(0, 20);
      const active = Math.max(
        0,
        state().tabs.tabs.findIndex((tab) => tab.id === state().tabs.activeId),
      );
      void host.client
        .settingsSet({
          id: "session.tabs",
          value: tabs,
          scope: "user",
          workspaceTrusted: false,
        })
        .then(() => {
          if (active < tabs.length) {
            return host.client.settingsSet({
              id: "session.active",
              value: active,
              scope: "user",
              workspaceTrusted: false,
            });
          }
          return null;
        })
        .catch(() => undefined);
    }, 400);
  };

  /** Load the settings snapshot, schema and keymap, and apply the theme. */
  const loadSettings = async (): Promise<void> => {
    const workspace = activeWorkspace();
    try {
      const [snapshot, schema, keymap, update] = await Promise.all([
        host.client.settingsGet(workspace ?? undefined, trustedWorkspace()),
        host.client.settingsSchema(),
        host.client.keymapGet(),
        host.client.updateStatus().catch(() => null),
      ]);
      host.dispatch({ type: "settings/snapshot", snapshot });
      host.dispatch({ type: "settings/schema", schema });
      host.dispatch({ type: "settings/keymap", keymap });
      if (update !== null && update !== undefined) {
        host.dispatch({ type: "settings/update", status: update });
      }
      applyAppearance(snapshot);
    } catch (error) {
      announce(
        `Settings could not be loaded: ${error instanceof Error ? error.message : String(error)}`,
      );
    }
  };

  const refreshKeymap = async (): Promise<void> => {
    try {
      const keymap = await host.client.keymapGet();
      host.dispatch({ type: "settings/keymap", keymap });
    } catch (error) {
      announce(
        `The keymap could not be loaded: ${error instanceof Error ? error.message : String(error)}`,
      );
    }
  };

  const setSetting = async (
    id: string,
    value: unknown,
    scope: "user" | "workspace" = "user",
  ): Promise<void> => {
    const snapshot = state().settings;
    const workspace = scope === "workspace" ? activeWorkspace() : null;
    if (scope === "workspace" && workspace === null) {
      announce("Open a workspace to edit its settings.");
      return;
    }
    const digest = snapshot?.files.find((file) => file.scope === scope)?.digest;
    try {
      const fresh = await host.client.settingsSet({
        id,
        value,
        scope,
        workspaceTrusted: trustedWorkspace(),
        ...(workspace === null ? {} : { workspace }),
        ...(digest === undefined ? {} : { expectedDigest: digest }),
      });
      host.dispatch({ type: "settings/snapshot", snapshot: fresh });
      applyAppearance(fresh);
    } catch (error) {
      announce(`Settings write refused: ${error instanceof Error ? error.message : String(error)}`);
    }
  };

  const removeSetting = async (id: string, scope: "user" | "workspace" = "user"): Promise<void> => {
    const snapshot = state().settings;
    const workspace = scope === "workspace" ? activeWorkspace() : null;
    const digest = snapshot?.files.find((file) => file.scope === scope)?.digest;
    try {
      const fresh = await host.client.settingsRemove({
        id,
        scope,
        workspaceTrusted: trustedWorkspace(),
        ...(workspace === null ? {} : { workspace }),
        ...(digest === undefined ? {} : { expectedDigest: digest }),
      });
      host.dispatch({ type: "settings/snapshot", snapshot: fresh });
      applyAppearance(fresh);
    } catch (error) {
      announce(`Settings reset refused: ${error instanceof Error ? error.message : String(error)}`);
    }
  };

  const resetSettings = async (): Promise<void> => {
    try {
      const fresh = await host.client.settingsReset();
      host.dispatch({ type: "settings/snapshot", snapshot: fresh });
      applyAppearance(fresh);
      announce("Settings reset to their defaults.");
    } catch (error) {
      announce(`Settings reset refused: ${error instanceof Error ? error.message : String(error)}`);
    }
  };

  const toggleTheme = async (): Promise<void> => {
    const current = state().settings?.effective.appearance.theme ?? "dark";
    const { nextTheme } = await import("./settings");
    const theme = nextTheme(current);
    await setSetting("appearance.theme", theme);
    announce(`Theme: ${theme}.`);
  };

  const toggleMotion = async (): Promise<void> => {
    const current = state().settings?.effective.appearance.motion ?? "system";
    const cycle = ["system", "reduce", "full"] as const;
    const index = cycle.indexOf(current as (typeof cycle)[number]);
    await setSetting("appearance.motion", cycle[(index + 1) % cycle.length]!);
  };

  const toggleDensity = async (): Promise<void> => {
    const current = state().settings?.effective.appearance.density ?? "comfortable";
    await setSetting("appearance.density", current === "comfortable" ? "compact" : "comfortable");
  };

  /** `editor.minimap.toggle`: persist the setting; the Editor reconfigures the live views. */
  const toggleMinimap = async (): Promise<void> => {
    const current = state().settings?.effective.editor.minimap ?? true;
    await setSetting("editor.minimap", !current);
    announce(`Minimap: ${current ? "off" : "on"}.`);
  };

  /** Debounced quick-open fetch (60 ms; never one request per keystroke beyond that). */
  const paletteSearch = async (mode: PaletteMode, query: string): Promise<void> => {
    if (mode === "palette") {
      return;
    }
    const prefix = parsePrefix(query);
    const text = prefix.prefix === null ? query.trim() : prefix.text;
    if (pendingListFetch !== null) {
      clearTimeout(pendingListFetch);
      pendingListFetch = null;
    }
    const request = ++paletteRequest;
    const run = async (): Promise<void> => {
      const workspace = activeWorkspace();
      const recent =
        workspace === null
          ? null
          : await host.client.recentFiles({ workspace, limit: 50 }).catch(() => null);
      if (request !== paletteRequest) {
        return;
      }
      host.dispatch({
        type: "palette/candidates",
        recent: recent?.files ?? [],
        files: [],
        symbols: [],
        truncatedFiles: false,
        truncatedSymbols: false,
      });
      if (workspace === null || text.length < 2 || prefix.mode === "commands") {
        return;
      }
      const [paths, symbols] = await Promise.all([
        host.client
          .searchPaths({ workspace, q: text, limit: 200 })
          .catch(() => ({ candidates: [], truncated: false })),
        prefix.mode === "content"
          ? Promise.resolve({ hits: [], truncated: false, duration_ms: 0 })
          : host.client
              .searchSymbols({ workspace, q: text, limit: 100 })
              .catch(() => ({ hits: [], truncated: false, duration_ms: 0 })),
      ]);
      if (request !== paletteRequest) {
        return;
      }
      host.dispatch({
        type: "palette/candidates",
        recent: recent?.files ?? [],
        files: paths.candidates,
        symbols: symbols.hits,
        truncatedFiles: paths.truncated,
        truncatedSymbols: symbols.truncated,
      });
    };
    if (text.length < 2) {
      await run();
      return;
    }
    pendingListFetch = setTimeout(() => {
      void run();
    }, 60);
  };

  const refreshHome = async (): Promise<void> => {
    await host.refreshWorkspaces();
    const workspace = activeWorkspace();
    if (workspace === null) {
      return;
    }
    try {
      const recent = await host.client.recentFiles({ workspace, limit: 20 }).catch(() => null);
      host.dispatch({ type: "home/data", recentFiles: recent?.files ?? [] });
    } catch {
      // Home keeps its honest empty states.
    }
  };

  const refreshUpdate = async (): Promise<void> => {
    const status = await host.client.updateStatus().catch(() => null);
    if (status !== null) {
      host.dispatch({ type: "settings/update", status });
    }
  };

  const runDoctor = async (): Promise<void> => {
    const current = state();
    const [appInfo, probe, update, crash] = await Promise.all([
      host.client.appInfo().catch(() => null),
      host.client.diagnosticsProbe().catch(() => null),
      host.client.updateStatus().catch(() => null),
      host.client.crashStatus().catch(() => null),
    ]);
    const timedOut: string[] = [];
    const engine = current.engine.status;
    const input: DoctorInput = {
      shell:
        appInfo === null || appInfo === undefined
          ? null
          : {
              version: appInfo.version,
              commit: appInfo.commit,
              platform: appInfo.platform,
              arch: appInfo.arch,
            },
      engine:
        engine === null || engine === undefined
          ? null
          : {
              state: engine.state,
              lastError: engine.lastError?.message ?? null,
              health: engine.health ?? null,
              shellContractRevision: appInfo?.schemaRevision ?? 0,
            },
      dataDirProbe: probe,
      engineBinary: appInfo?.engineBinary ?? null,
      logTail: engine?.diagnostics?.stderrTail ?? [],
      settings: current.settings,
      keymap: current.keymap,
      index: null,
      lsp: null,
      terminal: null,
      mcp: null,
      workspaces: current.workspaces.items.map((workspace) => ({
        name: workspace.name,
        trusted: workspace.trusted,
      })),
      update:
        update === null || update === undefined
          ? null
          : update.state === "unconfigured"
            ? { state: update.state, reason: update.reason }
            : { state: update.state },
      crash:
        crash === null || crash === undefined
          ? null
          : {
              monitor: crash.monitor,
              records: crash.records.length,
              unacknowledged: crash.unacknowledged,
            },
      timedOut,
    };
    const report = composeDoctor(input);
    host.dispatch({ type: "settings/doctor", report });
    if (update !== null && update !== undefined) {
      host.dispatch({ type: "settings/update", status: update });
    }
    // Persist "last checked" (the setting is internal; the row shows it on About/Home).
    const now = new Date().toISOString();
    void host.client
      .settingsSet({
        id: "diagnostics.lastRunAt",
        value: now,
        scope: "user",
        workspaceTrusted: false,
      })
      .then((snapshot) => {
        host.dispatch({ type: "settings/snapshot", snapshot });
        const digest = snapshot.files.find((file) => file.scope === "user")?.digest;
        return host.client.settingsSet({
          id: "diagnostics.lastCounts",
          value: report.counts,
          scope: "user",
          workspaceTrusted: false,
          ...(digest === undefined ? {} : { expectedDigest: digest }),
        });
      })
      .then((snapshot) => host.dispatch({ type: "settings/snapshot", snapshot }))
      .catch(() => undefined);
    announce(report.countsLine);
  };

  const copyDiagnostics = async (): Promise<void> => {
    const current = state();
    const report =
      current.doctor ??
      composeDoctor({
        shell: null,
        engine: null,
        dataDirProbe: null,
        engineBinary: null,
        logTail: [],
        settings: current.settings,
        keymap: current.keymap,
        index: null,
        lsp: null,
        terminal: null,
        mcp: null,
        workspaces: null,
        update: null,
        crash: null,
        timedOut: [],
      });
    const document = diagnosticsDocument(
      {
        shell: null,
        engine: null,
        dataDirProbe: null,
        engineBinary: null,
        logTail: current.engine.status?.diagnostics?.stderrTail ?? [],
        settings: current.settings,
        keymap: current.keymap,
        index: null,
        lsp: null,
        terminal: null,
        mcp: null,
        workspaces: null,
        update: null,
        crash: null,
        timedOut: [],
      },
      report,
    );
    await host.client.clipboardWriteText(document).catch(() => undefined);
    announce("Diagnostics copied to the clipboard.");
  };

  const revealLogs = async (): Promise<void> => {
    const logPath = state().engine.status?.diagnostics?.logPath;
    if (logPath === undefined || logPath === null || logPath.length === 0) {
      announce("The engine log path is not known yet.");
      return;
    }
    await host.client.clipboardWriteText(logPath).catch(() => undefined);
    announce(`Log path copied: ${logPath}`);
  };

  const resetOnboarding = async (): Promise<void> => {
    await setSetting("onboarding.completed", []);
    await setSetting("onboarding.skipped", false);
    announce("Onboarding reset.");
  };

  const skipOnboarding = async (): Promise<void> => {
    await setSetting("onboarding.skipped", true);
  };

  const resetKeymap = async (): Promise<void> => {
    try {
      const keymap = await host.client.keymapReset();
      host.dispatch({ type: "settings/keymap", keymap });
      announce("Keymap reset to the defaults.");
    } catch (error) {
      announce(`Keymap reset refused: ${error instanceof Error ? error.message : String(error)}`);
    }
  };

  const setBinding = async (
    command: string,
    sequence: string,
    context: string,
  ): Promise<boolean> => {
    const digest = state().keymap?.sources.find((source) => source.layer === "user")?.digest;
    try {
      const keymap = await host.client.keymapSetBinding({
        command,
        sequence,
        context,
        ...(digest === undefined ? {} : { expectedDigest: digest }),
      });
      host.dispatch({ type: "settings/keymap", keymap });
      return true;
    } catch (error) {
      announce(`Key binding refused: ${error instanceof Error ? error.message : String(error)}`);
      return false;
    }
  };

  const removeBinding = async (command: string): Promise<void> => {
    const digest = state().keymap?.sources.find((source) => source.layer === "user")?.digest;
    try {
      const keymap = await host.client.keymapRemoveBinding({
        command,
        ...(digest === undefined ? {} : { expectedDigest: digest }),
      });
      host.dispatch({ type: "settings/keymap", keymap });
    } catch (error) {
      announce(
        `Key binding reset refused: ${error instanceof Error ? error.message : String(error)}`,
      );
    }
  };

  const importKeymap = async (): Promise<void> => {
    try {
      await host.client.keymapImportOld();
      await refreshKeymap();
      announce("Previous keymap imported.");
    } catch (error) {
      announce(`Keymap import refused: ${error instanceof Error ? error.message : String(error)}`);
    }
  };

  /**
   * Export the live bindings as an importable `keymap.json` document (clipboard). The shell is the
   * only writer of the file, so the export is a *portable value*, not a second writer: a user can
   * paste it into `keymap.json` (or import it on another machine) and the resolver re-validates it.
   */
  const exportKeymap = async (): Promise<void> => {
    const snapshot = state().keymap;
    if (snapshot === null) {
      announce("The keymap is still loading; try again in a moment.");
      return;
    }
    try {
      await host.client.clipboardWriteText(keymapExportDocument(snapshot));
      const count = snapshot.bindings.length;
      announce(`Copied ${count} key binding${count === 1 ? "" : "s"} to the clipboard as JSON.`);
    } catch (error) {
      announce(`Keymap export refused: ${error instanceof Error ? error.message : String(error)}`);
    }
  };

  /**
   * Import a `keymap.json` document: parse/validate it against the live snapshot (shape, contexts,
   * command ids, chords, reserved chords, duplicate claims), then write each binding through the
   * shell's validated command. A refused binding is reported, never silently dropped.
   */
  const importKeymapDocument = async (text: string): Promise<KeymapImportResult> => {
    const snapshot = state().keymap;
    if (snapshot === null) {
      return {
        applied: 0,
        refused: 0,
        problems: ["The keymap is still loading; try again in a moment."],
      };
    }
    const plan = parseKeymapImport(text, snapshot);
    const problems = [...plan.problems];
    let applied = 0;
    let refused = plan.refused;
    for (const binding of plan.bindings) {
      const ok = await setBinding(binding.command, binding.sequence, binding.context);
      if (ok) {
        applied += 1;
      } else {
        refused += 1;
        problems.push(`${binding.sequence} (${binding.command}) was refused by the shell.`);
      }
    }
    announce(
      applied === 0
        ? `No key bindings imported${refused > 0 ? `; ${refused} refused` : ""}.`
        : `Imported ${applied} key binding${applied === 1 ? "" : "s"}${
            refused > 0 ? `; ${refused} refused` : ""
          }.`,
    );
    return { applied, refused, problems };
  };

  const inspectKeymap = async (sequence: string, contexts: string[]): Promise<void> => {
    try {
      const inspection = await host.client.keymapInspect({ sequence, contexts });
      host.dispatch({ type: "settings/inspection", inspection });
    } catch (error) {
      announce(
        `Key binding inspection refused: ${error instanceof Error ? error.message : String(error)}`,
      );
    }
  };

  const restoreSession = async (): Promise<void> => {
    const snapshot = state().settings;
    if (snapshot === null || !snapshot.effective.workspace.restoreSession) {
      return;
    }
    const session = snapshot.effective.session;
    if (session.version !== 1 || session.tabs.length === 0) {
      return;
    }
    const registered = new Set(state().workspaces.items.map((workspace) => workspace.id));
    let restored = 0;
    let skipped = 0;
    for (const tab of session.tabs.slice(0, 20)) {
      if (!registered.has(tab.workspace)) {
        skipped += 1;
        continue;
      }
      try {
        await host.openFile(tab.workspace, tab.path);
        restored += 1;
      } catch {
        skipped += 1;
      }
    }
    if (restored > 0) {
      announce(
        `Restored ${restored} tab${restored === 1 ? "" : "s"}${skipped > 0 ? ` · ${skipped} skipped (file missing)` : ""}.`,
      );
    }
  };

  /** The one command switch: every intent has exactly one implementation. */
  const execute = (command: string): void => {
    const current = state();
    switch (command as CommandId) {
      case "command.palette":
      case "command.palette.unified":
        host.dispatch({
          type: "palette/open",
          mode: command === "command.palette" ? "palette" : "unified",
        });
        return;
      case "quick.open":
        host.dispatch({ type: "palette/open", mode: "quickopen" });
        return;
      case "file.save":
        void host.saveActive();
        return;
      case "tab.close":
        if (current.tabs.activeId !== null) {
          void host.closeTab(current.tabs.activeId);
        }
        return;
      case "tab.next":
      case "tab.previous": {
        if (current.tabs.tabs.length === 0) {
          return;
        }
        const delta = command === "tab.next" ? 1 : -1;
        const tabIds = current.tabs.tabs.map((tab) => tab.id);
        const switcher = current.mru.switcher;
        if (switcher === null) {
          // First press: open a frozen session ordered by use, with the highlighted row one step
          // from the active tab (Ctrl+Tab → previous tab, Ctrl+Shift+Tab → oldest).
          const order = switcherOrder(current.mru.order, tabIds, current.tabs.activeId);
          if (order.length === 0) {
            return;
          }
          const index = delta > 0 ? stepSwitcher(0, order.length, 1) : order.length - 1;
          const target = order[index] ?? null;
          host.dispatch({ type: "mru/switcher", switcher: { open: true, order, index } });
          if (target !== null && target !== current.tabs.activeId) {
            void host.activateTab(target);
          }
          return;
        }
        // A later press walks the frozen order; a closed tab is skipped without losing the anchor.
        const order = switcher.order.filter((id) => tabIds.includes(id));
        if (order.length === 0) {
          host.dispatch({ type: "mru/switcher", switcher: null });
          return;
        }
        const index = stepSwitcher(switcher.index, order.length, delta);
        const target = order[index] ?? null;
        host.dispatch({ type: "mru/switcher", switcher: { open: true, order, index } });
        if (target !== null && target !== current.tabs.activeId) {
          void host.activateTab(target);
        }
        return;
      }
      case "workspace.open":
        void host.openWorkspaceDialog();
        return;
      case "workspace.refresh":
        void host.refreshWorkspaces();
        return;
      case "workspace.trust": {
        const workspace = activeWorkspace();
        if (workspace !== null) {
          void host.trustWorkspace(workspace);
        }
        return;
      }
      case "sidebar.focus":
        host.dispatch({ type: "sidebar/show" });
        host.dispatch({ type: "activity/set", activity: "explorer" });
        return;
      case "sidebar.toggle":
        host.dispatch({ type: "sidebar/toggle" });
        return;
      case "view.explorer":
        host.dispatch({ type: "activity/set", activity: "explorer" });
        host.dispatch({ type: "sidebar/show" });
        return;
      case "view.search":
        host.dispatch({ type: "activity/set", activity: "search" });
        host.dispatch({ type: "sidebar/show" });
        return;
      case "view.home":
        host.setActivity("home");
        return;
      case "view.doctor":
        void runDoctor();
        return;
      case "activity.agents":
      case "activity.problems":
      case "activity.tools":
        host.setActivity(command.slice("activity.".length) as Activity);
        return;
      case "activity.library":
      case "activity.receipts":
      case "activity.jobs":
      case "activity.workflows":
      case "activity.changes": {
        const tab = command.slice("activity.".length) as
          | "library"
          | "projects"
          | "receipts"
          | "jobs"
          | "workflows"
          | "changes";
        host.dispatch({ type: "work/tab", tab });
        host.setActivity("work");
        return;
      }
      case "dock.debug":
        host.dispatch({ type: "bottom/toggle", panel: "debug" });
        return;
      case "dock.tasks":
        host.dispatch({ type: "bottom/toggle", panel: "tasks" });
        return;
      case "dock.tools":
        host.dispatch({ type: "bottom/toggle", panel: "tools" });
        return;
      case "dock.output":
        host.dispatch({ type: "bottom/toggle", panel: "output" });
        return;
      case "dock.terminal":
        // Phase B8.2: the terminal is a dock panel (the same container as Tasks/Tools/Output/Debug).
        host.dispatch({ type: "bottom/toggle", panel: "terminal" });
        return;
      case "settings.open":
        host.setActivity("settings");
        return;
      case "settings.openFile":
        void host.client
          .settingsOpenFile(activeWorkspace() ?? undefined)
          .catch((error: unknown) => {
            announce(
              `Cannot open settings.json: ${error instanceof Error ? error.message : String(error)}`,
            );
          });
        return;
      case "settings.reset":
        void resetSettings();
        return;
      case "keymap.open":
        host.setActivity("settings");
        host.dispatch({ type: "settings/section", section: "keys" });
        return;
      case "keymap.openFile":
        void host.client.keymapOpenFile().catch((error: unknown) => {
          announce(
            `Cannot open keymap.json: ${error instanceof Error ? error.message : String(error)}`,
          );
        });
        return;
      case "keymap.inspect":
        host.setActivity("settings");
        host.dispatch({ type: "settings/section", section: "keys" });
        announce("Record a chord in the keybinding editor to inspect it.");
        return;
      case "keymap.reset":
        void resetKeymap();
        return;
      case "keymap.importOld":
        void importKeymap();
        return;
      case "theme.toggle":
        void toggleTheme();
        return;
      case "appearance.motion.toggle":
        void toggleMotion();
        return;
      case "appearance.density.toggle":
        void toggleDensity();
        return;
      case "editor.minimap.toggle":
        void toggleMinimap();
        return;
      case "help.shortcuts":
        host.setActivity("settings");
        host.dispatch({ type: "settings/section", section: "keys" });
        return;
      case "help.copyDiagnostics":
        void copyDiagnostics();
        return;
      case "help.revealLogs":
        void revealLogs();
        return;
      case "help.resetOnboarding":
        void resetOnboarding();
        return;
      case "about.open":
        host.openSettingsAbout();
        return;
      case "about.licences":
        host.openSettingsAbout();
        host.dispatch({ type: "about/licences" });
        return;
      case "engine.restart":
        void host.restartEngine();
        return;
      case "onboarding.skip":
        void skipOnboarding();
        return;
      default:
        announce(`Unknown command: ${command}`);
    }
  };

  /** Run a command from any source, with the 50 ms dedupe window. */
  const run = (command: string, source: DispatchSource = "palette"): void => {
    const spec = (COMMANDS as Record<string, (typeof COMMANDS)[CommandId] | undefined>)[command];
    if (spec === undefined) {
      announce(`Unknown command: ${command}`);
      return;
    }
    if (!dispatcher.dispatch(command, source)) {
      return;
    }
    host.dispatch({ type: "commands/used", command });
    if (source === "palette") {
      markStep("use-palette");
    }
  };

  /** The keyboard path: normalise the keydown, match the sequence, run the command. */
  const handleKeyDown = (event: KeyboardEventLike): boolean => {
    const chord = chordFromEvent(event);
    if (chord === null) {
      return false;
    }
    const snapshot = state().keymap;
    if (snapshot === null) {
      return false;
    }
    // A rebind/reset swaps the resolved snapshot; the matcher caches bindings, so rebuild it. This
    // is what makes a newly recorded chord work on the very next keypress (the editor's live-rebind
    // promise), while the context stack stays a live callback.
    if (matcher === null || matcherSnapshot !== snapshot) {
      matcher = new SequenceMatcher(
        snapshot,
        () => contextStack(state()),
        () => Date.now(),
      );
      matcherSnapshot = snapshot;
    }
    const decision = matcher.feed(chord);
    if (decision.kind === "pending") {
      host.dispatch({ type: "chord/pending", prefix: decision.prefix });
      return true;
    }
    host.dispatch({ type: "chord/pending", prefix: null });
    if (decision.kind === "dispatch") {
      run(decision.command, "key");
      return true;
    }
    return false;
  };

  const tick = (): void => {
    matcher?.tick();
    if (matcher?.pendingPrefix() === null) {
      host.dispatch({ type: "chord/pending", prefix: null });
    }
  };

  return {
    run,
    handleKeyDown,
    tick,
    loadSettings,
    refreshKeymap,
    applyAppearance,
    setSetting,
    removeSetting,
    resetSettings,
    resetKeymap,
    setBinding,
    removeBinding,
    importKeymap,
    importKeymapDocument,
    exportKeymap,
    inspectKeymap,
    runDoctor,
    refreshUpdate,
    copyDiagnostics,
    revealLogs,
    markStep,
    skipOnboarding,
    resetOnboarding,
    toggleTheme,
    toggleMotion,
    toggleDensity,
    paletteSearch,
    refreshHome,
    persistSession,
    restoreSession,
  };
}

/** The dedupe window, exported for the test. */
export const COMMAND_DEDUPE_WINDOW_MS = DEDUPE_WINDOW_MS;
/** The precision window used by the keybinding recorder (a chord must land within it). */
export const RECORDER_PRECISION_WINDOW_MS = PRECISION_WINDOW_MS;
