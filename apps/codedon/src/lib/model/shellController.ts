/**
 * The shell controller: the only place that performs IO for the UI (research §10.1 — components
 * render, view-models decide; side effects live here).
 *
 * Responsibilities:
 *  - poll `engine_status` and apply it to the reducer;
 *  - listen for the shell's `engine:state` and `ui:action` events (menu → `UiAction`);
 *  - once the engine is ready: load workspaces, open each one engine-side, load the root listing,
 *    subscribe to the SSE stream and apply the **gap → resync** rule;
 *  - open documents into tabs (`document_open`), track their text through the editor bridge, save
 *    them (`document_save` over a raw body), run the conflict state machine (reload / overwrite /
 *    merge) and stream the T3 viewer windows;
 *  - dispatch the side effects of `UiAction`s (folder dialog, restart, palette, about).
 *
 * It is framework-free: React attaches with `useSyncExternalStore` (see `useShell.ts`).
 */
import type { EngineEventFrame } from "../api/generated/EngineEventFrame";
import type { Workspace } from "../api/generated/Workspace";
import type { CommandClient } from "../api/commands";
import { eventEffect, subscribeEngineEvents } from "../api/events";
import { dapOutputLineOf } from "./dap";
import { appExit, toCommandFailure, type Transport } from "../api/transport";
import {
  buildAttentionItems,
  mergedDiagnostics,
  readAttentionMuted,
  writeAttentionMuted,
} from "./attention";
import {
  applyMergeChoices,
  eventInvalidatesBase,
  fileChangeOf,
  type ConflictChoice,
  type DocumentState,
} from "./document";
import { invalidUtf16Offset } from "../editor/primary";
import type { LspDiagnosticsEvent } from "./indexLsp";
import { createStore, type Store } from "./store";
import { initialState, listingKey, reducer, type Action, type ShellState } from "./shellReducer";
import { tabId as makeTabId } from "./tabs";
import { closeToRight, tabIds } from "./tabs";
import { SPLIT_STORAGE_KEY, fromRecord, restoreSplit, toRecord, type SplitRecord } from "./splits";
import { MRU_STORAGE_KEY, fromMruRecord, toMruRecord } from "./mru";
import { createCommandRuntime, type CommandRuntime } from "./commandsRuntime";
import type { KeyboardEventLike } from "./keymap";
import type { DispatchSource } from "./keymapDispatcher";

