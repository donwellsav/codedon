/**
 * The step-8 search/diagnostics view-model (framework-free, Vitest-tested).
 *
 * Two product rules from the step-8 research live here, in TypeScript because they are decisions
 * about what the UI shows, not about what the engine stores:
 *
 * 1. **Quick-open ranking is a view-model.** The engine returns path *candidates* (research E88)
 *    because the two best Rust fuzzy matchers (`nucleo`, `nucleo-matcher`) are MPL-2.0 and banned by
 *    `deny.toml`, so the ranking belongs here, deterministic and unit-tested.
 * 2. **A stale diagnostic set is kept but never applied to newer text** (research §4.5): a
 *    `publishDiagnostics` batch carries the document version it was computed for; when that version
 *    is older than the text the editor now holds, the batch is marked `stale` and the UI shows the
 *    count rather than gutter markers in the wrong place.
 *
 * The engine's `lsp.diagnostics` event already contains UTF-16 ranges (the engine translated the
 * server's encoding at the boundary), so this module never converts positions.
 */

/** One quick-open candidate, as `GET /v1/search/paths` returns it. */
export interface PathCandidate {
  path: string;
  lang: string;
}

/** One wire diagnostic from an `lsp.diagnostics` event (UTF-16 ranges). */
export interface WireDiagnostic {
  range: {
    start: { line: number; character: number };
    end: { line: number; character: number };
  };
  severity?: number;
  source?: string;
  code?: string;
  message: string;
}

/** The diagnostics the shell holds for one document path. */
export interface DocumentDiagnostics {
  path: string;
  documentVersion: number | null;
  diagnostics: WireDiagnostic[];
  truncated: boolean;
  stale: boolean;
}

/** All diagnostics the shell holds, keyed by root-relative path. */
export type DiagnosticsState = Readonly<Record<string, DocumentDiagnostics>>;

/** The `lsp.diagnostics` payload shape (structured, not trusted: parsed defensively). */
export interface LspDiagnosticsEvent {
  workspace?: string | null;
  server?: string | null;
  path?: string | null;
  document_version?: number | null;
  diagnostics?: unknown;
  truncated?: boolean;
}

const SEVERITY_ERROR = 1;

function isWireDiagnostic(value: unknown): value is WireDiagnostic {
  if (typeof value !== "object" || value === null) {
    return false;
  }
  const candidate = value as Partial<WireDiagnostic>;
  const range = candidate.range as WireDiagnostic["range"] | undefined;
  return (
    typeof candidate.message === "string" &&
    range !== undefined &&
    typeof range.start?.line === "number" &&
    typeof range.start?.character === "number" &&
    typeof range.end?.line === "number" &&
    typeof range.end?.character === "number"
  );
}

/**
 * Apply one `lsp.diagnostics` event to the shell's diagnostics state.
 *
 * - an empty list **clears** the document's diagnostics (the server's "all fixed" sign);
 * - a batch whose version is older than `currentVersion` is marked `stale`, kept for the count and
 *   never rendered as gutter markers;
 * - unknown payload shapes are ignored (never crash the event loop).
 */
export function applyDiagnosticsEvent(
  state: DiagnosticsState,
  event: LspDiagnosticsEvent,
  currentVersion: number | null = null,
): DiagnosticsState {
  const path = typeof event.path === "string" ? event.path : null;
  if (path === null) {
    return state;
  }
  const raw = Array.isArray(event.diagnostics) ? event.diagnostics : [];
  const diagnostics = raw.filter(isWireDiagnostic);
  if (diagnostics.length === 0) {
    const next = { ...state };
    delete next[path];
    return next;
  }
  const documentVersion =
    typeof event.document_version === "number" ? event.document_version : null;
  const stale =
    documentVersion !== null && currentVersion !== null && documentVersion < currentVersion;
  return {
    ...state,
    [path]: {
      path,
      documentVersion,
      diagnostics,
      truncated: event.truncated === true,
      stale,
    },
  };
}

/** `{ errors, warnings, total }` for the status bar / activity badge. */
export function diagnosticsSummary(state: DiagnosticsState): {
  errors: number;
  warnings: number;
  total: number;
} {
  let errors = 0;
  let warnings = 0;
  let total = 0;
  for (const document of Object.values(state)) {
    if (document.stale) {
      continue;
    }
    for (const diagnostic of document.diagnostics) {
      total += 1;
      if (diagnostic.severity === SEVERITY_ERROR) {
        errors += 1;
      } else {
        warnings += 1;
      }
    }
  }
  return { errors, warnings, total };
}

/** The index lifecycle, as `index.*` events report it. */
export interface IndexState {
  state: string;
  filesIndexed: number;
  filesTotal: number;
  builtAt: string | null;
  detail: string | null;
}

/** Parse an `index.*` event payload; `null` for anything else. */
export function indexStateFromEvent(type: string, payload: unknown): IndexState | null {
  if (!type.startsWith("index.") || typeof payload !== "object" || payload === null) {
    return null;
  }
  const raw = payload as {
    state?: unknown;
    files_indexed?: unknown;
    files_total?: unknown;
    built_at?: unknown;
    detail?: unknown;
  };
  return {
    state: typeof raw.state === "string" ? raw.state : "cold",
    filesIndexed: typeof raw.files_indexed === "number" ? raw.files_indexed : 0,
    filesTotal: typeof raw.files_total === "number" ? raw.files_total : 0,
    builtAt: typeof raw.built_at === "string" ? raw.built_at : null,
    detail: typeof raw.detail === "string" ? raw.detail : null,
  };
}

