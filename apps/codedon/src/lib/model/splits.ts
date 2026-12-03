/**
 * The editor split's pure model (phase B8.6).
 *
 * The old IDE's `ide-split` capture is two editor panes, each with its own tab strip and its own
 * active tab. That is modelled here without React: the tab *set* stays one list (the shell's
 * `TabsState`), and the split adds a second active id plus a direction. `AppShell` renders the two
 * panes from this model; persistence is a versioned webview record (the same choice B8.2 made for
 * the terminal layout, and stated in the evidence).
 *
 * Invariants enforced by the reducers below:
 *  - a direction of `none` has no secondary active id;
 *  - the secondary active id is always a tab in the set (a close removes it and falls back);
 *  - splitting twice in another direction keeps the same secondary tab.
 */

/** `none` = one pane; `right` = side by side; `down` = stacked. */
export type SplitDirection = "none" | "right" | "down";

export interface SplitState {
  direction: SplitDirection;
  /** The secondary pane's active tab id (`null` when there is no split). */
  secondaryActiveId: string | null;
}

export const noSplit: SplitState = { direction: "none", secondaryActiveId: null };

/** The persisted record's version (a stale record is ignored, never migrated silently). */
export const SPLIT_RECORD_VERSION = 1;
export const SPLIT_STORAGE_KEY = "codedon:editor-split/v1";

export interface SplitRecord {
  version: number;
  direction: SplitDirection;
  secondaryPath: string | null;
}

/**
 * Split the editor, putting `activeId` in the secondary pane (`fallbackId` when the primary active
 * tab is the only one). Splitting while split keeps the secondary tab.
 */
export function splitEditor(
  state: SplitState,
  direction: Exclude<SplitDirection, "none">,
  activeId: string | null,
  tabIds: readonly string[],
): SplitState {
  if (state.direction !== "none" && state.secondaryActiveId !== null) {
    return { ...state, direction };
  }
  const secondary =
    activeId !== null && tabIds.includes(activeId) ? activeId : (tabIds.at(-1) ?? null);
  return { direction, secondaryActiveId: secondary };
}

/** Activate a tab in the secondary pane. */
export function activateSecondary(
  state: SplitState,
  id: string,
  tabIds: readonly string[],
): SplitState {
  if (state.direction === "none" || !tabIds.includes(id)) {
    return state;
  }
  return { ...state, secondaryActiveId: id };
}

/** Close the split (the secondary tab stays open in the primary tab set). */
export function closeSplit(state: SplitState): SplitState {
  return state.direction === "none" ? state : noSplit;
}

/** After a tab close, make sure the secondary active id still exists. */
export function afterTabClose(
  state: SplitState,
  closedId: string,
  tabIds: readonly string[],
): SplitState {
  if (state.direction === "none") {
    return noSplit;
  }
  if (state.secondaryActiveId !== closedId && state.secondaryActiveId !== null) {
    return state;
  }
  const fallback = tabIds.at(-1) ?? null;
  if (fallback === null) {
    return noSplit;
  }
  return { ...state, secondaryActiveId: fallback };
}

/** The CSS attribute value the shell paints the split container with. */
export function splitAttribute(state: SplitState): "none" | "right" | "down" {
  return state.direction;
}

/** The record to persist (path-free: tab ids change across sessions, active path is stable). */
export function toRecord(state: SplitState, pathOf: (tabId: string) => string | null): SplitRecord {
  return {
    version: SPLIT_RECORD_VERSION,
    direction: state.direction,
    secondaryPath: state.secondaryActiveId === null ? null : pathOf(state.secondaryActiveId),
  };
}

/** Parse a persisted record; anything malformed yields no split (never a guessed layout). */
export function fromRecord(raw: string | null): SplitRecord | null {
  if (raw === null) {
    return null;
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return null;
  }
  if (typeof parsed !== "object" || parsed === null) {
    return null;
  }
  const record = parsed as Partial<SplitRecord>;
  if (
    record.version !== SPLIT_RECORD_VERSION ||
    (record.direction !== "none" && record.direction !== "right" && record.direction !== "down") ||
    (record.secondaryPath !== null && typeof record.secondaryPath !== "string")
  ) {
    return null;
  }
  return {
    version: SPLIT_RECORD_VERSION,
    direction: record.direction,
    secondaryPath: record.secondaryPath ?? null,
  };
}

/** Resolve a restored record against the tabs that actually reopened. */
export function restoreSplit(
  record: SplitRecord | null,
  tabIdsByPath: ReadonlyMap<string, string>,
): SplitState {
  if (record === null || record.direction === "none" || record.secondaryPath === null) {
    return noSplit;
  }
  const secondaryActiveId = tabIdsByPath.get(record.secondaryPath) ?? null;
  if (secondaryActiveId === null) {
    return noSplit;
  }
  return { direction: record.direction, secondaryActiveId };
}
