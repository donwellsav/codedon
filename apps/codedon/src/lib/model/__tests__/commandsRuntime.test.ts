/**
 * The command-runtime gates for the full keybinding coverage.
 *
 * 1. Every command id has a runtime path: `run()` never reports "Unknown command" for the
 *    vocabulary (`contract/commands.json`), which is the "no dead commands" rule.
 * 2. A keypress is matched through the resolved snapshot's contexts (global/editor/search/terminal)
 *    and reaches the same `run()` path the palette and menu use.
 * 3. A rebind (a later user binding in the snapshot) wins over the default chord.
 * 4. Export produces an importable `keymap.json`; import validates and writes through the shell's
 *    `keymap_set_binding`, and refuses reserved/unknown bindings without silently dropping them.
 */
import { describe, expect, it } from "vitest";

import type { CommandClient } from "../api/commands";
import { COMMAND_IDS } from "../commands";
import { contextStack, createCommandRuntime, type CommandHost } from "../commandsRuntime";
import { KEYMAP_SNAPSHOT, SETTINGS_SNAPSHOT } from "../../../test/b6Fakes";
import { initialState, reducer, type Action, type ShellState } from "../shellReducer";
import type { KeymapSnapshot } from "../keymap";

const WORKSPACE = {
  id: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
  name: "demo",
  root: { path: "C:/work/demo" },
  trusted: true,
} as unknown as ShellState["workspaces"]["items"][number];

function stateWith(overrides: Partial<ShellState>): ShellState {
  return {
    ...initialState,
    keymap: KEYMAP_SNAPSHOT,
    settings: SETTINGS_SNAPSHOT,
    ...overrides,
  };
}

/** The client surface the runtime touches in these cases; everything else stays undefined. */
function fakeClient(overrides: Partial<Record<string, unknown>> = {}): CommandClient {
  const base: Record<string, unknown> = {
    settingsSet: () => Promise.resolve(SETTINGS_SNAPSHOT),
    settingsRemove: () => Promise.resolve(SETTINGS_SNAPSHOT),
    settingsReset: () => Promise.resolve(SETTINGS_SNAPSHOT),
    settingsOpenFile: () => Promise.resolve({ path: "settings.json" }),
    keymapGet: () => Promise.resolve(KEYMAP_SNAPSHOT),
    keymapReset: () => Promise.resolve(KEYMAP_SNAPSHOT),
    keymapImportOld: () => Promise.resolve({ imported: true }),
    keymapOpenFile: () => Promise.resolve({ path: "keymap.json" }),
    keymapSetBinding: () => Promise.resolve(KEYMAP_SNAPSHOT),
    keymapInspect: () =>
      Promise.resolve({ sequence: "Mod+Shift+P", matches: [], winner: "command.palette" }),
    appInfo: () =>
      Promise.resolve({
        version: "0.1.0",
        commit: "abc1234",
        platform: "windows",
        arch: "x86_64",
        schemaRevision: 20,
        engineBinary: null,
      }),
    diagnosticsProbe: () => Promise.resolve({ writable: true, directory: "C:/data", detail: "ok" }),
    updateStatus: () => Promise.resolve({ state: "unconfigured", currentVersion: "0.1.0" }),
    crashStatus: () => Promise.resolve({ monitor: "off", records: [], unacknowledged: false }),
    clipboardWriteText: () => Promise.resolve(),
    updateStatusRefresh: () => Promise.resolve(null),
    ...overrides,
  };
  return new Proxy(base, {
    get(target, property: string) {
      return target[property] ?? (() => Promise.resolve(undefined));
    },
  }) as unknown as CommandClient;
}

function createHarness(initial: ShellState) {
  let state = initial;
  const actions: Action[] = [];
  const announcements: string[] = [];
  const calls: Array<{ method: string; args: unknown[] }> = [];
  const client = fakeClient();
  const trackedClient = new Proxy(client as unknown as Record<string, unknown>, {
    get(target, property: string) {
      const value = target[property];
      if (typeof value !== "function") {
        return value;
      }
      return (...args: unknown[]) => {
        calls.push({ method: property, args });
        return (value as (...inner: unknown[]) => unknown).apply(target, args);
      };
    },
  }) as unknown as CommandClient;
  const host: CommandHost = {
    client: trackedClient,
    dispatch: (action) => {
      actions.push(action);
      state = reducer(state, action);
    },
    getState: () => state,
    announce: (text) => announcements.push(text),
    openWorkspaceDialog: () => Promise.resolve(),
    openFile: () => Promise.resolve(),
    activateTab: (id) => {
      calls.push({ method: "activateTab", args: [id] });
      return Promise.resolve();
    },
    closeTab: () => Promise.resolve(),
    saveActive: () => Promise.resolve(),
    refreshWorkspaces: () => {
      calls.push({ method: "refreshWorkspaces", args: [] });
      return Promise.resolve();
    },
    restartEngine: () => Promise.resolve(),
    trustWorkspace: () => Promise.resolve(),
    setActivity: (activity) => {
      state = reducer(state, { type: "activity/set", activity });
    },
    openSettingsAbout: () => {
      state = reducer(state, { type: "about/open" });
    },
    closeAbout: () => {
      state = reducer(state, { type: "about/close" });
    },
  };
  const runtime = createCommandRuntime(host);
  return { runtime, actions, announcements, calls, getState: () => state };
}

