/**
 * The global MRU (most-recently-used) tab switcher (phase B8.11).
 *
 * The old product's `Ctrl+Tab` / `Ctrl+Shift+Tab` cycle in **use order**, not strip order, and show
 * a visible list of the tabs while cycling. This module is the pure model: the persisted order, the
 * frozen order a switcher session cycles through, and the record codec. The reducer owns the state,
 * the controller owns the effects (activating a tab loads its document) and `TabSwitcher.tsx`
 * renders the list.
 *
 * Invariants:
 *  - the order always names live tabs only (`prune`);
 *  - the active tab is first (`touch` on every open/activate);
 *  - a switcher session freezes its order at open, so repeated `Ctrl+Tab` walks the same list even
 *    though each activation re-orders the persisted order underneath it.
 */

/** The versioned webview record (the same choice B8.2/B8.6 made for terminal layout and splits). */
export const MRU_RECORD_VERSION = 1;
export const MRU_STORAGE_KEY = "codedon:tab-mru/v1";
/** The most tab ids kept in the record (a session can open many; the tail is not needed). */
export const MRU_CAP = 50;

/** The open switcher list: a frozen order and the highlighted index. */
export interface MruSwitcher {
  open: boolean;
  /** The frozen tab ids, most recently used first (the active tab is at index 0 on open). */
  order: string[];
  /** The highlighted row. */
  index: number;
}

export interface MruState {
  /** The persisted use order, most recent first. */
  order: string[];
  /** The visible switcher, or `null` when closed. */
  switcher: MruSwitcher | null;
}

export const emptyMru: MruState = { order: [], switcher: null };

/** Move `id` to the front (idempotent) and cap the list. */
export function touchMru(order: readonly string[], id: string, cap = MRU_CAP): string[] {
  const next = [id, ...order.filter((candidate) => candidate !== id)];
  return next.slice(0, Math.max(1, cap));
}

/** Keep only ids that are still open tabs (a closed tab leaves the list). */
export function pruneMru(order: readonly string[], tabIds: readonly string[]): string[] {
  const live = new Set(tabIds);
  const kept = order.filter((id) => live.has(id));
  // A tab that appeared while the record was stale still belongs in the list, after the known ones.
  for (const id of tabIds) {
    if (!kept.includes(id)) {
      kept.push(id);
    }
  }
  return kept;
}

/**
 * The order a switcher session cycles through: the active tab first, then the persisted MRU order,
 * then any live tab the record did not know about. Deterministic and free of duplicates.
 */
export function switcherOrder(
  order: readonly string[],
  tabIds: readonly string[],
  activeId: string | null,
): string[] {
  const live = new Set(tabIds);
  const active = activeId !== null && live.has(activeId) ? activeId : null;
  const seen = new Set<string>();
  const result: string[] = [];
  const push = (id: string): void => {
    if (live.has(id) && !seen.has(id)) {
      seen.add(id);
      result.push(id);
    }
  };
  if (active !== null) {
    push(active);
  }
  for (const id of order) {
    push(id);
  }
  for (const id of tabIds) {
    push(id);
  }
  return result;
}

/** The next highlighted index for a frozen order (wraps at both ends). */
export function stepSwitcher(index: number, length: number, delta: number): number {
  if (length <= 0) {
    return 0;
  }
  const step = delta >= 0 ? 1 : -1;
  return (((index + step) % length) + length) % length;
}

/** The tab a switcher would activate (null for an empty list). */
export function switcherTarget(switcher: MruSwitcher): string | null {
  return switcher.order[switcher.index] ?? null;
}

/** The persisted record. */
export interface MruRecord {
  version: number;
  order: string[];
}

/** The record to write (deduplicated, capped). */
export function toMruRecord(order: readonly string[]): MruRecord {
  const seen = new Set<string>();
  const unique = order.filter((id) => {
    if (id.length === 0 || seen.has(id)) {
      return false;
    }
    seen.add(id);
    return true;
  });
  return { version: MRU_RECORD_VERSION, order: unique.slice(0, MRU_CAP) };
}

/** Parse a persisted record; anything malformed or from another version yields `null` (no guess). */
export function fromMruRecord(raw: string | null): string[] | null {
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
  const record = parsed as Partial<MruRecord>;
  if (record.version !== MRU_RECORD_VERSION || !Array.isArray(record.order)) {
    return null;
  }
  const order = record.order.filter((id): id is string => typeof id === "string" && id.length > 0);
  return [...new Set(order)].slice(0, MRU_CAP);
}
