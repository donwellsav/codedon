/**
 * Tabs view-model (pure). Step 6's tab strip is real: opening a file from the tree opens a tab that
 * the read-only preview fills. The editor (CodeMirror 6) replaces the preview body in step 7; the
 * tab model itself is not throwaway.
 */
export interface Tab {
  id: string;
  workspace: string;
  path: string;
  title: string;
  /** `preview` exists so step 7 can implement "open, then pin"; step 6 always pins on open. */
  pinned: boolean;
}

export interface TabsState {
  tabs: Tab[];
  activeId: string | null;
}

export const emptyTabs: TabsState = { tabs: [], activeId: null };

export function tabId(workspace: string, path: string): string {
  return `${workspace}:${path}`;
}

/** The tab title: the last path segment (or the workspace name for the root). */
export function tabTitle(path: string): string {
  const segments = path.split("/").filter((segment) => segment.length > 0);
  return segments.at(-1) ?? "(root)";
}

/** Open (or activate) a tab. Opening the same file twice focuses the existing tab. */
export function openTab(state: TabsState, workspace: string, path: string): TabsState {
  const id = tabId(workspace, path);
  const existing = state.tabs.find((tab) => tab.id === id);
  if (existing !== undefined) {
    return { tabs: state.tabs, activeId: id };
  }
  const tab: Tab = { id, workspace, path, title: tabTitle(path), pinned: true };
  return { tabs: [...state.tabs, tab], activeId: id };
}

/** Close a tab and choose the neighbour that should become active. */
export function closeTab(state: TabsState, id: string): TabsState {
  const index = state.tabs.findIndex((tab) => tab.id === id);
  if (index === -1) {
    return state;
  }
  const tabs = state.tabs.filter((tab) => tab.id !== id);
  if (state.activeId !== id) {
    return { tabs, activeId: state.activeId };
  }
  const next = tabs[index] ?? tabs[index - 1] ?? null;
  return { tabs, activeId: next?.id ?? null };
}

/** Activate a tab (no-op for an unknown id). */
export function activateTab(state: TabsState, id: string): TabsState {
  if (!state.tabs.some((tab) => tab.id === id)) {
    return state;
  }
  return { ...state, activeId: id };
}

/** Move the active tab by `delta` (Ctrl+Tab / Ctrl+Shift+Tab), wrapping at the ends. */
export function cycleTab(state: TabsState, delta: number): TabsState {
  if (state.tabs.length === 0) {
    return state;
  }
  const current = state.tabs.findIndex((tab) => tab.id === state.activeId);
  const index = (((current + delta) % state.tabs.length) + state.tabs.length) % state.tabs.length;
  const next = state.tabs[index];
  return next === undefined ? state : { ...state, activeId: next.id };
}

export function activeTab(state: TabsState): Tab | null {
  return state.tabs.find((tab) => tab.id === state.activeId) ?? null;
}

// ── phase B8.6: the tab context menu's close family and pin ────────────────────────────────

/** The tab ids, in strip order (the split model resolves its secondary tab against this). */
export function tabIds(state: TabsState): string[] {
  return state.tabs.map((tab) => tab.id);
}

/** Close every tab except `id` (which becomes active). */
export function closeOthers(state: TabsState, id: string): TabsState {
  const tab = state.tabs.find((candidate) => candidate.id === id);
  return tab === undefined ? state : { tabs: [tab], activeId: id };
}

/** Close `id` and every tab to its right. */
export function closeToRight(state: TabsState, id: string): TabsState {
  const index = state.tabs.findIndex((tab) => tab.id === id);
  if (index === -1) {
    return state;
  }
  const tabs = state.tabs.slice(0, index + 1);
  const activeId = tabs.some((tab) => tab.id === state.activeId) ? state.activeId : id;
  return { tabs, activeId };
}

/** Close every tab. */
export function closeAllTabs(): TabsState {
  return emptyTabs;
}

/** Toggle a tab's pinned flag; pinning does not reorder the strip. */
export function pinTab(state: TabsState, id: string): TabsState {
  const index = state.tabs.findIndex((tab) => tab.id === id);
  if (index === -1) {
    return state;
  }
  const tabs = state.tabs.map((tab) => (tab.id === id ? { ...tab, pinned: !tab.pinned } : tab));
  return { ...state, tabs };
}
