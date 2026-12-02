/**
 * The shell reducer: a pure state machine over `UiAction`s plus the shell's own load/webview events.
 *
 * Everything the UI *renders* is decided here, so the states can be tested without React, IPC or a
 * DOM (research §10.1/§10.2). The controller (`shellController.ts`) owns the side effects; a reducer
 * action never performs IO.
 */
import type { EngineStatus } from "../api/generated/EngineStatus";
import type { FileEntry } from "../api/generated/FileEntry";
import type { Workspace } from "../api/generated/Workspace";
import type { UiAction } from "../api/generated/UiAction";

import { emptyTabs, activateTab, closeTab, openTab, type TabsState } from "./tabs";
import { emptyTree, ensureRoot, withListing, type TreeState } from "./tree";
import { nodeId } from "./tree";

export type LoadStatus = "idle" | "loading" | "loaded" | "error";
export type Activity = "explorer" | "search";

export interface WorkspacesState {
  status: LoadStatus;
  items: Workspace[];
  /** Workspace ids the shell has opened this session (engine-side `open` state). */
  openIds: string[];
  error: string | null;
}

export interface ListingState {
  status: LoadStatus;
  entries: FileEntry[];
  truncated: boolean;
  error: string | null;
}

export interface PreviewState {
  /** The tab id whose file content is being previewed. */
  tabId: string | null;
  status: LoadStatus;
  content: string;
  truncated: boolean;
  error: string | null;
}

export interface GapNotice {
  count: number;
  reason: string;
  /** True until the refresh triggered by the gap completes. */
  refreshing: boolean;
}

export interface ShellState {
  transportKind: "tauri" | "e2e" | "unavailable";
  engine: { status: EngineStatus | null; pollError: string | null };
  workspaces: WorkspacesState;
  tree: TreeState;
  listings: Record<string, ListingState>;
  expanded: string[];
  tabs: TabsState;
  preview: PreviewState;
  sidebarVisible: boolean;
  activity: Activity;
  paletteOpen: boolean;
  aboutOpen: boolean;
  gap: GapNotice | null;
  /** Text for the shell's `aria-live` region (the honest narration layer). */
  announcement: string | null;
}

export const initialState: ShellState = {
  transportKind: "unavailable",
  engine: { status: null, pollError: null },
  workspaces: { status: "idle", items: [], openIds: [], error: null },
  tree: emptyTree,
  listings: {},
  expanded: [],
  tabs: emptyTabs,
  preview: { tabId: null, status: "idle", content: "", truncated: false, error: null },
  sidebarVisible: true,
  activity: "explorer",
  paletteOpen: false,
  aboutOpen: false,
  gap: null,
  announcement: null,
};

export type Action =
  | { type: "shell/transport"; kind: ShellState["transportKind"] }
  | { type: "engine/status"; status: EngineStatus }
  | { type: "engine/poll-error"; message: string }
  | { type: "workspaces/loading" }
  | { type: "workspaces/loaded"; items: Workspace[] }
  | { type: "workspaces/error"; message: string }
  | { type: "workspaces/opened"; id: string }
  | { type: "tree/ensure-root"; workspace: string; name: string }
  | { type: "tree/listing-loading"; workspace: string; path: string }
  | {
      type: "tree/listing";
      workspace: string;
      path: string;
      entries: FileEntry[];
      truncated: boolean;
    }
  | { type: "tree/listing-error"; workspace: string; path: string; message: string }
  | { type: "tree/toggle"; id: string }
  | { type: "tree/set-expanded"; ids: string[] }
  | { type: "tabs/open"; workspace: string; path: string }
  | { type: "tabs/close"; id: string }
  | { type: "tabs/activate"; id: string }
  | { type: "preview/loading"; tabId: string }
  | { type: "preview/loaded"; tabId: string; content: string; truncated: boolean }
  | { type: "preview/error"; tabId: string; message: string }
  | { type: "palette/open" }
  | { type: "palette/close" }
  | { type: "palette/toggle" }
  | { type: "sidebar/toggle" }
  | { type: "sidebar/show" }
  | { type: "activity/set"; activity: Activity }
  | { type: "about/open" }
  | { type: "about/close" }
  | { type: "gap"; reason: string; dropped: number }
  | { type: "gap/refreshed" }
  | { type: "announce"; text: string }
  | { type: "ui"; action: UiAction };

export function listingKey(workspace: string, path: string): string {
  return nodeId(workspace, path);
}

