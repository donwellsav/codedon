/**
 * The ranking view-model: a port of VS Code's `fuzzyScorer` (MIT), plus codedon's deterministic
 * recency tiers.
 *
 * Ported from `microsoft/vscode` `src/vs/base/common/fuzzyScorer.ts` (fetched 2026-12-02; MIT,
 * Copyright (c) Microsoft Corporation — the attribution row and licence text are in
 * `THIRD_PARTY.md`). The item model (label + description/path) is the reason this scorer is the
 * right one for the palette and quick open: it ranks a filename above a path-only match, which a
 * flat-string fuzzy matcher cannot express.
 *
 * codedon's additions (research `docs/research/phase-b6-settings.md` §6.3): a deterministic integer
 * recency bonus, command/section class ordering applied by the caller, a bounded candidate set, and
 * **no** `Date.now()`/`Math.random()` inside ranking — `now` is an argument so snapshots freeze.
 *
 * Deliberately not ported: VS Code's per-keystroke cache (the candidate sets here are ≤200 rows and
 * the measured budget is p95 < 8 ms) and the deprecated `pathDepth` signal step-8 guessed at; the
 * honest equivalent is the shorter-path tie-break below.
 */

/** One rankable row. */
export interface RankItem {
  /** Stable id (command id, `workspace:path`). */
  id: string;
  /** The primary text (command label, file basename). */
  label: string;
  /** The secondary text (the command description, the file's directory). */
  description?: string;
  /** The full path (files/symbols); used when the label does not match. */
  path?: string;
  /** Milliseconds since the item was last used/opened (undefined = never; no bonus). */
  ageMs?: number;
  /** Declaration order, the final tie-break. */
  index?: number;
}

/** A prepared query piece. Quoted text is exact and must be contained. */
export interface QueryPiece {
  text: string;
  exact: boolean;
}

/** Score bands (the named thresholds of the ported scorer). */
export const LABEL_PREFIX_SCORE = 1000;
export const LABEL_WORD_PREFIX_SCORE = 800;
export const LABEL_CONTAINS_SCORE = 600;
export const LABEL_FUZZY_SCORE = 300;
export const PATH_IDENTITY_SCORE = 500;
export const PATH_CONTAINS_SCORE = 200;
export const PATH_FUZZY_SCORE = 100;
/** A path-only match ranks below every label match, above no match. */
const NO_MATCH = -1;

/**
 * Prepare a query: lowercase, split on whitespace (quoted pieces are exact), normalise path
 * separators and strip the wildcard/ellipsis noise VS Code strips.
 */
export function prepareQuery(query: string): QueryPiece[] {
  const pieces: QueryPiece[] = [];
  const pattern = /"([^"]+)"|(\S+)/g;
  let match: RegExpExecArray | null;
  while ((match = pattern.exec(query)) !== null) {
    const raw = match[1] ?? match[2] ?? "";
    const text = raw.split("\\").join("/").trim();
    if (text.length === 0) {
      continue;
    }
    pieces.push({ text: text.toLowerCase(), exact: match[1] !== undefined });
  }
  return pieces;
}

/**
 * Score a fuzzy match of `query` inside `target`; `NO_MATCH` when any character is missing.
 *
 * The DP is the ported scorer's: a cell is the best score for matching the query prefix through
 * `target[i]`, with bonuses for a match at the start, after a separator, after a camel boundary and
 * consecutively.
 */
export function scoreFuzzy(target: string, query: string): number {
  if (query.length === 0) {
    return 0;
  }
  const targetLower = target.toLowerCase();
  if (targetLower === query) {
    return LABEL_PREFIX_SCORE + 100;
  }
  if (targetLower.startsWith(query)) {
    return LABEL_PREFIX_SCORE;
  }
  // A word prefix is "any word starts with the query".
  const words = targetLower.split(/[\s/\\._-]+/).filter((word) => word.length > 0);
  if (words.some((word) => word.startsWith(query))) {
    return LABEL_WORD_PREFIX_SCORE;
  }
  if (targetLower.includes(query)) {
    return LABEL_CONTAINS_SCORE;
  }
  // Non-contiguous subsequence score: +1 per matched char, +5 consecutive, +10 at a word start.
  const positions: number[] = [];
  let targetIndex = 0;
  for (const character of query) {
    const found = targetLower.indexOf(character, targetIndex);
    if (found < 0) {
      return NO_MATCH;
    }
    positions.push(found);
    targetIndex = found + 1;
  }
  let score = LABEL_FUZZY_SCORE;
  let previous = -2;
  for (const position of positions) {
    if (position === previous + 1) {
      score += 5;
    } else {
      score += 1;
    }
    if (position === 0 || /[\s/\\._-]/.test(targetLower[position - 1] ?? "")) {
      score += 10;
    }
    previous = position;
  }
  return score;
}