/** What the editor component registers with the controller (text access without React coupling). */
export interface EditorBridge {
  /** The current document text (`sliceDoc`), for save and merge payloads. */
  getText(): string;
  /** Replace the document text (a merge apply); the caller dispatches the resulting edit. */
  setText(text: string): void;
  /** Focus the editor (after a dialog closes). */
  focus(): void;
  /** Release the CodeMirror view (called when the tab closes). */
  dispose(): void;
}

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
  /** The one intent entry point: menus, the palette and keyboard shortcuts all land here. */
  runCommand(command: string, source?: DispatchSource): void;
  /** The keyboard path (normalise, match the sequence, dispatch). */
  handleKeyDown(event: KeyboardEventLike): boolean;
  /** Expire a pending multi-stroke prefix (called on an interval by the shell). */
  tick(): void;
  /** The settings/keymap/doctor/home side effects (render-free). */
  runtime: CommandRuntime;
  /** Open a workspace conversationally (folder dialog → engine create → refresh). */
  openWorkspaceDialog(): Promise<void>;
  /** Toggle a directory row (loads its children the first time). */
  toggleDirectory(workspace: string, path: string): Promise<void>;
  /** Open a document into a tab (idempotent for an already-open tab). */
  openFile(workspace: string, path: string, preview?: boolean): Promise<void>;
  /** Open (or focus) a file and reveal one 1-based line/column (a search/problem hit). */
  openFileAt(workspace: string, path: string, line: number, column: number): Promise<void>;
  /** Reveal a directory in the Explorer: switch activity, show the sidebar and expand ancestors. */
  revealPath(workspace: string, dir: string): Promise<void>;
  /** Activate a tab (loading its document the first time). */
  activateTab(id: string): Promise<void>;
  /** Request closing a tab; dirty tabs open the Save / Don’t save / Cancel prompt. */
  closeTab(id: string): Promise<void>;
  /** Close the family: `others`, `right`, or `all` (relative to `id`). */
  closeTabs(kind: "others" | "right" | "all", id: string): Promise<void>;
  /** Resolve the dirty-tab close prompt. */
  resolveClosePrompt(choice: "save" | "discard" | "cancel"): Promise<void>;
  /** The native window close path: dirty tabs prompt, clean tabs quit immediately. */
  requestAppQuit(): Promise<void>;
  /** Toggle a tab's pinned flag. */
  pinTab(id: string): void;
  /** Split the editor right/down, or close the split (phase B8.6). */
  setSplit(direction: "right" | "down" | "none"): void;
  /** Activate the tab shown in the secondary split pane. */
  activateSecondaryTab(id: string): void;
  /** Save the named tab's buffer from its registered editor (the split-safe save path). */
  saveTab(tabId: string): Promise<void>;
  /** Refresh the workspace list (also used by the gap resync). */
  refreshWorkspaces(): Promise<void>;
  /** Grant trust to a workspace (v1 has no revoke route). */
  trustWorkspace(workspace: string): Promise<void>;
  /** Re-read agent approvals, failed jobs and diagnostics into the attention list. */
  refreshAttention(): Promise<void>;
  /** Persist a job/check dismissal through the engine. */
  dismissAttention(id: string): Promise<void>;
  /** Set Do Not Disturb (persisted; mutes toasts, not approvals). */
  setAttentionMuted(muted: boolean): void;
  /** The editor component's registration (text provider for save/merge). */
  registerEditor(tabId: string, bridge: EditorBridge): void;
  unregisterEditor(tabId: string): void;
  /** Save the named buffer with its current text (`sliceDoc`). */
  saveDocument(tabId: string, text: string, options?: { overwrite?: boolean }): Promise<void>;
  /** Save the active buffer through its registered editor bridge. */
  saveActive(): Promise<void>;
  /** Re-read the file (conflict "Reload", or a clean external change). */
  reloadDocument(tabId: string): Promise<void>;
  /** Apply a conflict-dialog choice. */
  resolveConflict(tabId: string, choice: ConflictChoice): Promise<void>;
  /** Apply a merge with the user's per-region choices. */
  applyMerge(tabId: string, keep: ReadonlyMap<number, "ours" | "theirs">): void;
  /** Load the next T3 viewer window. */
  loadMoreWindow(tabId: string): Promise<void>;
}

