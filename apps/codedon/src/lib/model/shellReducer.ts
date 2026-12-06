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
import type { DockPanelId } from "./dock";
import type { KeymapSnapshot } from "./keymap";
import type { FileCandidate, PaletteMode, RecentFile, SymbolCandidate } from "./quickOpen";
import type { SettingsSchemaDocument, SettingsSnapshot } from "./settings";
import type { DoctorReport } from "./doctor";
import type { UpdateStatus } from "../api/generated/UpdateStatus";
import type { AttentionItem } from "./attention";

import {
  editedDocument,
  externalChangeSeen,
  failedDocument,
  loadingDocument,
  mergedDocument,
  openedDocument,
  savedDocument,
  savingDocument,
  conflictedDocument,
  dismissedConflict,
  dismissedMerge,
  windowedDocument,
  type ConflictKind,
  type DocumentState,
} from "./document";
import type { DocumentMergeResponse } from "../api/generated/DocumentMergeResponse";
import type { DocumentOpenResponse } from "../api/generated/DocumentOpenResponse";
import type { DocumentSaveResponse } from "../api/generated/DocumentSaveResponse";
import { emptyTabs, activateTab, closeTab, openTab, pinTab, tabIds, type TabsState } from "./tabs";
import { emptyTree, ensureRoot, withListing, type TreeState } from "./tree";
import { nodeId } from "./tree";
import { applyDiagnosticsEvent, type DiagnosticsState, type LspDiagnosticsEvent } from "./indexLsp";
import type { DapConsoleLine } from "./dap";
import {
  activateSecondary,
  afterTabClose,
  closeSplit,
  noSplit,
  splitEditor,
  type SplitState,
} from "./splits";
import { emptyMru, pruneMru, touchMru, type MruState, type MruSwitcher } from "./mru";

export type LoadStatus = "idle" | "loading" | "loaded" | "error";
export type Activity =
  | "explorer"
  | "search"
  | "scm"
  | "agents"
  | "work"
  | "library"
  | "projects"
  | "receipts"
  | "jobs"
  | "problems"
  | "workflows"
  | "changes"
  | "tools"
  | "inspect"
  | "help"
  | "home"
  | "settings";

/** The Work hub's internal surfaces; the old activity ids stay as command aliases. */
export type WorkTab = "library" | "projects" | "receipts" | "jobs" | "workflows" | "changes";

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

export interface GapNotice {
  count: number;
  reason: string;
  /** True until the refresh triggered by the gap completes. */
  refreshing: boolean;
}

/** The Debug console transcript cap (the engine keeps 4,000; the dock renders one session's tail). */
const DAP_CONSOLE_LINES = 2_000;