function press(
  runtime: ReturnType<typeof createHarness>["runtime"],
  event: Partial<{
    key: string;
    code: string;
    ctrlKey: boolean;
    altKey: boolean;
    shiftKey: boolean;
    metaKey: boolean;
  }>,
): boolean {
  return runtime.handleKeyDown({
    key: "",
    code: "",
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    metaKey: false,
    ...event,
  });
}

describe("the keymap runtime", () => {
  it("builds the context stack from the focused surface", () => {
    const tab = {
      id: "ws:README.md",
      workspace: "ws",
      path: "README.md",
      title: "README.md",
      pinned: true,
    };
    expect(contextStack(stateWith({ activity: "search" }))).toContain("search");
    expect(
      contextStack(stateWith({ activity: "explorer", tabs: { tabs: [tab], activeId: tab.id } })),
    ).toContain("editor");
    expect(
      contextStack(stateWith({ activity: "search", tabs: { tabs: [tab], activeId: tab.id } })),
    ).toEqual(expect.arrayContaining(["search", "editor"]));
    expect(contextStack(stateWith({ bottom: "terminal" }))).toContain("terminal");
    expect(contextStack(stateWith({ aboutOpen: true }))).toContain("dialog");
  });

  it("runs every command id through a runtime path (no dead commands)", () => {
    const harness = createHarness(
      stateWith({
        workspaces: { status: "loaded", items: [WORKSPACE], openIds: [WORKSPACE.id], error: null },
        tabs: {
          tabs: [
            {
              id: `${WORKSPACE.id}:README.md`,
              workspace: WORKSPACE.id,
              path: "README.md",
              title: "README.md",
              pinned: true,
            },
          ],
          activeId: `${WORKSPACE.id}:README.md`,
        },
      }),
    );
    for (const command of COMMAND_IDS) {
      harness.announcements.length = 0;
      harness.runtime.run(command, "palette");
      const unknown = harness.announcements.find(
        (text) => text === `Unknown command: ${command}` || text.startsWith("Unknown command:"),
      );
      expect(unknown, `${command} has no runtime path`).toBeUndefined();
    }
  });

  it("dispatches a keypress through the resolved snapshot's global scope", () => {
    const harness = createHarness(stateWith({ activity: "explorer" }));
    expect(press(harness.runtime, { key: "G", code: "KeyG", ctrlKey: true, shiftKey: true })).toBe(
      true,
    );
    expect(harness.getState().activity).toBe("work");
    expect(harness.getState().workTab).toBe("changes");
  });

  it("selects context-scoped chords only in their scope", () => {
    // F5 is search-only: it refreshes the workspace from the search surface.
    const search = createHarness(stateWith({ activity: "search" }));
    expect(press(search.runtime, { key: "F5", code: "F5" })).toBe(true);
    expect(search.calls.some((call) => call.method === "refreshWorkspaces")).toBe(true);
    // The same chord in the editor is unbound and passes through.
    const editor = createHarness(stateWith({ activity: "explorer" }));
    expect(press(editor.runtime, { key: "F5", code: "F5" })).toBe(false);
    expect(editor.calls.some((call) => call.method === "refreshWorkspaces")).toBe(false);
    // Ctrl+J is the terminal-scope dock toggle (the old product's chord).
    const terminal = createHarness(stateWith({ bottom: "terminal" }));
    expect(press(terminal.runtime, { key: "j", code: "KeyJ", ctrlKey: true })).toBe(true);
    expect(terminal.getState().bottom).toBeNull();
    // Ctrl+PageDown is the editor-scope next-tab chord.
    const tab = {
      id: "ws:main.rs",
      workspace: "ws",
      path: "main.rs",
      title: "main.rs",
      pinned: true,
    };
    const tabs = createHarness(
      stateWith({ activity: "explorer", tabs: { tabs: [tab], activeId: tab.id } }),
    );
    expect(press(tabs.runtime, { key: "PageDown", code: "PageDown", ctrlKey: true })).toBe(true);
  });

  it("lets a user rebind win over the default chord", () => {
    const rebound: KeymapSnapshot = {
      ...KEYMAP_SNAPSHOT,
      bindings: [
        ...KEYMAP_SNAPSHOT.bindings,
        {
          command: "sidebar.toggle",
          sequence: "Ctrl+Alt+B",
          display: "Ctrl+Alt+B",
          context: "global",
          source: "user",
          group: 9,
        },
      ],
    };
    const harness = createHarness(stateWith({ keymap: rebound }));
    expect(press(harness.runtime, { key: "b", code: "KeyB", ctrlKey: true, altKey: true })).toBe(
      true,
    );
    expect(harness.getState().sidebarVisible).toBe(false);
  });

  it("exports the effective bindings as an importable document", async () => {
    let clipboard = "";
    const client = fakeClient({
      clipboardWriteText: (text: string) => {
        clipboard = text;
        return Promise.resolve();
      },
    });
    const runtime = createCommandRuntime({
      client,
      dispatch: () => undefined,
      getState: () => stateWith({}),
      announce: () => undefined,
      openWorkspaceDialog: () => Promise.resolve(),
      openFile: () => Promise.resolve(),
      activateTab: () => Promise.resolve(),
      closeTab: () => Promise.resolve(),
      saveActive: () => Promise.resolve(),
      refreshWorkspaces: () => Promise.resolve(),
      restartEngine: () => Promise.resolve(),
      trustWorkspace: () => Promise.resolve(),
      setActivity: () => undefined,
      openSettingsAbout: () => undefined,
      closeAbout: () => undefined,
    });
    await runtime.exportKeymap();
    const document = JSON.parse(clipboard) as {
      schema: string;
      groups: Array<{ context: string; bindings: Record<string, string> }>;
    };
    expect(document.schema).toBe("codedon-keymap/1");
    expect(document.groups.some((group) => group.context === "editor")).toBe(true);
    expect(document.groups.flatMap((group) => Object.values(group.bindings))).toContain(
      "command.palette",
    );
  });

  it("imports a keymap document through the shell's validated writer", async () => {
    const written: Array<Record<string, unknown>> = [];
    let snapshot: KeymapSnapshot = KEYMAP_SNAPSHOT;
    const client = fakeClient({
      keymapSetBinding: (request: Record<string, unknown>) => {
        written.push(request);
        snapshot = {
          ...snapshot,
          bindings: [
            ...snapshot.bindings,
            {
              command: String(request.command),
              sequence: String(request.sequence),
              display: String(request.sequence),
              context: request.context as "global",
              source: "user",
              group: 8,
            },
          ],
        };
        return Promise.resolve(snapshot);
      },
    });
    let state = stateWith({});
    const runtime = createCommandRuntime({
      client,
      dispatch: (action) => {
        state = reducer(state, action);
      },
      getState: () => state,
      announce: () => undefined,
      openWorkspaceDialog: () => Promise.resolve(),
      openFile: () => Promise.resolve(),
      activateTab: () => Promise.resolve(),
      closeTab: () => Promise.resolve(),
      saveActive: () => Promise.resolve(),
      refreshWorkspaces: () => Promise.resolve(),
      restartEngine: () => Promise.resolve(),
      trustWorkspace: () => Promise.resolve(),
      setActivity: () => undefined,
      openSettingsAbout: () => undefined,
      closeAbout: () => undefined,
    });
    const report = await runtime.importKeymapDocument(
      JSON.stringify({
        groups: [
          { context: "global", bindings: { "Ctrl+Alt+J": "quick.open" } },
          { context: "editor", bindings: { "Ctrl+Alt+K": "file.save" } },
          // Reserved on every platform → refused, not written.
          { context: "global", bindings: { "Mod+W": "tab.close" } },
          // Unknown command → refused.
          { context: "global", bindings: { "Ctrl+Alt+U": "nope.command" } },
        ],
      }),
    );
    expect(report.applied).toBe(2);
    expect(report.refused).toBe(2);
    expect(written.map((request) => request.command)).toEqual(["quick.open", "file.save"]);
    expect(written[1]?.context).toBe("editor");
  });
});