export function createShellController(options: ShellControllerOptions): ShellController {
  const store = options.store ?? createStore<ShellState>(initialState);
  const editors = new Map<string, EditorBridge>();
  let pollTimer: ReturnType<typeof setInterval> | null = null;
  let unlisten: Array<() => void> = [];
  let unsubscribeEvents: (() => Promise<void>) | null = null;
  let eventSubscriptionStarted = false;
  let activeWorkspacesLoaded = false;
  let attentionInFlight = false;
  let lastAttentionAt = 0;
  // First-run routing: an empty registry should land on Home, not an empty Explorer. This is a
  // one-shot decision on the first workspace load; an explicit later Explorer choice is respected.
  let firstWorkspaceLoad = true;

  const dispatch = (action: Action): void => {
    const previous = store.getState();
    const next = reducer(previous, action);
    if (Object.is(next, previous)) {
      return;
    }
    store.setState(next);
    // The MRU order is webview-persisted like the split and terminal layout (a versioned record;
    // a malformed record restores nothing rather than a guessed order).
    if (next.mru.order !== previous.mru.order) {
      writeMruRecord(next.mru.order);
    }
  };

  /** The command runtime (defined once, after the controller's own helpers). */
  let runtime: CommandRuntime = null as unknown as CommandRuntime;

  const announce = (text: string): void => {
    dispatch({ type: "announce", text });
  };

  const refreshAttention = async (): Promise<void> => {
    if (attentionInFlight) {
      return;
    }
    attentionInFlight = true;
    try {
      const response = await options.client.attentionList();
      const state = store.getState();
      const diagnostics = buildAttentionItems({
        jobs: [],
        sessions: [],
        diagnostics: mergedDiagnostics(state.lspDiagnostics, state.lspPullDiagnostics),
      }).filter((item) => item.source === "problems");
      dispatch({
        type: "attention/items",
        items: [
          ...response.items.map((item) => ({
            id: item.id,
            source: item.source,
            severity: item.severity,
            title: item.title,
            detail: item.detail,
            command: item.command,
            action: item.action,
          })),
          ...diagnostics,
        ],
      });
    } catch {
      // Keep the previous rows; an engine hiccup must not look like "nothing needs you".
    } finally {
      attentionInFlight = false;
      lastAttentionAt = Date.now();
    }
  };

  const dismissAttention = async (id: string): Promise<void> => {
    try {
      await options.client.attentionDismiss(id);
      await refreshAttention();
    } catch (error) {
      announce(`Could not dismiss the attention row: ${toCommandFailure(error).message}`);
    }
  };

  const setAttentionMuted = (muted: boolean): void => {
    writeAttentionMuted(muted);
    dispatch({ type: "attention/mute", muted });
  };

  const pollEngine = async (): Promise<void> => {
    try {
      const status = await options.client.engineStatus();
      dispatch({ type: "engine/status", status });
      if (status.state === "ready" && !activeWorkspacesLoaded) {
        activeWorkspacesLoaded = true;
        await loadWorkspacesAndFiles();
        startEventStream();
        // Workspace scope settings and the session need the workspace list first.
        await runtime.loadSettings();
        await runtime.restoreSession();
        restorePersistedSplit();
        restorePersistedMru();
      }
      if (status.state === "ready" && Date.now() - lastAttentionAt > 5000) {
        void refreshAttention();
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

  /** Mark every open buffer a `file.changed` event invalidates (a badge, not a reload). */
  const noteFileChange = (payload: unknown): void => {
    const change = fileChangeOf(payload);
    if (change.path === null) {
      return;
    }
    for (const [id, document] of Object.entries(store.getState().documents)) {
      if (eventInvalidatesBase(document, change)) {
        dispatch({ type: "document/external", tabId: id });
      }
    }
  };

  const handleFrame = (frame: EngineEventFrame): void => {
    if (frame.kind === "gap") {
      dispatch({ type: "gap", reason: frame.gap.reason, dropped: frame.gap.dropped ?? 0 });
      void refreshWorkspaces().then(() => dispatch({ type: "gap/refreshed" }));
      return;
    }
    if (frame.event.type === "file.changed") {
      noteFileChange(frame.event.payload);
    }
    if (frame.event.type === "lsp.diagnostics") {
      // Phase B8.5: the engine's typed diagnostics event (UTF-16 ranges already translated). The
      // view-model drops unknown shapes and keeps the Problems merge honest about staleness.
      dispatch({ type: "lsp/diagnostics", event: frame.event.payload as LspDiagnosticsEvent });
    }
    if (frame.event.type === "dap.output") {
      // gaps-dap-source: log points and the run-to-cursor outcome are `dap.output` lines; the Debug
      // console renders them (telemetry is filtered engine-side). Unknown payloads are dropped.
      const line = dapOutputLineOf(frame.event.payload, String(frame.event.id));
      if (line !== null) {
        dispatch({ type: "dap/output", line });
      }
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
      case "refresh-git":
        // The SCM panel watches `gitRevision` and refetches on change.
        dispatch({ type: "git/changed" });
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
      if (firstWorkspaceLoad) {
        firstWorkspaceLoad = false;
        const current = store.getState();
        if (
          response.workspaces.length === 0 &&
          current.tabs.tabs.length === 0 &&
          current.activity === "explorer"
        ) {
          // Home is the real start surface (open folder, clone, library, command palette); the
          // empty Explorer is not a useful landing state for a brand-new install.
          dispatch({ type: "activity/set", activity: "home" });
        }
      }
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
      const created = await options.client.workspaceCreate({ path: folder, trust: false });
      announce(`Registered ${folder}. Trust it before running jobs in it.`);
      await refreshWorkspaces();
      dispatch({ type: "workspace/activate", id: created.workspace.id });
      runtime.markStep("open-workspace");
    } catch (error) {
      const failure = toCommandFailure(error);
      announce(`Could not register the workspace: ${failure.message}`);
    }
  };

  // ── documents ────────────────────────────────────────────────────────────────────────────

  const documentOf = (id: string): DocumentState | null => store.getState().documents[id] ?? null;

  const tabOf = (id: string): { workspace: string; path: string } | null => {
    const tab = store.getState().tabs.tabs.find((candidate) => candidate.id === id);
    return tab === undefined ? null : { workspace: tab.workspace, path: tab.path };
  };

  const loadViewerWindow = async (id: string): Promise<void> => {
    const document = documentOf(id);
    if (document === null || document.meta === null) {
      return;
    }
    try {
      const window = await options.client.documentWindow({
        workspace: document.workspace,
        path: document.path,
        start_byte: document.nextByte,
      });
      dispatch({
        type: "document/window",
        tabId: id,
        text: window.text,
        nextByte: window.next_byte,
        eof: window.eof,
      });
    } catch (error) {
      dispatch({
        type: "document/save-error",
        tabId: id,
        message: toCommandFailure(error).message,
      });
    }
  };

  const ensureDocument = async (id: string): Promise<void> => {
    const tab = tabOf(id);
    if (tab === null) {
      return;
    }
    dispatch({ type: "document/loading", tabId: id });
    try {
      const response = await options.client.documentOpen({
        workspace: tab.workspace,
        path: tab.path,
      });
      dispatch({ type: "document/opened", tabId: id, response });
      if (response.truncated) {
        announce(
          `${tab.path} is above the editing tier; it opens in the read-only large-file viewer.`,
        );
        await loadViewerWindow(id);
      }
    } catch (error) {
      const failure = toCommandFailure(error);
      dispatch({ type: "document/error", tabId: id, message: failure.message });
      announce(`Could not open ${tab.path}: ${failure.message}`);
    }
  };

  const openFile = async (
    workspace: string,
    path: string,
    preview = false,
  ): Promise<void> => {
    const id = makeTabId(workspace, path);
    const before = store.getState().documents[id];
    dispatch({ type: "tabs/open", workspace, path, preview });
    if (before === undefined) {
      await ensureDocument(id);
    } else {
      dispatch({ type: "tabs/activate", id });
    }
    runtime.markStep("open-file");
    runtime.persistSession();
  };

  const activateTab = async (id: string): Promise<void> => {
    dispatch({ type: "tabs/activate", id });
    runtime.persistSession();
    const document = documentOf(id);
    if (document !== null && document.status === "error") {
      await ensureDocument(id);
    }
  };

  // ── phase B8.6: the split, the tab close family, pinned tabs and position reveal ──────────

  const readSplitRecord = (): SplitRecord | null => {
    if (typeof globalThis === "undefined") {
      return null;
    }
    try {
      return fromRecord(globalThis.localStorage.getItem(SPLIT_STORAGE_KEY));
    } catch {
      return null;
    }
  };

  const writeSplitRecord = (): void => {
    if (typeof globalThis === "undefined") {
      return;
    }
    const state = store.getState();
    const tabs = state.tabs.tabs;
    const record = toRecord(state.splits, (id) => tabs.find((tab) => tab.id === id)?.path ?? null);
    try {
      globalThis.localStorage.setItem(SPLIT_STORAGE_KEY, JSON.stringify(record));
    } catch {
      // A denied storage write is not an error the user needs to see; the layout is still live.
    }
  };

  const restorePersistedSplit = (): void => {
    const record = readSplitRecord();
    if (record === null) {
      return;
    }
    const byPath = new Map(store.getState().tabs.tabs.map((tab) => [tab.path, tab.id]));
    dispatch({ type: "split/restore", state: restoreSplit(record, byPath) });
  };

  // ── phase B8.11: the persisted MRU tab order ─────────────────────────────────────────────

  const readMruOrder = (): string[] | null => {
    if (typeof globalThis === "undefined") {
      return null;
    }
    try {
      return fromMruRecord(globalThis.localStorage.getItem(MRU_STORAGE_KEY));
    } catch {
      return null;
    }
  };

  const writeMruRecord = (order: readonly string[]): void => {
    if (typeof globalThis === "undefined") {
      return;
    }
    try {
      globalThis.localStorage.setItem(MRU_STORAGE_KEY, JSON.stringify(toMruRecord(order)));
    } catch {
      // A denied storage write is not an error the user needs to see; the order is still live.
    }
  };

  const restorePersistedMru = (): void => {
    const order = readMruOrder();
    if (order === null || order.length === 0) {
      return;
    }
    dispatch({ type: "mru/restore", order });
  };

  const setSplit = (direction: "right" | "down" | "none"): void => {
    if (direction === "none") {
      dispatch({ type: "split/close" });
    } else {
      dispatch({ type: "split/set", direction });
    }
    writeSplitRecord();
  };

  const activateSecondaryTab = (id: string): void => {
    dispatch({ type: "split/activate", id });
  };

  const pinTab = (id: string): void => {
    dispatch({ type: "tabs/pin", id });
  };

  const closeTabs = async (kind: "others" | "right" | "all", id: string): Promise<void> => {
    const state = store.getState().tabs;
    let targets: string[];
    if (kind === "all") {
      targets = tabIds(state);
    } else if (kind === "others") {
      targets = tabIds(state).filter((candidate) => candidate !== id);
    } else {
      const kept = tabIds(closeToRight(state, id));
      targets = tabIds(state).filter((candidate) => !kept.includes(candidate));
    }
    await requestCloseTabs(targets);
    writeSplitRecord();
  };

  const saveTab = async (tabId: string): Promise<void> => {
    const bridge = editors.get(tabId);
    if (bridge !== undefined) {
      await saveDocument(tabId, bridge.getText());
    }
  };

  const openFileAt = async (
    workspace: string,
    path: string,
    line: number,
    column: number,
  ): Promise<void> => {
    // A navigation from a main-area panel (Problems, Home, Settings…) must reveal the editor; the
    // Search activity is a sidebar, so a search hit keeps it open. The Problems dock tab is part of
    // the shared bottom dock (phase B8.5), not the main area, so this never closes that panel.
    const activity = store.getState().activity;
    if (activity !== "explorer" && activity !== "search") {
      dispatch({ type: "activity/set", activity: "explorer" });
      dispatch({ type: "sidebar/show" });
    }
    await openFile(workspace, path);
    dispatch({ type: "tabs/reveal", tabId: makeTabId(workspace, path), line, column });
  };

  const ensureExpanded = async (workspace: string, path: string): Promise<void> => {
    const id = `${workspace}:${path}`;
    const state = store.getState();
    if (!state.expanded.includes(id)) {
      dispatch({ type: "tree/toggle", id });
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

  const revealPath = async (workspace: string, dir: string): Promise<void> => {
    dispatch({ type: "activity/set", activity: "explorer" });
    dispatch({ type: "sidebar/show" });
    const segments = dir.split("/").filter((segment) => segment.length > 0);
    for (let index = 0; index <= segments.length; index += 1) {
      await ensureExpanded(workspace, segments.slice(0, index).join("/"));
    }
  };

  const reloadDocument = async (id: string): Promise<void> => {
    const tab = tabOf(id);
    if (tab === null) {
      return;
    }
    const previous = documentOf(id);
    if (previous !== null && previous.documentId !== null) {
      try {
        await options.client.documentClose({ document_id: previous.documentId });
      } catch {
        // A released session is not an error the user needs to see; the re-open is the point.
      }
    }
    const bridge = editors.get(id);
    await ensureDocument(id);
    const reopened = documentOf(id);
    if (bridge !== null && bridge !== undefined && reopened?.status === "loaded") {
      // Re-seed the CodeMirror state with the disk bytes and drop the old undo history: a reload is
      // a new document, not an undoable edit of the old one.
      bridge.dispose();
      editors.delete(id);
    }
    announce("File reloaded from disk.");
  };

  const saveDocument = async (
    id: string,
    text: string,
    saveOptions?: { overwrite?: boolean },
  ): Promise<void> => {
    const document = documentOf(id);
    if (document === null || document.meta === null || document.documentId === null) {
      return;
    }
    const invalid = invalidUtf16Offset(text);
    if (invalid >= 0) {
      dispatch({
        type: "document/save-error",
        tabId: id,
        message: `the editor text contains an invalid UTF-16 unit at offset ${invalid}; it cannot be saved as UTF-8`,
      });
      announce("Could not save: the document contains invalid UTF-16.");
      return;
    }
    dispatch({ type: "document/saving", tabId: id });
    try {
      const bytes = new TextEncoder().encode(text);
      const response = await options.client.documentSave(
        {
          document_id: document.documentId,
          workspace: document.workspace,
          path: document.path,
          revision: document.revision,
          encoding: document.meta.encoding,
          ...(document.meta.bom === undefined ? {} : { bom: document.meta.bom }),
          eol_map: document.eolMap ?? "",
          ...(saveOptions?.overwrite === true || document.baseDigest === null
            ? {}
            : { base_digest: document.baseDigest }),
          create: false,
        },
        bytes,
      );
      dispatch({ type: "document/saved", tabId: id, response });
      announce(`Saved ${document.path}.`);
    } catch (error) {
      const failure = toCommandFailure(error);
      if (failure.code === "file_conflict") {
        const details =
          typeof failure.details === "object" && failure.details !== null
            ? (failure.details as Record<string, unknown>)
            : {};
        const kind =
          details.kind === "base" || details.kind === "deleted" ? details.kind : "external";
        const diskDigest = typeof details.disk_digest === "string" ? details.disk_digest : null;
        const servedDigest =
          typeof details.served_digest === "string" ? details.served_digest : null;
        if (kind === "external" && !document.dirty) {
          // Nothing to lose: reloading is the honest automatic action (architecture §4.1 E1.2).
          await reloadDocument(id);
          return;
        }
        dispatch({ type: "document/conflict", tabId: id, kind, diskDigest, servedDigest });
        announce(`The save of ${document.path} conflicted (${kind}); choose how to resolve it.`);
        return;
      }
      dispatch({ type: "document/save-error", tabId: id, message: failure.message });
      announce(`Could not save ${document.path}: ${failure.message}`);
    }
  };

  const saveActive = async (): Promise<void> => {
    const id = store.getState().tabs.activeId;
    if (id === null) {
      return;
    }
    const bridge = editors.get(id);
    if (bridge !== undefined) {
      await saveDocument(id, bridge.getText());
      return;
    }
    const document = documentOf(id);
    if (document !== null && document.status === "loaded" && !document.dirty) {
      await saveDocument(id, document.text);
    }
  };

  const applyMerge = (id: string, keep: ReadonlyMap<number, "ours" | "theirs">): void => {
    const document = documentOf(id);
    if (document === null || document.merge === null) {
      return;
    }
    const result = applyMergeChoices(document.merge, keep);
    if (!result.ok) {
      announce(`${result.unresolved} conflict(s) still need a choice before applying the merge.`);
      return;
    }
    dispatch({ type: "document/text-replaced", tabId: id, text: result.text });
    const bridge = editors.get(id);
    if (bridge !== undefined) {
      bridge.setText(result.text);
      bridge.focus();
    }
    announce("Merge applied; the buffer is modified and not yet saved.");
  };

  const resolveConflict = async (id: string, choice: ConflictChoice): Promise<void> => {
    if (choice === "cancel") {
      dispatch({ type: "document/conflict-dismiss", tabId: id });
      return;
    }
    if (choice === "reload") {
      dispatch({ type: "document/conflict-dismiss", tabId: id });
      await reloadDocument(id);
      return;
    }
    if (choice === "overwrite") {
      dispatch({ type: "document/conflict-dismiss", tabId: id });
      const bridge = editors.get(id);
      const document = documentOf(id);
      const text = bridge?.getText() ?? document?.text ?? "";
      // An explicit overwrite sends no base digest: the user has seen the conflict and chosen this.
      await saveDocument(id, text, { overwrite: true });
      return;
    }
    // Merge: ask the engine for structured regions; the panel renders them.
    const document = documentOf(id);
    if (document === null || document.documentId === null) {
      return;
    }
    dispatch({ type: "document/saving", tabId: id });
    try {
      const bridge = editors.get(id);
      const ours = bridge?.getText() ?? document.text;
      const response = await options.client.documentMerge({
        document_id: document.documentId,
        workspace: document.workspace,
        path: document.path,
        revision: document.revision,
        ours,
      });
      dispatch({ type: "document/merged", tabId: id, response });
      announce(
        response.conflicted
          ? `Merge computed: ${response.conflict_count} conflict(s) need a choice.`
          : "Merge computed: no conflicts.",
      );
    } catch (error) {
      const failure = toCommandFailure(error);
      dispatch({ type: "document/save-error", tabId: id, message: failure.message });
      announce(`Could not merge ${document.path}: ${failure.message}`);
    }
  };

  const loadMoreWindow = async (id: string): Promise<void> => {
    await loadViewerWindow(id);
  };

  const forceCloseTab = async (id: string): Promise<void> => {
    const document = documentOf(id);
    const bridge = editors.get(id);
    bridge?.dispose();
    editors.delete(id);
    if (document !== null && document.documentId !== null) {
      try {
        await options.client.documentClose({ document_id: document.documentId });
      } catch {
        // Closing a tab must not fail because the engine already forgot the buffer.
      }
    }
    dispatch({ type: "tabs/close", id });
  };

  const requestCloseTabs = async (ids: readonly string[]): Promise<void> => {
    const dirty = ids.filter((id) => documentOf(id)?.dirty === true);
    if (dirty.length === 0) {
      for (const id of ids) {
        await forceCloseTab(id);
      }
      return;
    }
    dispatch({ type: "tabs/close-prompt", ids: [...ids] });
  };

  const closeTab = async (id: string): Promise<void> => {
    await requestCloseTabs([id]);
  };

  const requestAppQuit = async (): Promise<void> => {
    const dirty = tabIds(store.getState().tabs).filter(
      (id) => documentOf(id)?.dirty === true,
    );
    if (dirty.length === 0) {
      await appExit();
      return;
    }
    dispatch({ type: "tabs/close-prompt", ids: dirty, quit: true });
  };

  const resolveClosePrompt = async (choice: "save" | "discard" | "cancel"): Promise<void> => {
    const ids = store.getState().closePrompt;
    const quit = store.getState().closePromptQuit;
    dispatch({ type: "tabs/close-prompt-clear" });
    if (ids === null || choice === "cancel") {
      return;
    }
    if (choice === "save") {
      for (const id of ids) {
        const document = documentOf(id);
        if (document === null || !document.dirty) {
          continue;
        }
        const bridge = editors.get(id);
        await saveDocument(id, bridge?.getText() ?? document.text);
        if (documentOf(id)?.dirty === true) {
          announce(`Kept ${document.path} open: the save did not complete.`);
          return;
        }
      }
    }
    if (quit) {
      await appExit();
      return;
    }
    for (const id of ids) {
      await forceCloseTab(id);
    }
  };

  const registerEditor = (id: string, bridge: EditorBridge): void => {
    const existing = editors.get(id);
    if (existing !== undefined && existing !== bridge) {
      existing.dispose();
    }
    editors.set(id, bridge);
  };

  const unregisterEditor = (id: string): void => {
    editors.delete(id);
  };

  // ── global intents: the command runtime ────────────────────────────────────────────────

  const restartEngine = async (): Promise<void> => {
    try {
      const status = await options.client.engineRestart();
      dispatch({ type: "engine/status", status });
      announce("Engine restart requested.");
    } catch (error) {
      announce(`Engine restart deferred: ${toCommandFailure(error).message}`);
    }
  };

  const trustWorkspace = async (workspace: string): Promise<void> => {
    try {
      await options.client.workspaceTrust(workspace);
      await refreshWorkspaces();
      runtime.markStep("trust-workspace");
      await runtime.loadSettings();
      announce("Workspace trusted.");
    } catch (error) {
      announce(`Could not trust the workspace: ${toCommandFailure(error).message}`);
    }
  };

  const setActivity = (activity: ShellState["activity"]): void => {
    dispatch({ type: "activity/set", activity });
    if (activity === "explorer" || activity === "search") {
      dispatch({ type: "sidebar/show" });
    } else {
      dispatch({ type: "sidebar/hide" });
    }
  };

  const openSettingsAbout = (): void => {
    dispatch({ type: "settings/section", section: "about" });
    dispatch({ type: "about/open" });
  };

  runtime = createCommandRuntime({
    client: options.client,
    dispatch,
    getState: store.getState,
    announce,
    openWorkspaceDialog,
    openFile,
    activateTab,
    closeTab,
    saveActive,
    refreshWorkspaces,
    restartEngine,
    trustWorkspace,
    setActivity,
    openSettingsAbout,
    closeAbout: () => dispatch({ type: "about/close" }),
  });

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
    dispatch({ type: "attention/mute", muted: readAttentionMuted() });
    // Settings must be reachable even when the engine is not (research §4.1): load them first, then
    // start the engine handshake. The theme is applied before the window is shown (`app_ready`).
    void runtime.loadSettings();
    void pollEngine();
    pollTimer = setInterval(() => {
      void pollEngine();
    }, options.pollIntervalMs ?? 1500);

    void options.transport
      .listen<{ command?: string }>("command:invoke", (event) => {
        if (typeof event?.command === "string") {
          runtime.run(event.command, "menu");
        }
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
    for (const bridge of editors.values()) {
      bridge.dispose();
    }
    editors.clear();
    eventSubscriptionStarted = false;
    activeWorkspacesLoaded = false;
  };

  return {
    store,
    start,
    stop,
    dispatch,
    runCommand: runtime.run,
    handleKeyDown: runtime.handleKeyDown,
    tick: runtime.tick,
    runtime,
    openWorkspaceDialog,
    toggleDirectory,
    openFile,
    openFileAt,
    revealPath,
    activateTab,
    closeTab,
    closeTabs,
    resolveClosePrompt,
    requestAppQuit,
    pinTab,
    setSplit,
    activateSecondaryTab,
    saveTab,
    refreshWorkspaces,
    trustWorkspace,
    refreshAttention,
    dismissAttention,
    setAttentionMuted,
    registerEditor,
    unregisterEditor,
    saveDocument,
    saveActive,
    reloadDocument,
    resolveConflict,
    applyMerge,
    loadMoreWindow,
  };
}
