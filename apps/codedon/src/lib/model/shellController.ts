/**
 * The shell controller: the only place that performs IO for the UI (research §10.1 — components
 * render, view-models decide; side effects live here).
 *
 * Responsibilities:
 *  - poll `engine_status` and apply it to the reducer;
 *  - listen for the shell's `engine:state` and `ui:action` events (menu → `UiAction`);
 *  - once the engine is ready: load workspaces, open each one engine-side, load the root listing,
 *    subscribe to the SSE stream and apply the **gap → resync** rule;
 *  - open files into tabs and read their content for the read-only preview;
 *  - dispatch the side effects of `UiAction`s (folder dialog, restart, palette, about).
 *
 * It is framework-free: React attaches with `useSyncExternalStore` (see `useShell.ts`).
 */
import type { EngineEventFrame } from "../api/generated/EngineEventFrame";
import type { UiAction } from "../api/generated/UiAction";
import type { Workspace } from "../api/generated/Workspace";
import type { CommandClient } from "../api/commands";
import { eventEffect, subscribeEngineEvents } from "../api/events";
import { toCommandFailure, type Transport } from "../api/transport";
import { createStore, type Store } from "./store";
import { initialState, listingKey, reducer, type Action, type ShellState } from "./shellReducer";

export interface ShellControllerOptions {
  client: CommandClient;
  transport: Transport;
  /** Poll interval for `engine_status` (ms). */
  pollIntervalMs?: number;
  /** Override the store (the tests inject their own). */
  store?: Store<ShellState>;
}

export interface ShellController {
  store: Store<ShellState>;
  start(): void;
  stop(): void;
  dispatch(action: Action): void;
  /** The entry point for menus, the palette and keyboard shortcuts. */
  dispatchUiAction(action: UiAction): void;
  /** Open a workspace conversationally (folder dialog → engine create → refresh). */
  openWorkspaceDialog(): Promise<void>;
  /** Toggle a directory row (loads its children the first time). */
  toggleDirectory(workspace: string, path: string): Promise<void>;
  /** Open a file into a tab and read its content. */
  openFile(workspace: string, path: string): Promise<void>;
  /** Activate a tab and ensure its preview is loaded. */
  activateTab(id: string): Promise<void>;
  /** Refresh the workspace list (also used by the gap resync). */
  refreshWorkspaces(): Promise<void>;
}