/** Apply one action. Never mutates the previous state. */
export function reducer(state: ShellState, action: Action): ShellState {
  switch (action.type) {
    case "shell/transport":
      return { ...state, transportKind: action.kind };
    case "engine/status":
      return {
        ...state,
        engine: { status: action.status, pollError: null },
      };
    case "engine/poll-error":
      return { ...state, engine: { ...state.engine, pollError: action.message } };
    case "workspaces/loading":
      return {
        ...state,
        workspaces: { ...state.workspaces, status: "loading", error: null },
      };
    case "workspaces/loaded":
      return {
        ...state,
        workspaces: { ...state.workspaces, status: "loaded", items: action.items, error: null },
      };
    case "workspaces/error":
      return {
        ...state,
        workspaces: { ...state.workspaces, status: "error", error: action.message },
      };
    case "workspaces/opened":
      return state.workspaces.openIds.includes(action.id)
        ? state
        : {
            ...state,
            workspaces: {
              ...state.workspaces,
              openIds: [...state.workspaces.openIds, action.id],
            },
          };
    case "tree/ensure-root":
      return { ...state, tree: ensureRoot(state.tree, action.workspace, action.name) };
    case "tree/listing-loading": {
      const key = listingKey(action.workspace, action.path);
      return {
        ...state,
        listings: {
          ...state.listings,
          [key]: {
            status: "loading",
            entries: state.listings[key]?.entries ?? [],
            truncated: false,
            error: null,
          },
        },
      };
    }
    case "tree/listing": {
      const key = listingKey(action.workspace, action.path);
      const expanded = new Set(state.expanded);
      const parent = nodeId(action.workspace, action.path);
      expanded.add(parent);
      return {
        ...state,
        tree: withListing(
          state.tree,
          action.workspace,
          action.path,
          action.entries,
          action.truncated,
        ),
        listings: {
          ...state.listings,
          [key]: {
            status: "loaded",
            entries: action.entries,
            truncated: action.truncated,
            error: null,
          },
        },
        expanded: [...expanded],
      };
    }
    case "tree/listing-error": {
      const key = listingKey(action.workspace, action.path);
      return {
        ...state,
        listings: {
          ...state.listings,
          [key]: {
            status: "error",
            entries: state.listings[key]?.entries ?? [],
            truncated: false,
            error: action.message,
          },
        },
      };
    }
    case "tree/toggle": {
      const expanded = new Set(state.expanded);
      if (expanded.has(action.id)) {
        expanded.delete(action.id);
      } else {
        expanded.add(action.id);
      }
      return { ...state, expanded: [...expanded] };
    }
    case "tree/set-expanded":
      return { ...state, expanded: [...new Set(action.ids)] };
    case "tabs/open": {
      const tabs = openTab(state.tabs, action.workspace, action.path);
      if (tabs.activeId === state.tabs.activeId && tabs.tabs === state.tabs.tabs) {
        return state;
      }
      return { ...state, tabs };
    }
    case "tabs/close": {
      const tabs = closeTab(state.tabs, action.id);
      const closingPreview = state.preview.tabId === action.id;
      return {
        ...state,
        tabs,
        preview: closingPreview
          ? { tabId: null, status: "idle", content: "", truncated: false, error: null }
          : state.preview,
      };
    }
    case "tabs/activate":
      return { ...state, tabs: activateTab(state.tabs, action.id) };
    case "preview/loading":
      return {
        ...state,
        preview: {
          tabId: action.tabId,
          status: "loading",
          content: "",
          truncated: false,
          error: null,
        },
      };
    case "preview/loaded":
      return {
        ...state,
        preview: {
          tabId: action.tabId,
          status: "loaded",
          content: action.content,
          truncated: action.truncated,
          error: null,
        },
      };
    case "preview/error":
      return {
        ...state,
        preview: {
          tabId: action.tabId,
          status: "error",
          content: "",
          truncated: false,
          error: action.message,
        },
      };
    case "palette/open":
      return { ...state, paletteOpen: true };
    case "palette/close":
      return { ...state, paletteOpen: false };
    case "palette/toggle":
      return { ...state, paletteOpen: !state.paletteOpen };
    case "sidebar/toggle":
      return { ...state, sidebarVisible: !state.sidebarVisible };
    case "sidebar/show":
      return { ...state, sidebarVisible: true };
    case "activity/set":
      return { ...state, activity: action.activity };
    case "about/open":
      return { ...state, aboutOpen: true };
    case "about/close":
      return { ...state, aboutOpen: false };
    case "gap":
      return {
        ...state,
        gap: {
          count: (state.gap?.count ?? 0) + 1,
          reason: action.reason,
          refreshing: true,
        },
        announcement: "Events were missed; refreshing the workspace state.",
      };
    case "gap/refreshed":
      return { ...state, gap: state.gap === null ? null : { ...state.gap, refreshing: false } };
    case "announce":
      return { ...state, announcement: action.text };
    case "ui": {
      // The pure part of the shared intent vocabulary (same actions the native menu emits).
      switch (action.action.kind) {
        case "openCommandPalette":
          return { ...state, paletteOpen: true };
        case "focusSidebar":
          return { ...state, sidebarVisible: true, activity: "explorer" };
        case "toggleSidebar":
          return { ...state, sidebarVisible: !state.sidebarVisible };
        case "showAbout":
          return { ...state, aboutOpen: true };
        case "openWorkspaceDialog":
        case "restartEngine":
          // Side-effect-only intents: the controller performs them; the reducer has nothing to show.
          return state;
      }
    }
  }
}

/** Is the engine ready (and therefore may panels fetch)? */
export function engineReady(state: ShellState): boolean {
  return state.engine.status?.state === "ready";
}

/** The workspace item for an id. */
export function workspaceById(state: ShellState, id: string): Workspace | null {
  return state.workspaces.items.find((workspace) => workspace.id === id) ?? null;
}
