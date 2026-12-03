/**
 * Settings search (phase B6): the pure view-model behind the Settings search field.
 *
 * Rules ported from the old product + VS Code (research §4.5): all tokens must match (`AND`), field
 * ranks are label prefix > label word prefix > label substring > id substring > keyword >
 * description, `@`-filters are parsed (not substring-matched), the blank query matches nothing (so
 * browse and search never show two row sets), and an unknown filter is an error chip — never a
 * silent zero-result. The count wording is the old capture's ("N matching rows across sections").
 */

import type { CatalogRow, SettingsSnapshot } from "./settings";
import { isModified } from "./settings";

/** The parsed query. */
export interface ParsedSearch {
  tokens: string[];
  filters: SearchFilter[];
  unknownFilters: string[];
}

export interface SearchFilter {
  kind: "modified" | "scope" | "advanced" | "id" | "section";
  value?: string;
}

export interface SearchHit {
  row: CatalogRow;
  score: number;
}

export interface SearchResult {
  rows: SearchHit[];
  /** The count line; empty when the query is blank. */
  countLine: string;
  /** The distinct sections the hits belong to (rendered as "Open section" actions). */
  sections: string[];
  unknownFilters: string[];
  /** `browse` when the query is blank, `search` otherwise. */
  mode: "browse" | "search";
}

/** The filters the UI offers (the error chip names the known ones). */
export const KNOWN_FILTERS = [
  "@modified",
  "@scope:user",
  "@scope:workspace",
  "@advanced",
  "@id:",
  "@section:",
];

/** Parse a query into lowercase tokens and filters. */
export function parseSearch(query: string): ParsedSearch {
  const tokens: string[] = [];
  const filters: SearchFilter[] = [];
  const unknownFilters: string[] = [];
  for (const raw of query.split(/\s+/)) {
    const piece = raw.trim();
    if (piece.length === 0) {
      continue;
    }
    if (!piece.startsWith("@")) {
      tokens.push(piece.toLowerCase());
      continue;
    }
    const [headRaw, ...rest] = piece.slice(1).split(":");
    const head = headRaw ?? "";
    const value = rest.join(":").toLowerCase();
    switch (head.toLowerCase()) {
      case "modified":
        filters.push({ kind: "modified" });
        break;
      case "scope":
        if (value === "user" || value === "workspace") {
          filters.push({ kind: "scope", value });
        } else {
          unknownFilters.push(piece);
        }
        break;
      case "advanced":
        filters.push({ kind: "advanced" });
        break;
      case "id":
        if (value.length > 0) {
          filters.push({ kind: "id", value });
        } else {
          unknownFilters.push(piece);
        }
        break;
      case "section":
        if (value.length > 0) {
          filters.push({ kind: "section", value });
        } else {
          unknownFilters.push(piece);
        }
        break;
      default:
        unknownFilters.push(piece);
    }
  }
  return { tokens, filters, unknownFilters };
}

function scoreRow(row: CatalogRow, tokens: string[]): number {
  if (tokens.length === 0) {
    return 1;
  }
  const label = row.label.toLowerCase();
  const id = row.id.toLowerCase();
  const description = row.description.toLowerCase();
  let total = 0;
  for (const token of tokens) {
    let best = 0;
    if (label.startsWith(token)) {
      best = 100;
    } else if (label.split(/[\s/]+/).some((word) => word.startsWith(token))) {
      best = 80;
    } else if (label.includes(token)) {
      best = 60;
    } else if (id.includes(token)) {
      best = 50;
    } else if (row.keywords.some((keyword) => keyword.toLowerCase().includes(token))) {
      best = 40;
    } else if (description.includes(token)) {
      best = 20;
    }
    if (best === 0) {
      return 0;
    }
    total += best;
  }
  return total;
}

function matchesFilter(
  row: CatalogRow,
  filter: SearchFilter,
  snapshot: SettingsSnapshot | null,
): boolean {
  switch (filter.kind) {
    case "modified":
      return isModified(snapshot, row.id) || row.status.kind === "action";
    case "scope":
      return row.scope === (filter.value === "workspace" ? "userandworkspace" : "user");
    case "advanced":
      // B6 ships no advanced-only rows: the filter is honest (matches nothing) but known.
      return false;
    case "id":
      return row.id.toLowerCase().includes(filter.value ?? "");
    case "section":
      return row.section === filter.value;
  }
}

/**
 * Search the catalog. The blank query returns the browse mode (no rows); the caller keeps painting
 * the section body. An unknown filter yields zero rows **plus** the chip, never a silent zero.
 */
export function searchCatalog(
  catalog: CatalogRow[],
  query: string,
  snapshot: SettingsSnapshot | null,
): SearchResult {
  const parsed = parseSearch(query);
  const blank =
    parsed.tokens.length === 0 && parsed.filters.length === 0 && parsed.unknownFilters.length === 0;
  if (blank) {
    return {
      rows: [],
      countLine: "",
      sections: [],
      unknownFilters: [],
      mode: "browse",
    };
  }
  if (parsed.unknownFilters.length > 0) {
    return {
      rows: [],
      countLine:
        "Unknown filter — try @modified, @scope:user, @scope:workspace, @advanced, @id:, @section:",
      sections: [],
      unknownFilters: parsed.unknownFilters,
      mode: "search",
    };
  }
  const hits: SearchHit[] = [];
  for (const row of catalog) {
    if (row.hidden || row.status.kind === "deferred") {
      continue;
    }
    if (!parsed.filters.every((filter) => matchesFilter(row, filter, snapshot))) {
      continue;
    }
    const score = scoreRow(row, parsed.tokens);
    if (score === 0) {
      continue;
    }
    hits.push({ row, score });
  }
  hits.sort((left, right) => right.score - left.score || left.row.id.localeCompare(right.row.id));
  const sections: string[] = [];
  for (const hit of hits) {
    const section = hit.row.section;
    if (!sections.includes(section)) {
      sections.push(section);
    }
  }
  const countLine =
    hits.length === 0
      ? `No setting matches “${query.trim()}”`
      : `${hits.length} matching row${hits.length === 1 ? "" : "s"} across ${sections.length} section${sections.length === 1 ? "" : "s"}`;
  return {
    rows: hits,
    countLine,
    sections,
    unknownFilters: [],
    mode: "search",
  };
}
