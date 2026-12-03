/**
 * The Search activity's view-model (phase B8.4): modes, request shapes, result flattening, the
 * replace plan and the measured query budget.
 *
 * **Parity note (documented, not hidden).** The engine's content search is SQLite FTS5: terms are
 * matched by the index, `mode` selects all/any/phrase, `path_glob` is an include filter, and
 * `case_sensitive` affects only the snippet match (FTS5 itself is case-insensitive). The old
 * product's `--ui-assert` search box used the same FTS index, so the semantics agree; a **regex**
 * content query is *not* offered here (FTS5 has no regex syntax) — the replace route does support
 * regex, and the dialog says so.
 */

/** The three search surfaces the engine exposes. */
export type SearchMode = "content" | "symbols" | "paths";
export const SEARCH_MODES: readonly SearchMode[] = ["content", "symbols", "paths"];
export const SEARCH_MODE_LABELS: Record<SearchMode, string> = {
  content: "Content",
  symbols: "Symbols",
  paths: "Files",
};

/** The content search's term semantics. */
export type ContentMode = "all" | "any" | "phrase";
export const CONTENT_MODES: readonly ContentMode[] = ["all", "any", "phrase"];

/** The live query fields. */
export interface SearchFields {
  mode: SearchMode;
  query: string;
  /** Include glob (`src/**\/*.rs`); content mode only. */
  include: string;
  /** Exclude glob (`target/**`); content and paths modes. */
  exclude: string;
  contentMode: ContentMode;
  caseSensitive: boolean;
  /** Treat the content query as a regular expression (the engine's bounded scan fallback). */
  regex: boolean;
  /** Context lines before/after each content match (0–5). */
  contextLines: number;
  lang: string;
}

export const DEFAULT_SEARCH_FIELDS: SearchFields = {
  mode: "content",
  query: "",
  include: "",
  exclude: "",
  contentMode: "all",
  caseSensitive: false,
  regex: false,
  contextLines: 0,
  lang: "",
};

/** The engine clamps these too; the UI states them so a page-cut is never a surprise. */
export const SEARCH_LIMIT_FILES = 50;
export const SEARCH_LIMIT_SYMBOLS = 100;
export const SEARCH_LIMIT_PATHS = 200;
/** The engine's context-line cap on a content snippet. */
export const MAX_CONTEXT_LINES = 5;

/** The `POST /v1/search/content` body. */
export function contentRequest(
  workspace: string,
  fields: SearchFields,
): {
  workspace: string;
  query: string;
  mode?: string;
  path_glob?: string;
  exclude_glob?: string;
  regex?: boolean;
  context_lines?: number;
  case_sensitive?: boolean;
  langs?: string[];
  limit_files?: number;
} {
  return {
    workspace,
    query: fields.query,
    ...(fields.regex || fields.contentMode === "all" ? {} : { mode: fields.contentMode }),
    ...(fields.include.trim().length === 0 ? {} : { path_glob: fields.include.trim() }),
    ...(fields.exclude.trim().length === 0 ? {} : { exclude_glob: fields.exclude.trim() }),
    ...(fields.regex ? { regex: true } : {}),
    ...(fields.contextLines > 0
      ? { context_lines: Math.min(MAX_CONTEXT_LINES, Math.round(fields.contextLines)) }
      : {}),
    ...(fields.caseSensitive ? { case_sensitive: true } : {}),
    ...(fields.lang.trim().length === 0 ? {} : { langs: [fields.lang.trim()] }),
    limit_files: SEARCH_LIMIT_FILES,
  };
}

/** The `GET /v1/search/symbols` query. */
export function symbolQuery(
  workspace: string,
  fields: SearchFields,
): { workspace: string; q: string; limit: number } {
  return { workspace, q: fields.query, limit: SEARCH_LIMIT_SYMBOLS };
}

/** The `GET /v1/search/paths` query (the exclude glob is shared with content mode). */
export function pathQuery(
  workspace: string,
  fields: SearchFields,
): { workspace: string; q: string; exclude_glob?: string; limit: number } {
  return {
    workspace,
    q: fields.query,
    ...(fields.exclude.trim().length === 0 ? {} : { exclude_glob: fields.exclude.trim() }),
    limit: SEARCH_LIMIT_PATHS,
  };
}

/** One rendered content hit (flattened from the response; snippets keep their line/column). */
export interface ContentRow {
  path: string;
  lang: string;
  matches: number | null;
  snippets: Array<{
    line: number;
    columnUtf16: number;
    preview: string;
    contextBefore: string[];
    contextAfter: string[];
  }>;
}