export interface ShellState {
  transportKind: "tauri" | "e2e" | "unavailable";
  engine: { status: EngineStatus | null; pollError: string | null };
  workspaces: WorkspacesState;
  /** The workspace the workspace-scoped panels act on (explicit, never "first in the list"). */
  activeWorkspace: string | null;
  tree: TreeState;
  listings: Record<string, ListingState>;
  expanded: string[];
  tabs: TabsState;
  /** The editor's per-tab document state, keyed by tab id (step 7). */
  documents: Record<string, DocumentState>;
  sidebarVisible: boolean;
  activity: Activity;
  paletteOpen: boolean;
  /** The palette mode: commands only, files only, or the unified list. */
  paletteMode: PaletteMode;
  /** The pending multi-stroke prefix (the status-bar indicator). */
  pendingChord: string | null;
  /** The settings snapshot (null until loaded). */
  settings: SettingsSnapshot | null;
  /** The generated schema + authored catalog. */
  settingsSchema: SettingsSchemaDocument | null;
  /** The resolved keymap snapshot. */
  keymap: KeymapSnapshot | null;
  /** The last doctor run. */
  doctor: DoctorReport | null;
  /** The update status (honest in B6). */
  update: UpdateStatus | null;
  /** The command history (ids, newest first, cap 5). */
  recentCommands: string[];
  /** The last frame of the "which command runs" inspector. */
  keymapInspection: unknown;
  /** Things that need a human: agent approvals, failed jobs, diagnostics. */
  attention: AttentionItem[];
  /** Do Not Disturb: mutes toasts, never hides approvals from the center. */
  attentionMuted: boolean;
  /** Whether the Attention Center dialog is open. */
  attentionOpen: boolean;
  /** The selected surface inside the Work hub. */
  workTab: WorkTab;
  /** The palette's candidate lists (quick open). */
  paletteCandidates: {
    recent: RecentFile[];
    files: FileCandidate[];
    symbols: SymbolCandidate[];
    truncatedFiles: boolean;
    truncatedSymbols: boolean;
  };
  /** Home's recent files. */
  homeRecentFiles: RecentFile[];
  /** The Settings section to reveal when a command opens Settings. */
  settingsSection: string | null;
  /** Whether the licences dialog is open (About action). */
  licencesOpen: boolean;
  aboutOpen: boolean;
  gap: GapNotice | null;
  /** Text for the shell's `aria-live` region (the honest narration layer). */
  announcement: string | null;
  /** The dirty tabs a close request is waiting on (null when no dialog is open). */
  closePrompt: string[] | null;
  /** True when resolving `closePrompt` must quit the app (the native window-close path). */
  closePromptQuit: boolean;
  /** The bottom dock's open panel (phase B4's Debug; phase B5's Tasks/Tools/Output tabs). */
  bottom: DockPanelId | null;
  /** Increments on every engine `git.changed` event; the SCM panel refetches on change. */
  gitRevision: number;
  /** The LSP diagnostics the shell holds, keyed by root-relative path (phase B8.5). */
  lspDiagnostics: DiagnosticsState;
  /** The engine's `dap.output` lines the Debug console renders (bounded, newest last). */
  dapConsole: DapConsoleLine[];
  /** Pulled (`textDocument/diagnostic`) LSP diagnostics, kept separate until rendering merges them. */
  lspPullDiagnostics: DiagnosticsState;
  /** The editor's two-pane split (phase B8.6). */
  splits: SplitState;
  /** The global MRU tab switcher (phase B8.11): persisted use order + the visible list. */
  mru: MruState;
  /** A pending "open and reveal this position" (a Problems/search hit navigation). */
  reveal: { tabId: string; line: number; column: number } | null;
}

export const initialState: ShellState = {
  transportKind: "unavailable",
  engine: { status: null, pollError: null },
  workspaces: { status: "idle", items: [], openIds: [], error: null },
  activeWorkspace: null,
  tree: emptyTree,
  listings: {},
  expanded: [],
  tabs: emptyTabs,
  documents: {},
  sidebarVisible: true,
  activity: "explorer",
  paletteOpen: false,
  paletteMode: "palette",
  pendingChord: null,
  settings: null,
  settingsSchema: null,
  keymap: null,
  doctor: null,
  update: null,
  recentCommands: [],
  keymapInspection: null,
  attention: [],
  attentionMuted: false,
  attentionOpen: false,
  workTab: "library",
  paletteCandidates: {
    recent: [],
    files: [],
    symbols: [],
    truncatedFiles: false,
    truncatedSymbols: false,
  },
  homeRecentFiles: [],
  settingsSection: null,
  licencesOpen: false,
  aboutOpen: false,
  gap: null,
  announcement: null,
  closePrompt: null,
  closePromptQuit: false,
  bottom: null,
  gitRevision: 0,
  lspDiagnostics: {},
  lspPullDiagnostics: {},
  dapConsole: [],
  splits: noSplit,
  mru: emptyMru,
  reveal: null,
};