/** The honest one-line label for the index state. */
export function indexStateLabel(index: IndexState | null): string {
  if (index === null) {
    return "Index: —";
  }
  switch (index.state) {
    case "building":
      return `Indexing ${index.filesIndexed.toLocaleString("en-US")}/${index.filesTotal.toLocaleString("en-US")}…`;
    case "ready":
      return "Index ready";
    case "limit":
      return "Index limit reached";
    case "degraded":
      return "Index incomplete";
    case "cold":
      return "Index: not built";
    default:
      return `Index: ${index.state}`;
  }
}

/**
 * Rank path candidates for quick open: deterministic, no clock and no randomness.
 *
 * Scoring (higher wins, stable order breaks ties by path):
 * - exact basename equal → +100; basename prefix → +60; basename contains → +30;
 * - full-path prefix → +25; full-path substring → +12;
 * - subsequence match (gappy) → +6;
 * - shallower paths win by `-depth`.
 * Non-matching candidates are dropped.
 */
export function rankPathCandidates(
  query: string,
  candidates: readonly PathCandidate[],
  limit = 50,
): PathCandidate[] {
  const needle = query.trim().toLowerCase();
  if (needle.length === 0) {
    return [...candidates]
      .sort((left, right) => left.path.localeCompare(right.path))
      .slice(0, limit);
  }
  const scored = candidates
    .map((candidate) => ({ candidate, score: pathScore(needle, candidate.path) }))
    .filter((entry) => entry.score > 0)
    .sort((left, right) => {
      if (left.score !== right.score) {
        return right.score - left.score;
      }
      return left.candidate.path.localeCompare(right.candidate.path);
    });
  return scored.slice(0, limit).map((entry) => entry.candidate);
}

function pathScore(needle: string, path: string): number {
  const folded = path.toLowerCase();
  const basename = folded.slice(folded.lastIndexOf("/") + 1);
  const depth = folded.split("/").length - 1;
  let score = 0;
  if (basename === needle) {
    score += 100;
  } else if (basename.startsWith(needle)) {
    score += 60;
  } else if (basename.includes(needle)) {
    score += 30;
  }
  if (folded.startsWith(needle)) {
    score += 25;
  } else if (folded.includes(needle)) {
    score += 12;
  }
  if (score === 0 && isSubsequence(needle, folded)) {
    score += 6;
  }
  if (score === 0) {
    return 0;
  }
  return score - depth;
}

function isSubsequence(needle: string, haystack: string): boolean {
  let index = 0;
  for (const character of haystack) {
    if (character === needle[index]) {
      index += 1;
      if (index === needle.length) {
        return true;
      }
    }
  }
  return false;
}

/** A flattened path candidate from the shell's loaded file tree (quick open before the index). */
export function candidatesFromTree(
  nodes: ReadonlyArray<{ path: string; kind: string; children: ReadonlyArray<unknown> }>,
  languageOf: (path: string) => string = languageGuess,
): PathCandidate[] {
  const out: PathCandidate[] = [];
  const walk = (
    list: ReadonlyArray<{ path: string; kind: string; children: ReadonlyArray<unknown> }>,
  ): void => {
    for (const node of list) {
      if (node.kind === "file") {
        out.push({ path: node.path, lang: languageOf(node.path) });
      }
      const children = node.children as ReadonlyArray<{
        path: string;
        kind: string;
        children: ReadonlyArray<unknown>;
      }>;
      if (children.length > 0) {
        walk(children);
      }
    }
  };
  walk(nodes);
  return out;
}

/** A small extension → index language guess for display only (the engine's `files.lang` is the
 * authority; this never decides indexing). */
export function languageGuess(path: string): string {
  const extension = path.slice(path.lastIndexOf(".") + 1).toLowerCase();
  const known: Record<string, string> = {
    rs: "rust",
    ts: "typescript",
    tsx: "tsx",
    js: "javascript",
    py: "python",
    go: "go",
    c: "c",
    h: "c",
    cpp: "cpp",
    cc: "cpp",
    java: "java",
    cs: "csharp",
    rb: "ruby",
    php: "php",
    sh: "bash",
    ex: "elixir",
    json: "json",
    yaml: "yaml",
    yml: "yaml",
    html: "html",
    css: "css",
    xml: "xml",
    md: "markdown",
    toml: "toml",
    sql: "sql",
  };
  return known[extension] ?? "text";
}

/**
 * A sequence-number guard for cancellable search/completion requests.
 *
 * The UI never reuses an old request's result: `begin()` returns a token and only the newest token
 * is current. That is the view-model half of the engine's `$/cancelRequest` (the engine aborts the
 * language-server request when the HTTP request is dropped).
 */
export class RequestTracker {
  private sequence = 0;

  begin(): number {
    this.sequence += 1;
    return this.sequence;
  }

  isCurrent(token: number): boolean {
    return token === this.sequence;
  }

  cancelAll(): void {
    this.sequence += 1;
  }
}