export function createShellController(options: ShellControllerOptions): ShellController {
  const store = options.store ?? createStore<ShellState>(initialState);
  let pollTimer: ReturnType<typeof setInterval> | null = null;
  let unlisten: Array<() => void> = [];
  let unsubscribeEvents: (() => Promise<void>) | null = null;
  let eventSubscriptionStarted = false;
  let activeWorkspacesLoaded = false;

  const dispatch = (action: Action): void => {
    store.setState((state) => reducer(state, action));
  };

  const announce = (text: string): void => {
    dispatch({ type: "announce", text });
  };

  const pollEngine = async (): Promise<void> => {
    try {
      const status = await options.client.engineStatus();
      dispatch({ type: "engine/status", status });
      if (status.state === "ready" && !activeWorkspacesLoaded) {
        activeWorkspacesLoaded = true;
        await loadWorkspacesAndFiles();
        startEventStream();
      }
    } catch (error) {
      const failure = toCommandFailure(error);
      dispatch({ type: "engine/poll-error", message: failure.message });
    }
  };

  const startEventStream = (): void => {
    if (eventSubscriptionStarted) {
      return;
    }
    eventSubscriptionStarted = true;
    void subscribeEngineEvents(
      options.transport,
      {},
      (frame: EngineEventFrame) => {
        handleFrame(frame);
      },
      (reason) => {
        eventSubscriptionStarted = false;
        announce(`The engine event stream ended (${reason}); state will refresh on reconnect.`);
      },
    ).then((stop) => {
      unsubscribeEvents = stop;
    });
  };

  const handleFrame = (frame: EngineEventFrame): void => {
    if (frame.kind === "gap") {
      dispatch({ type: "gap", reason: frame.gap.reason, dropped: frame.gap.dropped ?? 0 });
      void refreshWorkspaces().then(() => dispatch({ type: "gap/refreshed" }));
      return;
    }
    const effect = eventEffect(frame);
    switch (effect.kind) {
      case "refresh-workspaces":
        void refreshWorkspaces();
        break;
      case "refresh-files":
        if (effect.workspace !== null) {
          void reloadRootListing(effect.workspace);
        } else {
          void refreshWorkspaces();
        }
        break;
      case "ignore":
        break;
    }
  };

  const loadWorkspacesAndFiles = async (): Promise<void> => {
    await refreshWorkspaces();
  };

  const reloadRootListing = async (workspace: string): Promise<void> => {
    dispatch({ type: "tree/ensure-root", workspace, name: workspaceName(workspace) });
    try {
      const response = await options.client.filesList({ workspace, path: "" });
      dispatch({
        type: "tree/listing",
        workspace,
        path: "",
        entries: response.entries,
        truncated: response.truncated,
      });
      // Open the first directory level so the tree is useful without a click, honestly attributed
      // to the engine's listing (never fabricated).
      const firstDirectory = response.entries.find((entry) => entry.kind === "directory");
      if (firstDirectory !== undefined) {
        const nested = await options.client.filesList({ workspace, path: firstDirectory.path });
        dispatch({
          type: "tree/listing",
          workspace,
          path: firstDirectory.path,
          entries: nested.entries,
          truncated: nested.truncated,
        });
      }
    } catch (error) {
      dispatch({
        type: "tree/listing-error",
        workspace,
        path: "",
        message: toCommandFailure(error).message,
      });
    }
  };

  const workspaceName = (id: string): string =>
    store.getState().workspaces.items.find((workspace) => workspace.id === id)?.name ?? id;

  const refreshWorkspaces = async (): Promise<void> => {
    dispatch({ type: "workspaces/loading" });
    try {
      const response = await options.client.workspaceList();
      dispatch({ type: "workspaces/loaded", items: response.workspaces });
      for (const workspace of response.workspaces) {
        dispatch({ type: "tree/ensure-root", workspace: workspace.id, name: workspace.name });
        await ensureOpen(workspace);
        await reloadRootListing(workspace.id);
      }
    } catch (error) {
      dispatch({ type: "workspaces/error", message: toCommandFailure(error).message });
    }
  };

  const ensureOpen = async (workspace: Workspace): Promise<void> => {
    const state = store.getState();
    if (state.workspaces.openIds.includes(workspace.id)) {
      return;
    }
    try {
      await options.client.workspaceOpen(workspace.id);
      dispatch({ type: "workspaces/opened", id: workspace.id });
    } catch (error) {
      const failure = toCommandFailure(error);
      announce(`Could not open workspace ${workspace.name}: ${failure.message}`);
    }
  };

  const openWorkspaceDialog = async (): Promise<void> => {
    try {
      const folder = await options.client.dialogPickFolder();
      if (folder === null) {
        return;
      }
      await options.client.workspaceCreate({ path: folder, trust: false });
      announce(`Registered ${folder}. Trust it before running jobs in it.`);
      await refreshWorkspaces();
    } catch (error) {
      const failure = toCommandFailure(error);
      announce(`Could not register the workspace: ${failure.message}`);
    }
  };

  const openFile = async (workspace: string, path: string): Promise<void> => {
    dispatch({ type: "tabs/open", workspace, path });
    const tabId = `${workspace}:${path}`;
    await ensurePreview(tabId, workspace, path);
  };

  const ensurePreview = async (tabId: string, workspace: string, path: string): Promise<void> => {
    dispatch({ type: "preview/loading", tabId });
    try {
      const response = await options.client.filesRead({ workspace, path });
      dispatch({
        type: "preview/loaded",
        tabId,
        content: response.content,
        truncated: response.truncated,
      });
    } catch (error) {
      dispatch({ type: "preview/error", tabId, message: toCommandFailure(error).message });
    }
  };

  const activateTab = async (id: string): Promise<void> => {
    dispatch({ type: "tabs/activate", id });
    const tab = store.getState().tabs.tabs.find((candidate) => candidate.id === id);
    if (tab === undefined) {
      return;
    }
    const preview = store.getState().preview;
    if (preview.tabId !== id) {
      await ensurePreview(id, tab.workspace, tab.path);
    }
  };

  const dispatchUiAction = (action: UiAction): void => {
    dispatch({ type: "ui", action });
    switch (action.kind) {
      case "openWorkspaceDialog":
        void openWorkspaceDialog();
        break;
      case "restartEngine":
        void options.client
          .engineRestart()
          .then((status) => {
            dispatch({ type: "engine/status", status });
            announce("Engine restart requested.");
          })
          .catch((error: unknown) => {
            const failure = toCommandFailure(error);
            announce(`Engine restart deferred: ${failure.message}`);
          });
        break;
      case "openCommandPalette":
      case "focusSidebar":
      case "toggleSidebar":
      case "showAbout":
        break;
    }
  };

  const toggleDirectory = async (workspace: string, path: string): Promise<void> => {
    const id = `${workspace}:${path}`;
    const state = store.getState();
    const expanding = !state.expanded.includes(id);
    dispatch({ type: "tree/toggle", id });
    if (!expanding) {
      return;
    }
    const key = listingKey(workspace, path);
    if (state.listings[key]?.status === "loaded") {
      return;
    }
    dispatch({ type: "tree/listing-loading", workspace, path });
    try {
      const response = await options.client.filesList({ workspace, path });
      dispatch({
        type: "tree/listing",
        workspace,
        path,
        entries: response.entries,
        truncated: response.truncated,
      });
    } catch (error) {
      dispatch({
        type: "tree/listing-error",
        workspace,
        path,
        message: toCommandFailure(error).message,
      });
    }
  };

  const start = (): void => {
    dispatch({ type: "shell/transport", kind: options.transport.kind });
    void pollEngine();
    pollTimer = setInterval(() => {
      void pollEngine();
    }, options.pollIntervalMs ?? 1500);

    void options.transport
      .listen<UiAction>("ui:action", (action) => {
        dispatchUiAction(action);
      })
      .then((stop) => {
        unlisten.push(stop);
      })
      .catch(() => {
        // A browser without the shell simply has no menu events; the UI stays honest.
      });
    void options.transport
      .listen<{ state?: string }>("engine:state", (status) => {
        void options.client
          .engineStatus()
          .then((fresh) => {
            dispatch({ type: "engine/status", status: fresh });
          })
          .catch(() => {
            if (status?.state !== undefined) {
              return;
            }
          });
      })
      .then((stop) => {
        unlisten.push(stop);
      })
      .catch(() => {});
  };

  const stop = (): void => {
    if (pollTimer !== null) {
      clearInterval(pollTimer);
      pollTimer = null;
    }
    for (const stopListening of unlisten) {
      stopListening();
    }
    unlisten = [];
    if (unsubscribeEvents !== null) {
      void unsubscribeEvents();
      unsubscribeEvents = null;
    }
    eventSubscriptionStarted = false;
    activeWorkspacesLoaded = false;
  };

  return {
    store,
    start,
    stop,
    dispatch,
    dispatchUiAction,
    openWorkspaceDialog,
    toggleDirectory,
    openFile,
    activateTab,
    refreshWorkspaces,
  };
}