export type Action =
  | { type: "shell/transport"; kind: ShellState["transportKind"] }
  | { type: "engine/status"; status: EngineStatus }
  | { type: "engine/poll-error"; message: string }
  | { type: "workspaces/loading" }
  | { type: "workspaces/loaded"; items: Workspace[] }
  | { type: "workspaces/error"; message: string }
  | { type: "workspaces/opened"; id: string }
  | { type: "workspace/activate"; id: string }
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
  | { type: "tabs/open"; workspace: string; path: string; preview?: boolean }
  | { type: "tabs/close"; id: string }
  | { type: "tabs/activate"; id: string }
  | { type: "tabs/pin"; id: string }
  | { type: "tabs/reveal"; tabId: string; line: number; column: number }
  | { type: "reveal/clear" }
  | { type: "split/set"; direction: "right" | "down" }
  | { type: "split/restore"; state: SplitState }
  | { type: "split/close" }
  | { type: "split/activate"; id: string }
  | { type: "mru/restore"; order: string[] }
  | { type: "mru/switcher"; switcher: MruSwitcher | null }
  | { type: "lsp/diagnostics"; event: LspDiagnosticsEvent }
  | {
      type: "lsp/pullDiagnostics";
      event: LspDiagnosticsEvent;
      currentVersion: number | null;
    }
  | { type: "dap/output"; line: DapConsoleLine }
  | { type: "dap/output-clear" }
  | { type: "document/loading"; tabId: string }
  | { type: "document/opened"; tabId: string; response: DocumentOpenResponse }
  | { type: "document/error"; tabId: string; message: string }
  | { type: "document/changed"; tabId: string; text: string }
  | { type: "document/saving"; tabId: string }
  | { type: "document/saved"; tabId: string; response: DocumentSaveResponse }
  | { type: "document/save-error"; tabId: string; message: string }
  | {
      type: "document/conflict";
      tabId: string;
      kind: ConflictKind;
      diskDigest: string | null;
      servedDigest: string | null;
    }
  | { type: "document/conflict-dismiss"; tabId: string }
  | { type: "document/external"; tabId: string }
  | { type: "document/merged"; tabId: string; response: DocumentMergeResponse }
  | { type: "document/merge-dismiss"; tabId: string }
  | {
      type: "document/window";
      tabId: string;
      text: string;
      nextByte: number;
      eof: boolean;
    }
  | { type: "document/closed"; tabId: string }
  | { type: "document/text-replaced"; tabId: string; text: string }
  | { type: "palette/open"; mode?: PaletteMode }
  | { type: "palette/close" }
  | { type: "palette/toggle" }
  | { type: "chord/pending"; prefix: string | null }
  | { type: "settings/snapshot"; snapshot: SettingsSnapshot }
  | { type: "settings/schema"; schema: SettingsSchemaDocument }
  | { type: "settings/keymap"; keymap: KeymapSnapshot }
  | { type: "settings/doctor"; report: DoctorReport }
  | { type: "settings/update"; status: UpdateStatus }
  | { type: "settings/inspection"; inspection: unknown }
  | { type: "commands/used"; command: string }
  | {
      type: "palette/candidates";
      recent: RecentFile[];
      files: FileCandidate[];
      symbols: SymbolCandidate[];
      truncatedFiles: boolean;
      truncatedSymbols: boolean;
    }
  | { type: "home/data"; recentFiles: RecentFile[] }
  | { type: "settings/section"; section: string }
  | { type: "about/licences" }
  | { type: "licences/close" }
  | { type: "sidebar/toggle" }
  | { type: "bottom/toggle"; panel: DockPanelId }
  | { type: "bottom/set"; panel: DockPanelId }
  | { type: "bottom/close" }
  | { type: "sidebar/show" }
  | { type: "sidebar/hide" }
  | { type: "activity/set"; activity: Activity }
  | { type: "about/open" }
  | { type: "about/close" }
  | { type: "gap"; reason: string; dropped: number }
  | { type: "gap/refreshed" }
  | { type: "git/changed" }
  | { type: "tabs/close-prompt"; ids: string[]; quit?: boolean }
  | { type: "tabs/close-prompt-clear" }
  | { type: "work/tab"; tab: WorkTab }
  | { type: "attention/items"; items: AttentionItem[] }
  | { type: "attention/mute"; muted: boolean }
  | { type: "attention/open" }
  | { type: "attention/close" }
  | { type: "announce"; text: string };

export function listingKey(workspace: string, path: string): string {
  return nodeId(workspace, path);
}

/** Apply one action. Never mutates the previous state. */
export function reducer(state: ShellState, action: Action): ShellState {
  const next = reduce(state, action);
  if (next === state) {
    return state;
  }
  const splits = normalizeSplit(next.tabs, next.splits);
  return splits === next.splits ? next : { ...next, splits };
}

/**
 * Keep the split's invariant (phase B8.6): the secondary pane's active tab is a real tab and is
 * never the primary pane's active tab, so the two panes never fight over one CodeMirror view.
 */