/** Flatten `ContentSearchResponse.hits` for the list. */
export function contentRows(
  hits: readonly {
    path: string;
    lang: string;
    matches?: number | null;
    snippets: readonly {
      line: number;
      column_utf16: number;
      preview: string;
      context_before?: readonly string[];
      context_after?: readonly string[];
    }[];
  }[],
): ContentRow[] {
  return hits.map((hit) => ({
    path: hit.path,
    lang: hit.lang,
    matches: hit.matches ?? null,
    snippets: hit.snippets.map((snippet) => ({
      line: snippet.line,
      columnUtf16: snippet.column_utf16,
      preview: snippet.preview,
      contextBefore: [...(snippet.context_before ?? [])],
      contextAfter: [...(snippet.context_after ?? [])],
    })),
  }));
}

/** One rendered symbol hit. */
export interface SymbolRow {
  path: string;
  name: string;
  kind: string;
  container: string | null;
  line: number;
}

/** Flatten `SymbolSearchResponse.hits`. */
export function symbolRows(
  hits: readonly {
    path: string;
    name: string;
    kind: string;
    container?: string | null;
    line: number;
  }[],
): SymbolRow[] {
  return hits.map((hit) => ({
    path: hit.path,
    name: hit.name,
    kind: hit.kind,
    container: hit.container ?? null,
    line: hit.line,
  }));
}

/** The one-line summary under the query box (honest about truncation, mode and duration). */
export function searchSummary(
  mode: SearchMode,
  response:
    | { files: number; matches: number; truncated: boolean; durationMs: number }
    | { hits: number; truncated: boolean; durationMs: number }
    | null,
  options: { regex?: boolean } = {},
): string {
  if (response === null) {
    return mode === "content"
      ? options.regex === true
        ? "Regex content search uses the engine's bounded scan (not the FTS index); every match is read from the files."
        : "Search file contents through the engine index."
      : mode === "symbols"
        ? "Search definitions and symbols through the engine index."
        : "Search file paths.";
  }
  const regexPrefix = mode === "content" && options.regex === true ? "bounded regex scan · " : "";
  if ("files" in response) {
    return `${regexPrefix}${response.files} file(s) · ${response.matches} match(es) · ${response.durationMs} ms${
      response.truncated ? " · capped" : ""
    }`;
  }
  return `${response.hits} hit(s) · ${response.durationMs} ms${response.truncated ? " · capped" : ""}`;
}

/** The explicit result count line the content mode renders above the list. */
export function resultCountLine(files: number, matches: number): string {
  return `${matches} match${matches === 1 ? "" : "es"} in ${files} file${files === 1 ? "" : "s"}`;
}

/** The replace-in-files fields (the dry run is the default; Apply is a second call). */
export interface ReplaceFields {
  find: string;
  replace: string;
  caseSensitive: boolean;
  regex: boolean;
  include: string;
}

export const DEFAULT_REPLACE_FIELDS: ReplaceFields = {
  find: "",
  replace: "",
  caseSensitive: false,
  regex: false,
  include: "",
};

/** The `POST /v1/files/replace` body (dry run unless `apply`). */
export function replaceRequest(
  workspace: string,
  fields: ReplaceFields,
  apply: boolean,
): {
  workspace: string;
  find: string;
  replace: string;
  case_sensitive: boolean;
  regex: boolean;
  include?: string;
  dry_run: boolean;
} {
  return {
    workspace,
    find: fields.find,
    replace: fields.replace,
    case_sensitive: fields.caseSensitive,
    regex: fields.regex,
    ...(fields.include.trim().length === 0 ? {} : { include: fields.include.trim() }),
    dry_run: !apply,
  };
}

/** The replace preview's one-line summary. */
export function replaceSummary(
  plan: {
    total_matches: number;
    files_changed: number;
    dry_run: boolean;
    truncated: boolean;
  } | null,
): string {
  if (plan === null) {
    return "Preview the replacement before it writes.";
  }
  const verb = plan.dry_run ? "would change" : "changed";
  return `${plan.total_matches} match(es) in ${plan.files_changed} file(s) ${verb}${
    plan.truncated ? " (capped)" : ""
  }.`;
}

/**
 * The ninety-fifth percentile of a sample (nearest-rank; 0 for an empty sample).
 *
 * The B8.4 budget is checked against this on this host, so the number is a measurement, not a
 * promise: `docs/scaffold-b8.3-b8.6-evidence.md` records the samples and the value.
 */
export function p95(samples: readonly number[]): number {
  if (samples.length === 0) {
    return 0;
  }
  const sorted = [...samples].sort((left, right) => left - right);
  const rank = Math.ceil(0.95 * sorted.length);
  return sorted[Math.min(rank, sorted.length) - 1] ?? 0;
}