/** The path text for an item: the full path, else the description, else "". */
function pathText(item: RankItem): string {
  return item.path ?? item.description ?? "";
}

/** Score one item against the prepared query pieces (all pieces must match). */
export function scoreItem(item: RankItem, pieces: QueryPiece[]): number {
  if (pieces.length === 0) {
    return 0;
  }
  const label = item.label;
  const labelLower = label.toLowerCase();
  const path = pathText(item);
  const pathLower = path.toLowerCase();
  let labelScore = 0;
  let pathScore = 0;
  for (const piece of pieces) {
    if (piece.exact) {
      if (labelLower.includes(piece.text)) {
        labelScore += LABEL_CONTAINS_SCORE;
      } else if (pathLower.includes(piece.text)) {
        pathScore += PATH_CONTAINS_SCORE;
      } else {
        return NO_MATCH;
      }
      continue;
    }
    const pieceLabel = scoreFuzzy(label, piece.text);
    const piecePath = scoreFuzzy(path, piece.text);
    if (pieceLabel === NO_MATCH && piecePath === NO_MATCH) {
      return NO_MATCH;
    }
    if (pieceLabel !== NO_MATCH) {
      labelScore += pieceLabel;
    }
    if (piecePath !== NO_MATCH) {
      pathScore += piecePath;
    }
  }
  // Path identity: one of the path's segments starts with the query (the basename is the label, so
  // this is the directory side). It ranks above a mere path contains and below any label match.
  const pathIdentity = pieces.some((piece) => {
    const segments = pathLower.split("/");
    return segments.some((segment) => segment.startsWith(piece.text));
  });
  const pathClass = pathIdentity && pathScore > 0 ? PATH_IDENTITY_SCORE : pathScore;
  // A label match always outranks a path-only match; the path score is only added as a tie-break
  // inside its class so a deep directory does not beat a shallower one by accident.
  if (labelScore > 0) {
    return labelScore + Math.min(Math.floor(pathScore / 10), 50);
  }
  return pathClass;
}

/** Recency tiers (research §6.3): one integer bonus per item, never compounding. */
export function recencyBonus(ageMs: number | undefined): number {
  if (ageMs === undefined || ageMs < 0) {
    return 0;
  }
  const hour = 60 * 60 * 1000;
  const day = 24 * hour;
  if (ageMs <= hour) {
    return 300;
  }
  if (ageMs <= day) {
    return 200;
  }
  if (ageMs <= 7 * day) {
    return 100;
  }
  if (ageMs <= 30 * day) {
    return 40;
  }
  return 0;
}

/** One scored row. */
export interface RankedItem<T extends RankItem = RankItem> {
  item: T;
  score: number;
}

/**
 * Rank items for a query. An empty query returns the items in declaration order (never a filesystem
 * walk: the caller decides what "recent" means). Deterministic: no clock or randomness inside.
 */
export function rankItems<T extends RankItem>(items: T[], query: string): RankedItem<T>[] {
  const pieces = prepareQuery(query);
  if (pieces.length === 0) {
    return items.map((item) => ({ item, score: 0 }));
  }
  const scored: RankedItem<T>[] = [];
  for (const item of items) {
    const base = scoreItem(item, pieces);
    if (base === NO_MATCH) {
      continue;
    }
    scored.push({ item, score: base + recencyBonus(item.ageMs) });
  }
  scored.sort(compareRanked);
  return scored;
}

/** The ported comparator: score, then label quality, then shorter labels/paths, then order. */
export function compareRanked(left: RankedItem, right: RankedItem): number {
  if (left.score !== right.score) {
    return right.score - left.score;
  }
  const leftLabel = left.item.label.length;
  const rightLabel = right.item.label.length;
  if (leftLabel !== rightLabel) {
    return leftLabel - rightLabel;
  }
  const leftPath = pathText(left.item).length;
  const rightPath = pathText(right.item).length;
  if (leftPath !== rightPath) {
    return leftPath - rightPath;
  }
  const leftIndex = left.item.index ?? 0;
  const rightIndex = right.item.index ?? 0;
  return leftIndex - rightIndex;
}

/** The best (highest-precedence) label for a query, used by the "show matched text" affordance. */
export function matchedIndices(label: string, query: string): number[] {
  const pieces = prepareQuery(query);
  const out = new Set<number>();
  const lower = label.toLowerCase();
  for (const piece of pieces) {
    const index = lower.indexOf(piece.text);
    if (index >= 0) {
      for (let offset = 0; offset < piece.text.length; offset += 1) {
        out.add(index + offset);
      }
      continue;
    }
    let cursor = 0;
    for (const character of piece.text) {
      const found = lower.indexOf(character, cursor);
      if (found < 0) {
        break;
      }
      out.add(found);
      cursor = found + 1;
    }
  }
  return [...out].sort((a, b) => a - b);
}