function normalizeSplit(tabs: TabsState, splits: SplitState): SplitState {
  if (splits.direction === "none" || splits.secondaryActiveId === null) {
    return noSplit;
  }
  if (!tabs.tabs.some((tab) => tab.id === splits.secondaryActiveId)) {
    const fallback = tabs.tabs.at(-1)?.id ?? null;
    return fallback === null ? noSplit : { ...splits, secondaryActiveId: fallback };
  }
  if (splits.secondaryActiveId !== tabs.activeId) {
    return splits;
  }
  const other = tabs.tabs.find((tab) => tab.id !== tabs.activeId)?.id ?? null;
  return other === null ? noSplit : { ...splits, secondaryActiveId: other };
}

function reduce(state: ShellState, action: Action): ShellState {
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
    case "workspaces/loaded": {
      const active =
        state.activeWorkspace !== null &&
        action.items.some((workspace) => workspace.id === state.activeWorkspace)
          ? state.activeWorkspace
          : (action.items[0]?.id ?? null);
      return {
        ...state,
        activeWorkspace: active,
        workspaces: { ...state.workspaces, status: "loaded", items: action.items, error: null },
      };
    }
    case "workspace/activate":
      return state.workspaces.items.some((workspace) => workspace.id === action.id)
        ? { ...state, activeWorkspace: action.id }
        : state;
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
      const tabs = openTab(state.tabs, action.workspace, action.path, action.preview === true);
      if (tabs.activeId === state.tabs.activeId && tabs.tabs === state.tabs.tabs) {
        return state;
      }
      const id = `${action.workspace}:${action.path}`;
      const existing = state.documents[id];
      const documents = { ...state.documents };
      for (const key of Object.keys(documents)) {
        if (!tabIds(tabs).includes(key)) {
          delete documents[key];
        }
      }
      return {
        ...state,
        tabs,
        activeWorkspace: action.workspace,
        mru: {
          ...state.mru,
          order: touchMru(pruneMru(state.mru.order, tabIds(tabs)), id),
        },
        documents:
          existing === undefined
            ? { ...documents, [id]: loadingDocument(id, action.workspace, action.path) }
            : documents,
      };
    }
    case "tabs/close": {
      const tabs = closeTab(state.tabs, action.id);
      const documents = { ...state.documents };
      delete documents[action.id];
      const splits = afterTabClose(state.splits, action.id, tabIds(tabs));
      const reveal =
        state.reveal !== null && state.reveal.tabId === action.id ? null : state.reveal;
      const nextMru: MruState = {
        order: pruneMru(state.mru.order, tabIds(tabs)),
        switcher:
          state.mru.switcher === null
            ? null
            : (() => {
                const order = state.mru.switcher.order.filter((id) => id !== action.id);
                if (order.length === 0) {
                  return null;
                }
                return {
                  open: state.mru.switcher.open,
                  order,
                  index: Math.min(state.mru.switcher.index, order.length - 1),
                };
              })(),
      };
      return { ...state, tabs, documents, splits, reveal, mru: nextMru };
    }
    case "tabs/activate": {
      const tabs = activateTab(state.tabs, action.id);
      if (tabs === state.tabs) {
        return state;
      }
      const activeTab = tabs.tabs.find((tab) => tab.id === action.id);
      return {
        ...state,
        tabs,
        ...(activeTab === undefined ? {} : { activeWorkspace: activeTab.workspace }),
        mru: {
          ...state.mru,
          order: touchMru(pruneMru(state.mru.order, tabIds(tabs)), action.id),
        },
      };
    }
    case "tabs/pin": {
      const tabs = pinTab(state.tabs, action.id);
      return tabs === state.tabs ? state : { ...state, tabs };
    }
    case "tabs/reveal":
      return {
        ...state,
        reveal: { tabId: action.tabId, line: action.line, column: action.column },
      };
    case "reveal/clear":
      return state.reveal === null ? state : { ...state, reveal: null };
    case "split/set": {
      const splits = splitEditor(
        state.splits,
        action.direction,
        state.tabs.activeId,
        tabIds(state.tabs),
      );
      return { ...state, splits };
    }
    case "split/close":
      return { ...state, splits: closeSplit(state.splits) };
    case "split/restore":
      return { ...state, splits: action.state };
    case "split/activate":
      return {
        ...state,
        splits: activateSecondary(state.splits, action.id, tabIds(state.tabs)),
      };
    case "mru/restore": {
      const order = pruneMru(action.order, tabIds(state.tabs));
      return { ...state, mru: { ...state.mru, order } };
    }
    case "mru/switcher":
      return { ...state, mru: { ...state.mru, switcher: action.switcher } };
    case "lsp/diagnostics":
      return {
        ...state,
        lspDiagnostics: applyDiagnosticsEvent(state.lspDiagnostics, action.event),
      };
    case "lsp/pullDiagnostics":
      return {
        ...state,
        lspPullDiagnostics: applyDiagnosticsEvent(
          state.lspPullDiagnostics,
          action.event,
          action.currentVersion,
        ),
      };
    case "dap/output": {
      // Bounded like the engine's console buffer: the dock renders a transcript, not a log sink.
      const next = [...state.dapConsole, action.line];
      return {
        ...state,
        dapConsole:
          next.length > DAP_CONSOLE_LINES ? next.slice(next.length - DAP_CONSOLE_LINES) : next,
      };
    }
    case "dap/output-clear":
      return state.dapConsole.length === 0 ? state : { ...state, dapConsole: [] };
    // ── documents (scaffold step 7) ────────────────────────────────────────────────────────
    case "document/loading": {
      const previous = state.documents[action.tabId];
      if (previous === undefined) {
        return state;
      }
      return {
        ...state,
        documents: {
          ...state.documents,
          [action.tabId]: {
            ...loadingDocument(previous.tabId, previous.workspace, previous.path),
            seed: previous.seed,
          },
        },
      };
    }
    case "document/opened": {
      const previous = state.documents[action.tabId];
      if (previous === undefined) {
        return state;
      }
      return {
        ...state,
        documents: {
          ...state.documents,
          [action.tabId]: openedDocument(previous, action.response),
        },
      };
    }
    case "document/error": {
      const previous = state.documents[action.tabId];
      if (previous === undefined) {
        return state;
      }
      return {
        ...state,
        documents: {
          ...state.documents,
          [action.tabId]: failedDocument(previous, action.message),
        },
      };
    }
    case "document/changed": {
      const changedTabs = state.tabs.tabs.map((tab) =>
        tab.id === action.tabId && !tab.pinned ? { ...tab, pinned: true } : tab,
      );
      const previous = state.documents[action.tabId];
      if (previous === undefined) {
        return state;
      }
      return {
        ...state,
        tabs: { ...state.tabs, tabs: changedTabs },
        documents: {
          ...state.documents,
          [action.tabId]: editedDocument(previous, action.text),
        },
      };
    }
    case "document/saving": {
      const previous = state.documents[action.tabId];
      if (previous === undefined) {
        return state;
      }
      return {
        ...state,
        documents: { ...state.documents, [action.tabId]: savingDocument(previous) },
      };
    }
    case "document/saved": {
      const previous = state.documents[action.tabId];
      if (previous === undefined) {
        return state;
      }
      return {
        ...state,
        documents: {
          ...state.documents,
          [action.tabId]: savedDocument(previous, action.response),
        },
      };
    }
    case "document/save-error": {
      const previous = state.documents[action.tabId];
      if (previous === undefined) {
        return state;
      }
      return {
        ...state,
        documents: {
          ...state.documents,
          [action.tabId]: { ...previous, saving: false, error: action.message },
        },
      };
    }
    case "document/conflict": {
      const previous = state.documents[action.tabId];
      if (previous === undefined) {
        return state;
      }
      return {
        ...state,
        documents: {
          ...state.documents,
          [action.tabId]: conflictedDocument(previous, action.kind, {
            diskDigest: action.diskDigest,
            servedDigest: action.servedDigest,
          }),
        },
      };
    }
    case "document/conflict-dismiss": {
      const previous = state.documents[action.tabId];
      if (previous === undefined) {
        return state;
      }
      return {
        ...state,
        documents: { ...state.documents, [action.tabId]: dismissedConflict(previous) },
      };
    }
    case "document/external": {
      const previous = state.documents[action.tabId];
      if (previous === undefined) {
        return state;
      }
      return {
        ...state,
        documents: { ...state.documents, [action.tabId]: externalChangeSeen(previous) },
      };
    }
    case "document/merged": {
      const previous = state.documents[action.tabId];
      if (previous === undefined) {
        return state;
      }
      return {
        ...state,
        documents: {
          ...state.documents,
          [action.tabId]: mergedDocument(previous, action.response),
        },
      };
    }
    case "document/merge-dismiss": {
      const previous = state.documents[action.tabId];
      if (previous === undefined) {
        return state;
      }
      return {
        ...state,
        documents: { ...state.documents, [action.tabId]: dismissedMerge(previous) },
      };
    }
    case "document/window": {
      const previous = state.documents[action.tabId];
      if (previous === undefined) {
        return state;
      }
      return {
        ...state,
        documents: {
          ...state.documents,
          [action.tabId]: windowedDocument(previous, {
            text: action.text,
            nextByte: action.nextByte,
            eof: action.eof,
          }),
        },
      };
    }
    case "document/text-replaced": {
      const previous = state.documents[action.tabId];
      if (previous === undefined) {
        return state;
      }
      // A merge apply is a normal edit of the buffer: the text becomes dirty against the old base.
      return {
        ...state,
        documents: {
          ...state.documents,
          [action.tabId]: {
            ...editedDocument(previous, action.text),
            merge: null,
          },
        },
      };
    }
    case "document/closed": {
      if (state.documents[action.tabId] === undefined) {
        return state;
      }
      const documents = { ...state.documents };
      delete documents[action.tabId];
      return { ...state, documents };
    }
    case "palette/open":
      return { ...state, paletteOpen: true, paletteMode: action.mode ?? "palette" };
    case "palette/close":
      return { ...state, paletteOpen: false, pendingChord: null };
    case "palette/toggle":
      return {
        ...state,
        paletteOpen: !state.paletteOpen,
        paletteMode: state.paletteOpen ? state.paletteMode : "palette",
      };
    case "chord/pending":
      return { ...state, pendingChord: action.prefix };
    case "settings/snapshot":
      return { ...state, settings: action.snapshot };
    case "settings/schema":
      return { ...state, settingsSchema: action.schema };
    case "settings/keymap":
      return { ...state, keymap: action.keymap };
    case "settings/doctor":
      return { ...state, doctor: action.report };
    case "settings/update":
      return { ...state, update: action.status };
    case "settings/inspection":
      return { ...state, keymapInspection: action.inspection };
    case "palette/candidates":
      return {
        ...state,
        paletteCandidates: {
          recent: action.recent,
          files: action.files,
          symbols: action.symbols,
          truncatedFiles: action.truncatedFiles,
          truncatedSymbols: action.truncatedSymbols,
        },
      };
    case "home/data":
      return { ...state, homeRecentFiles: action.recentFiles };
    case "settings/section":
      return { ...state, settingsSection: action.section };
    case "about/licences":
      return { ...state, licencesOpen: true };
    case "licences/close":
      return { ...state, licencesOpen: false };
    case "commands/used": {
      const recent = [
        action.command,
        ...state.recentCommands.filter((id) => id !== action.command),
      ].slice(0, 5);
      return { ...state, recentCommands: recent };
    }
    case "sidebar/toggle":
      return { ...state, sidebarVisible: !state.sidebarVisible };
    case "sidebar/show":
      return { ...state, sidebarVisible: true };
    case "sidebar/hide":
      return { ...state, sidebarVisible: false };
    case "bottom/toggle":
      return { ...state, bottom: state.bottom === action.panel ? null : action.panel };
    case "bottom/set":
      return { ...state, bottom: action.panel };
    case "bottom/close":
      return { ...state, bottom: null };
    case "git/changed":
      return { ...state, gitRevision: state.gitRevision + 1 };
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
    case "tabs/close-prompt":
      return { ...state, closePrompt: action.ids, closePromptQuit: action.quit === true };
    case "tabs/close-prompt-clear":
      return { ...state, closePrompt: null, closePromptQuit: false };
    case "work/tab":
      return { ...state, workTab: action.tab };
    case "attention/items":
      return { ...state, attention: action.items };
    case "attention/mute":
      return { ...state, attentionMuted: action.muted };
    case "attention/open":
      return { ...state, attentionOpen: true };
    case "attention/close":
      return { ...state, attentionOpen: false };
    case "announce":
      return { ...state, announcement: action.text };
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
