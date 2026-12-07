/**
 * The LSP view-model (phase B8.5): the wire's `unknown` result projections and the Problems merge.
 *
 * The engine translates every server position to UTF-16 before it reaches this module, so nothing
 * here converts encodings. A result is `unknown` by contract (the server's own schema), which is why
 * every projection is defensive: an unexpected shape yields `null`/`[]`, never a crash in the event
 * loop or the editor.
 *
 * The Problems merge is the product rule from the old IDE: LSP rows and `cargo check` rows live in
 * one list, each labelled with its **source**, filtered by source and severity, and each row
 * navigates to `path:line:column`.
 */
import type { DocumentDiagnostics, DiagnosticsState, WireDiagnostic } from "../model/indexLsp";
import type { LspCodeLensView } from "../api/generated/LspCodeLensView";
import type { LspConfigServerView } from "../api/generated/LspConfigServerView";
import type { LspInlayHintView } from "../api/generated/LspInlayHintView";
import type { LspPullDiagnosticsResponse } from "../api/generated/LspPullDiagnosticsResponse";
import type { LspSemanticTokenView } from "../api/generated/LspSemanticTokenView";
import type { LspWorkspaceSymbolView } from "../api/generated/LspWorkspaceSymbolView";

/** One UTF-16 range on the wire. */
export interface WireRange {
  start: { line: number; character: number };
  end: { line: number; character: number };
}

/** One Problem row, merged from either source. */
export interface ProblemRow {
  /** `lsp` or `check`. */
  source: "lsp" | "check";
  /** The engine/server id ("rust-analyzer", "rustc") when known. */
  sourceName: string | null;
  path: string;
  line: number;
  column: number;
  severity: "error" | "warning" | "info" | "hint";
  message: string;
  /** The diagnostic code (`E0308`, `unused_variables`), when known. */
  code: string | null;
  /** The document version for LSP rows (a stale batch is not navigated as if current). */
  documentVersion?: number | null;
}

/** LSP severities: 1 error, 2 warning, 3 information, 4 hint. */
export function severityName(severity: number | undefined): ProblemRow["severity"] {
  switch (severity) {
    case 1:
      return "error";
    case 2:
      return "warning";
    case 3:
      return "info";
    case 4:
      return "hint";
    default:
      return "warning";
  }
}

/** The `check` diagnostic level's severity projection (the engine's `error`/`warning`/… words). */
export function checkSeverity(level: string): ProblemRow["severity"] {
  const folded = level.toLowerCase();
  if (folded.includes("error")) {
    return "error";
  }
  if (folded.includes("warn")) {
    return "warning";
  }
  if (folded.includes("note") || folded.includes("info")) {
    return "info";
  }
  return "hint";
}

/** True for a severity the default filter keeps (errors and warnings). */
export function isProblemSeverity(severity: string): severity is ProblemRow["severity"] {
  return ["error", "warning", "info", "hint"].includes(severity);
}

/** LSP diagnostics state → rows (a stale batch is excluded: its positions may be wrong). */
export function lspProblemRows(state: DiagnosticsState, sourceName = "LSP"): ProblemRow[] {
  const rows: ProblemRow[] = [];
  for (const document of Object.values(state)) {
    if (document.stale) {
      continue;
    }
    for (const diagnostic of document.diagnostics) {
      rows.push({
        source: "lsp",
        sourceName:
          typeof diagnostic.source === "string" && diagnostic.source.length > 0
            ? diagnostic.source
            : sourceName,
        path: document.path,
        line: diagnostic.range.start.line + 1,
        column: diagnostic.range.start.character + 1,
        severity: severityName(diagnostic.severity),
        message: diagnostic.message,
        code: typeof diagnostic.code === "string" ? diagnostic.code : null,
        documentVersion: document.documentVersion,
      });
    }
  }
  return rows;
}

/** The engine's check-diagnostic row (the `check-result/1` wire type's fields we render). */
export interface CheckProblem {
  file: string;
  line: number;
  column: number;
  level: string;
  message: string;
  code?: string | null;
}

/** Check diagnostics → rows (the check rows use 1-based positions already). */
export function checkProblemRows(problems: readonly CheckProblem[]): ProblemRow[] {
  return problems.map((problem) => ({
    source: "check",
    sourceName: problem.code?.startsWith("E") === true ? "rustc" : "cargo",
    path: problem.file,
    line: problem.line,
    column: problem.column,
    severity: checkSeverity(problem.level),
    message: problem.message,
    code: problem.code ?? null,
  }));
}

/** The Problems filters. */
export interface ProblemFilters {
  /** `all`, or one source. */
  source: "all" | "lsp" | "check";
  /** `all`, or one severity. */
  severity: "all" | ProblemRow["severity"];
}

export const DEFAULT_PROBLEM_FILTERS: ProblemFilters = { source: "all", severity: "all" };

/** Apply the two independent filters. */
export function filterProblems(rows: readonly ProblemRow[], filters: ProblemFilters): ProblemRow[] {
  return rows.filter(
    (row) =>
      (filters.source === "all" || row.source === filters.source) &&
      (filters.severity === "all" || row.severity === filters.severity),
  );
}

/** `{ errors, warnings, files, bySource }` for the panel header (computed over the *merged* set). */
export function problemCounts(rows: readonly ProblemRow[]): {
  errors: number;
  warnings: number;
  files: number;
  lsp: number;
  check: number;
} {
  const files = new Set<string>();
  let errors = 0;
  let warnings = 0;
  let lsp = 0;
  let check = 0;
  for (const row of rows) {
    files.add(row.path);
    if (row.severity === "error") {
      errors += 1;
    } else if (row.severity === "warning") {
      warnings += 1;
    }
    if (row.source === "lsp") {
      lsp += 1;
    } else {
      check += 1;
    }
  }
  return { errors, warnings, files: files.size, lsp, check };
}

/** `path:line:column` — the row's stable identity and its accessible label. */
export function problemPosition(row: ProblemRow): string {
  return `${row.path}:${row.line}:${row.column}`;
}

// ── result projections (defensive: the result is the server's `unknown`) ────────────────────

function asRecord(value: unknown): Record<string, unknown> | null {
  return typeof value === "object" && value !== null ? (value as Record<string, unknown>) : null;
}

/** A hover result's plain text, or `null` when the server sent nothing renderable. */
export function hoverText(result: unknown): string | null {
  if (typeof result === "string") {
    return result;
  }
  const record = asRecord(result);
  if (record === null) {
    return null;
  }
  const contents = record.contents;
  if (typeof contents === "string") {
    return contents;
  }
  const content = asRecord(contents);
  if (content !== null && typeof content.value === "string") {
    return content.value;
  }
  if (Array.isArray(contents)) {
    const parts = contents
      .map((entry) =>
        typeof entry === "string"
          ? entry
          : typeof asRecord(entry)?.value === "string"
            ? (asRecord(entry)?.value as string)
            : null,
      )
      .filter((entry): entry is string => entry !== null);
    return parts.length === 0 ? null : parts.join("\n");
  }
  return null;
}

/** One completion item. */
export interface CompletionEntry {
  label: string;
  detail: string | null;
  kind: number | null;
  insertText: string;
}

/** Completion items from a `CompletionList` (or a bare array), bounded. */
export function completionEntries(result: unknown, limit = 50): CompletionEntry[] {
  const list = Array.isArray(result)
    ? result
    : ((asRecord(result)?.items as unknown[] | undefined) ?? []);
  return list
    .slice(0, limit)
    .map((entry) => {
      const item = asRecord(entry);
      const label = typeof item?.label === "string" ? item.label : null;
      if (label === null) {
        return null;
      }
      return {
        label,
        detail: typeof item?.detail === "string" ? item.detail : null,
        kind: typeof item?.kind === "number" ? item.kind : null,
        insertText: typeof item?.insertText === "string" ? item.insertText : label,
      };
    })
    .filter((entry): entry is CompletionEntry => entry !== null);
}

/** One location result (`Location` or `LocationLink`). */
export interface LocationEntry {
  path: string;
  line: number;
  column: number;
}

function locationOf(value: unknown): LocationEntry | null {
  const record = asRecord(value);
  if (record === null) {
    return null;
  }
  const uri = record.uri ?? record.targetUri;
  const range = asRecord(record.range ?? record.targetSelectionRange ?? record.targetRange);
  if (typeof uri !== "string" || range === null) {
    return null;
  }
  const start = asRecord(range.start);
  if (start === null || typeof start.line !== "number" || typeof start.character !== "number") {
    return null;
  }
  // The engine's file URIs are `file://` URIs; the UI opens root-relative paths.
  const path = uri.startsWith("file://") ? decodeURIComponent(uri.replace(/^file:\/\//, "")) : uri;
  return { path, line: start.line + 1, column: start.character + 1 };
}

/** Normalise a definition/references result (`Location | Location[] | LocationLink[]`). */
export function locationsFrom(result: unknown, limit = 50): LocationEntry[] {
  if (Array.isArray(result)) {
    return result
      .map(locationOf)
      .filter((entry): entry is LocationEntry => entry !== null)
      .slice(0, limit);
  }
  const single = locationOf(result);
  return single === null ? [] : [single];
}

/** One document symbol row (flat: the outline renders depth as a level). */
export interface OutlineSymbol {
  name: string;
  kind: string;
  line: number;
  level: number;
}

const SYMBOL_KINDS: Record<number, string> = {
  1: "file",
  2: "module",
  3: "namespace",
  4: "package",
  5: "class",
  6: "method",
  7: "property",
  8: "field",
  9: "constructor",
  10: "enum",
  11: "interface",
  12: "function",
  13: "variable",
  14: "constant",
  15: "string",
  16: "number",
  17: "boolean",
  18: "array",
  19: "object",
  20: "key",
  21: "null",
  22: "enum member",
  23: "struct",
  24: "event",
  25: "operator",
  26: "type parameter",
};

/** Flatten a `documentSymbol` result (`DocumentSymbol[]` or `SymbolInformation[]`). */
export function outlineFrom(result: unknown, maxRows = 200): OutlineSymbol[] {
  const out: OutlineSymbol[] = [];
  const walk = (entries: unknown[], level: number): void => {
    for (const entry of entries) {
      if (out.length >= maxRows) {
        return;
      }
      const record = asRecord(entry);
      if (record === null || typeof record.name !== "string") {
        continue;
      }
      const start = asRecord(asRecord(record.selectionRange ?? record.range)?.start);
      const line = typeof start?.line === "number" ? start.line + 1 : 1;
      const kind =
        typeof record.kind === "number" ? (SYMBOL_KINDS[record.kind] ?? "symbol") : "symbol";
      out.push({ name: record.name, kind, line, level });
      const children = record.children;
      if (Array.isArray(children)) {
        walk(children, level + 1);
      }
    }
  };
  if (Array.isArray(result)) {
    walk(result, 0);
  } else {
    const record = asRecord(result);
    if (record !== null && typeof record.name === "string") {
      walk([result], 0);
    }
  }
  return out;
}

/** The one-line rename-plan summary the dialog shows before Apply. */
export function planSummary(plan: {
  title: string;
  files: readonly { path: string; edits: number; changed: boolean }[];
  refused: readonly { path: string; reason: string }[];
  total_bytes: number;
}): string {
  const changed = plan.files.filter((file) => file.changed).length;
  const refused = plan.refused.length === 0 ? "" : ` · ${plan.refused.length} refused`;
  return `${plan.title}: ${changed} file(s), ${plan.total_bytes} byte(s)${refused}`;
}

/** What the editor's diagnostics gutter renders: one `setDiagnostics` row per wire diagnostic. */
export interface LintRow {
  from: number;
  to: number;
  severity: "error" | "warning" | "info" | "hint";
  message: string;
  source: string;
}

/** Convert one document's diagnostics to `@codemirror/lint` rows for the view's current text. */
export function lintRows(
  document: DocumentDiagnostics | undefined,
  lineToOffset: (line: number, character: number) => number,
): LintRow[] {
  if (document === undefined || document.stale) {
    return [];
  }
  return document.diagnostics.map((diagnostic) => {
    const from = lineToOffset(diagnostic.range.start.line, diagnostic.range.start.character);
    const to = Math.max(
      from,
      lineToOffset(diagnostic.range.end.line, diagnostic.range.end.character),
    );
    return {
      from,
      to,
      severity: severityName(diagnostic.severity),
      message: diagnostic.message,
      source:
        typeof diagnostic.source === "string" && diagnostic.source.length > 0
          ? diagnostic.source
          : "LSP",
    };
  });
}

// ── phase B8.5 follow-up: workspace symbols, inlay hints, semantic tokens, code actions ────

/** The human label for one LSP symbol kind number. */
export function symbolKindName(kind: number): string {
  return SYMBOL_KINDS[kind] ?? "symbol";
}

/** One workspace-symbol row for the picker. */
export interface WorkspaceSymbolRow {
  name: string;
  containerName: string | null;
  path: string;
  line: number;
  column: number;
  kind: string;
  /** `name — container (kind)` or `name (kind)` for the accessible row label. */
  label: string;
}

/** The picker's row projection: 1-based line/column, server order preserved. */
export function workspaceSymbolRows(
  symbols: readonly LspWorkspaceSymbolView[],
): WorkspaceSymbolRow[] {
  return symbols.map((symbol) => {
    const kind = symbolKindName(symbol.kind);
    const container = symbol.container_name ?? null;
    return {
      name: symbol.name,
      containerName: container,
      path: symbol.path,
      line: symbol.line + 1,
      column: symbol.character + 1,
      kind,
      label:
        container === null ? `${symbol.name} (${kind})` : `${symbol.name} — ${container} (${kind})`,
    };
  });
}

/** One inlay hint for the editor decoration layer. */
export interface InlayHintRow {
  line: number;
  character: number;
  label: string;
  kind: string;
  tooltip: string | null;
  paddingLeft: boolean;
  paddingRight: boolean;
}

/** Project the engine's inlay-hint view (already UTF-16) for the CodeMirror layer. */
export function inlayHintRows(hints: readonly LspInlayHintView[]): InlayHintRow[] {
  return hints.map((hint) => ({
    line: hint.line,
    character: hint.character,
    label: hint.label,
    kind: hint.kind,
    tooltip: hint.tooltip ?? null,
    paddingLeft: hint.padding_left,
    paddingRight: hint.padding_right,
  }));
}

/** One semantic token for the editor highlighter. */
export interface SemanticTokenRow {
  line: number;
  character: number;
  length: number;
  tokenType: string;
  modifiers: readonly string[];
}

/** Project the engine's decoded tokens (stable token-type class names, sanitised). */
export function semanticTokenRows(tokens: readonly LspSemanticTokenView[]): SemanticTokenRow[] {
  return tokens.map((token) => ({
    line: token.line,
    character: token.character,
    length: token.length,
    tokenType: token.token_type,
    modifiers: token.modifiers,
  }));
}

/** One code action offered at the selection. */
export interface CodeActionEntry {
  index: number;
  title: string;
  kind: string | null;
  preferred: boolean;
}

/** The `codeAction` result's actions (defensive: the result is the server's `unknown`). */
export function codeActionEntries(result: unknown): CodeActionEntry[] {
  if (!Array.isArray(result)) {
    return [];
  }
  const entries: CodeActionEntry[] = [];
  result.forEach((entry, index) => {
    const record = asRecord(entry);
    const title = record?.title;
    if (typeof title !== "string") {
      return;
    }
    entries.push({
      index,
      title,
      kind: typeof record?.kind === "string" ? record.kind : null,
      preferred: record?.isPreferred === true,
    });
  });
  return entries;
}

/** A config row's editable JSON text (the `initializationOptions` passthrough). */
export function configServerJson(server: LspConfigServerView): string {
  return server.initialization_options === undefined
    ? ""
    : JSON.stringify(server.initialization_options, null, 2);
}

/** Parse the settings JSON editor's text; a malformed document is an error, never silently null. */
export function parseConfigJson(
  text: string,
): { ok: true; value: unknown } | { ok: false; error: string } {
  const trimmed = text.trim();
  if (trimmed.length === 0) {
    return { ok: true, value: null };
  }
  try {
    return { ok: true, value: JSON.parse(trimmed) as unknown };
  } catch (error) {
    return { ok: false, error: error instanceof Error ? error.message : String(error) };
  }
}

// ── schema revision 23: code lenses, signature help, pull diagnostics, config scopes ─────────

/** One code lens row for the CodeMirror decoration layer. */
export interface CodeLensRow {
  line: number;
  character: number;
  endLine: number;
  endCharacter: number;
  title: string;
  /** The command id, when the lens carries a command. */
  commandId: string | null;
  /** The command arguments, verbatim (the command's own schema). */
  arguments: unknown[];
  /** True when the engine classifies the command as a source mutation (confirm before running). */
  mutating: boolean;
  /** True when the server advertises the command (otherwise the lens is read-only text). */
  executable: boolean;
  /** Why the lens is read-only (`unresolved`, `client_command`, `resolve_failed`). */
  refused: string | null;
}

/** Project the engine's code lenses for the decoration layer. */
export function codeLensRows(lenses: readonly LspCodeLensView[]): CodeLensRow[] {
  return lenses.map((lens) => ({
    line: lens.line,
    character: lens.character,
    endLine: lens.end_line,
    endCharacter: lens.end_character,
    title: lens.title,
    commandId: lens.command?.id ?? null,
    arguments: lens.command?.arguments ?? [],
    mutating: lens.command?.mutating === true,
    executable: lens.command?.executable === true,
    refused: lens.refused ?? null,
  }));
}

/** One signature parameter (already a string label, ranges sliced by the engine's decoder). */
export interface SignatureParameterRow {
  label: string;
  documentation: string | null;
}

/** One call signature/overload. */
export interface SignatureOverloadRow {
  label: string;
  documentation: string | null;
  parameters: SignatureParameterRow[];
}

/** The signature-help popup model. */
export interface SignatureHelpView {
  signatures: SignatureOverloadRow[];
  activeSignature: number;
  activeParameter: number | null;
}

function markupText(value: unknown): string | null {
  if (typeof value === "string") {
    return value;
  }
  return typeof asRecord(value)?.value === "string" ? (asRecord(value)?.value as string) : null;
}

/**
 * Project a `textDocument/signatureHelp` result.
 *
 * The result is the server's own schema, so this is defensive: a shape we cannot render yields
 * `null` (no popup), never a half-rendered panel.
 */
export function signatureHelpView(result: unknown): SignatureHelpView | null {
  const record = asRecord(result);
  if (record === null || !Array.isArray(record.signatures)) {
    return null;
  }
  const signatures: SignatureOverloadRow[] = [];
  for (const entry of record.signatures) {
    const overload = asRecord(entry);
    if (overload === null || typeof overload.label !== "string") {
      continue;
    }
    const parameters: SignatureParameterRow[] = [];
    if (Array.isArray(overload.parameters)) {
      for (const parameter of overload.parameters) {
        const value = asRecord(parameter);
        const label = typeof value?.label === "string" ? value.label : null;
        if (label !== null) {
          parameters.push({ label, documentation: markupText(value?.documentation) });
        }
      }
    }
    signatures.push({
      label: overload.label,
      documentation: markupText(overload.documentation),
      parameters,
    });
  }
  if (signatures.length === 0) {
    return null;
  }
  const activeSignature =
    typeof record.activeSignature === "number" && record.activeSignature >= 0
      ? Math.min(record.activeSignature, signatures.length - 1)
      : 0;
  return {
    signatures,
    activeSignature,
    activeParameter:
      typeof record.activeParameter === "number" && record.activeParameter >= 0
        ? record.activeParameter
        : null,
  };
}

/** One pulled diagnostic row, converted to the same wire shape the push stream uses. */
export interface PullDiagnosticRows {
  supported: boolean;
  unchanged: boolean;
  documentVersion: number | null;
  resultId: string | null;
  diagnostics: WireDiagnostic[];
}

/**
 * Project a pull-diagnostics response. `supported:false` is the honest push fallback: the caller
 * keeps the `publishDiagnostics` state and renders no pull rows.
 */
export function pullDiagnosticRows(response: LspPullDiagnosticsResponse): PullDiagnosticRows {
  return {
    supported: response.supported,
    unchanged: response.unchanged,
    documentVersion: response.document_version ?? null,
    resultId: response.result_id ?? null,
    diagnostics: response.diagnostics.map((diagnostic) => ({
      range: diagnostic.range,
      ...(diagnostic.severity === undefined ? {} : { severity: diagnostic.severity }),
      ...(diagnostic.source === undefined ? {} : { source: diagnostic.source }),
      ...(diagnostic.code === undefined ? {} : { code: diagnostic.code }),
      message: diagnostic.message,
    })),
  };
}

/** A diagnostic identity for merging push and pull sets (the same problem is shown once). */
function diagnosticKey(diagnostic: WireDiagnostic): string {
  return [
    diagnostic.range.start.line,
    diagnostic.range.start.character,
    diagnostic.range.end.line,
    diagnostic.range.end.character,
    diagnostic.source ?? "",
    diagnostic.code ?? "",
    diagnostic.message,
  ].join("\u0000");
}

/**
 * Merge the push (`publishDiagnostics`) and pull (`textDocument/diagnostic`) views of one document.
 *
 * A pull-capable server is authoritative for its document, so pull rows come first; push rows that
 * are not the same problem are kept (some servers still publish auxiliary diagnostics). A stale set
 * on either side keeps the merged set stale (never rendered against newer text).
 */
export function mergeDiagnosticSets(
  push: DocumentDiagnostics | undefined,
  pull: DocumentDiagnostics | undefined,
  path: string,
): DocumentDiagnostics | undefined {
  if (push === undefined) {
    return pull;
  }
  if (pull === undefined) {
    return push;
  }
  const seen = new Set<string>();
  const diagnostics: WireDiagnostic[] = [];
  for (const diagnostic of [...pull.diagnostics, ...push.diagnostics]) {
    const key = diagnosticKey(diagnostic);
    if (seen.has(key)) {
      continue;
    }
    seen.add(key);
    diagnostics.push(diagnostic);
  }
  return {
    path,
    documentVersion: pull.documentVersion ?? push.documentVersion,
    diagnostics,
    truncated: pull.truncated || push.truncated,
    stale: pull.stale || push.stale,
  };
}

/** One LSP configuration layer. */
export type LspConfigScope = "user" | "workspace";

/** The human label for a config source row. */
export function configSourceLabel(source: string): string {
  switch (source) {
    case "workspace":
      return "workspace";
    case "user":
      return "user";
    default:
      return "registry";
  }
}

/** The workspace-scope file's one-line status (honest about a broken file). */
export function workspaceConfigStatus(
  layer: { path: string; present: boolean; error?: string | null } | undefined | null,
): string {
  if (layer === undefined || layer === null) {
    return "Workspace layer: unknown";
  }
  if (layer.error !== undefined && layer.error !== null) {
    return `Workspace layer: ${layer.path} is unreadable (${layer.error})`;
  }
  return layer.present
    ? `Workspace layer: ${layer.path}`
    : `Workspace layer: ${layer.path} (not written yet)`;
}

// ── schema revision 26: client-side lens commands and server signature triggers ─────────────

/**
 * A `Location`/`LocationLink` argument inside a client-side command's arguments.
 *
 * These commands are VS Code editor commands (not LSP server commands), so the engine returns the
 * lens read-only with `refused:"client_command"`. The editor knows a closed set of them and maps
 * them to in-app navigation; anything outside that set stays the honest typed refusal.
 */
function clientLocation(value: unknown): LocationEntry | null {
  const record = asRecord(value);
  if (record === null) {
    return null;
  }
  const uri = record.uri ?? record.targetUri;
  const range = asRecord(record.range ?? record.targetSelectionRange ?? record.targetRange);
  const start = asRecord(range?.start);
  if (typeof uri !== "string" || start === null) {
    return null;
  }
  if (typeof start.line !== "number" || typeof start.character !== "number") {
    return null;
  }
  const path = uri.startsWith("file://") ? decodeURIComponent(uri.replace(/^file:\/\//, "")) : uri;
  return { path, line: start.line + 1, column: start.character + 1 };
}

/** The known editor commands the app can navigate for (the rest remain typed refusals). */
const KNOWN_CLIENT_LENS_COMMANDS: ReadonlyArray<(id: string) => boolean> = [
  (id) =>
    id === "showReferences" ||
    id === "editor.action.showReferences" ||
    id.endsWith(".showReferences"),
  (id) =>
    id === "goToLocations" ||
    id === "editor.action.goToLocations" ||
    id === "editor.action.peekLocations" ||
    id.endsWith(".goToLocations"),
  (id) =>
    id === "goToLocation" || id === "editor.action.goToLocation" || id.endsWith(".goToLocation"),
];

/** One mapped client-side lens command: the locations it names, in order. */
export interface ClientLensCommand {
  /** The command id the lens carried. */
  commandId: string;
  /** The navigable locations (empty when the arguments named none this app can understand). */
  locations: LocationEntry[];
}

/**
 * Map a client-side code-lens command to in-app navigation.
 *
 * `null` means "not a command this app knows": the caller keeps the engine's typed refusal. A known
 * command with unparseable arguments returns an empty location list, which the UI reports as the
 * command's own limitation rather than pretending it navigated.
 */
export function clientLensCommand(row: CodeLensRow): ClientLensCommand | null {
  const commandId = row.commandId;
  if (commandId === null || row.executable) {
    return null;
  }
  if (!KNOWN_CLIENT_LENS_COMMANDS.some((matches) => matches(commandId))) {
    return null;
  }
  const locations = row.arguments
    .flatMap((argument) => {
      if (Array.isArray(argument)) {
        return argument
          .map(clientLocation)
          .filter((entry): entry is LocationEntry => entry !== null);
      }
      return [];
    })
    .slice(0, 100);
  if (locations.length > 0) {
    return { commandId, locations };
  }
  // `[uri, position]` (goToLocation / a references command with no location list): the position
  // is 0-based and the URI is the target file.
  const uri = row.arguments.find(
    (argument): argument is string => typeof argument === "string" && argument.includes("://"),
  );
  const position = row.arguments
    .map(asRecord)
    .find(
      (record) =>
        record !== null &&
        typeof record.line === "number" &&
        typeof record.character === "number" &&
        record.uri === undefined,
    );
  if (
    uri !== undefined &&
    position !== null &&
    position !== undefined &&
    typeof position.line === "number" &&
    typeof position.character === "number"
  ) {
    const path = uri.startsWith("file://")
      ? decodeURIComponent(uri.replace(/^file:\/\//, ""))
      : uri;
    return {
      commandId,
      locations: [{ path, line: position.line + 1, column: position.character + 1 }],
    };
  }
  return { commandId, locations: [] };
}

/** The client's fallback signature triggers (the server's own list replaces them when present). */
export const DEFAULT_SIGNATURE_TRIGGERS: readonly string[] = ["(", ","];

// ── real code-lens round: runnable preview and engine job result ─────────────────────────────

/** A bounded, display-only preview of a `rust-analyzer.runSingle` cargo runnable. */
export interface RunnablePreview {
  /** The server's display label (already trimmed to one line). */
  label: string;
  /** The argv the engine will submit (never a shell string). */
  argv: string[];
  /** The server-chosen working directory, when it named one. */
  cwd: string | null;
}

/** The most argv entries a preview shows (the engine plans at most 64; this is display only). */
const RUNNABLE_PREVIEW_MAX_ARGV = 40;
/** The longest single argument a preview shows. */
const RUNNABLE_PREVIEW_MAX_ARG = 256;

function displayArgument(value: unknown): string | null {
  if (typeof value !== "string" || value.length === 0 || value.length > RUNNABLE_PREVIEW_MAX_ARG) {
    return null;
  }
  // A control character would break the one-line dialog; render it as a space rather than guess.
  // (Built per character rather than with a regex literal so the lint policy has no control chars
  // to flag in a pattern.)
  let safe = "";
  for (const character of value) {
    const code = character.codePointAt(0) ?? 0;
    safe += code < 0x20 || code === 0x7f ? " " : character;
  }
  return safe;
}

/**
 * Build the argv preview for a known safe code-lens runnable.
 *
 * This is display-only: the engine re-derives the plan from the same argument with its own
 * allow-lists before anything runs, so a client-side parse can only ever *show* a command, never
 * execute one. `null` means "not a cargo runnable this dialog can preview" — the dialog then shows
 * the generic confirmation text.
 */
export function runnablePreview(row: CodeLensRow): RunnablePreview | null {
  if (row.commandId !== "rust-analyzer.runSingle") {
    return null;
  }
  const runnable = asRecord(row.arguments[0]);
  if (runnable === null || runnable.kind !== "cargo") {
    return null;
  }
  const args = asRecord(runnable.args);
  if (args === null || !Array.isArray(args.cargoArgs) || args.cargoArgs.length === 0) {
    return null;
  }
  const cargoArgs = args.cargoArgs.map(displayArgument);
  if (cargoArgs.some((argument) => argument === null)) {
    return null;
  }
  const executableArgs = Array.isArray(args.executableArgs)
    ? args.executableArgs.map(displayArgument)
    : [];
  if (executableArgs.some((argument) => argument === null)) {
    return null;
  }
  const argv = [
    "cargo",
    ...(cargoArgs as string[]),
    ...(executableArgs.length === 0 ? [] : ["--", ...(executableArgs as string[])]),
  ];
  if (argv.length > RUNNABLE_PREVIEW_MAX_ARGV) {
    return null;
  }
  const label =
    typeof runnable.label === "string" && runnable.label.trim().length > 0
      ? runnable.label.trim().slice(0, 256)
      : argv.join(" ");
  const cwd =
    typeof args.cwd === "string"
      ? args.cwd
      : typeof args.workspaceRoot === "string"
        ? args.workspaceRoot
        : null;
  return { label, argv, cwd };
}

/**
 * The durable job id a known-runnable `execute_command` response carries in the engine's opaque
 * `result` value (`{"codedon": {"kind": "job", "job": {...}}}`). `null` for any other result.
 */
export function runnableJobId(result: unknown): string | null {
  const codedon = asRecord(asRecord(result)?.codedon);
  if (codedon === null || codedon.kind !== "job") {
    return null;
  }
  const job = asRecord(codedon.job);
  return typeof job?.id === "string" && job.id.length > 0 ? job.id : null;
}

/** The planned argv the engine echoes for a known-runnable result, when it carried one. */
export function runnableResultArgv(result: unknown): string[] | null {
  const codedon = asRecord(asRecord(result)?.codedon);
  if (codedon === null || !Array.isArray(codedon.argv)) {
    return null;
  }
  const argv = codedon.argv.filter((argument): argument is string => typeof argument === "string");
  return argv.length === codedon.argv.length ? argv : null;
}

// ── code-lens debug/update round: debug preview, update-test detection and session result ────

/** The client-side rust-analyzer debug command (its lens title is `⚙ Debug`). */
export const DEBUG_LENS_COMMAND = "rust-analyzer.debugSingle";

/** The environment variables rust-analyzer puts on an "Update Tests" lens. */
export const UPDATE_TEST_ENV_NAMES: readonly string[] = [
  "UPDATE_EXPECT",
  "INSTA_UPDATE",
  "SNAPSHOTS",
];

/** The bounded, display-only preview of a `rust-analyzer.debugSingle` cargo runnable. */
export interface DebugLensPreview {
  /** The runnable label (the DAP configuration name). */
  label: string;
  /** The bounded build argv the engine will run before launching the debugger. */
  buildArgv: string[];
  /** The arguments the built test binary/bin will receive. */
  executableArgs: string[];
  /** The server-chosen working directory, when it named one. */
  cwd: string | null;
}

/** The bounded, display-only preview of an "Update Tests" lens (a `runSingle` runnable). */
export interface UpdateTestPreview {
  /** The runnable label (already carries rust-analyzer's `+ ↺ Update Tests (…)` suffix). */
  label: string;
  /** The cargo argv the engine will submit as the update job. */
  argv: string[];
  /** The update environment variable names the runnable carries (never a value the UI trusts). */
  environment: string[];
  /** The server-chosen working directory, when it named one. */
  cwd: string | null;
}

/** The action a code lens performs, after the engine's own classification. */
export type CodeLensAction = "run" | "debug" | "update-test" | "command" | "navigate" | "read-only";

function cargoRunnable(argument: unknown): {
  label: string;
  cargoArgs: string[];
  executableArgs: string[];
  cwd: string | null;
  environment: Record<string, unknown>;
} | null {
  const runnable = asRecord(argument);
  if (runnable === null || runnable.kind !== "cargo") {
    return null;
  }
  const args = asRecord(runnable.args);
  if (args === null || !Array.isArray(args.cargoArgs) || args.cargoArgs.length === 0) {
    return null;
  }
  const cargoArgs = args.cargoArgs.map(displayArgument);
  if (cargoArgs.some((argument) => argument === null)) {
    return null;
  }
  const executableArgs = Array.isArray(args.executableArgs)
    ? args.executableArgs.map(displayArgument)
    : [];
  if (executableArgs.some((argument) => argument === null)) {
    return null;
  }
  const label =
    typeof runnable.label === "string" && runnable.label.trim().length > 0
      ? runnable.label.trim().slice(0, 256)
      : (cargoArgs as string[]).join(" ");
  const cwd =
    typeof args.cwd === "string"
      ? args.cwd
      : typeof args.workspaceRoot === "string"
        ? args.workspaceRoot
        : null;
  const environment = asRecord(args.environment) ?? {};
  return {
    label,
    cargoArgs: cargoArgs as string[],
    executableArgs: executableArgs as string[],
    cwd,
    environment,
  };
}

/** True when a runnable carries one of rust-analyzer's update-test variables. */
export function runnableUpdateTest(row: CodeLensRow): boolean {
  const parts = cargoRunnable(row.arguments[0]);
  if (parts === null) {
    return false;
  }
  return Object.keys(parts.environment).some((name) => UPDATE_TEST_ENV_NAMES.includes(name));
}

/**
 * The `⚙ Debug` lens preview: the bounded cargo **build** the engine runs before starting the DAP
 * session (rust-analyzer's VS Code extension builds `run` → `build`, adds `--no-run` to a test/bench
 * build, and asks cargo for JSON artifacts). This is display-only; the engine re-derives and bounds
 * the same plan, then resolves the one compiled executable from the build's JSON stream.
 */
export function debugLensPreview(row: CodeLensRow): DebugLensPreview | null {
  if (row.commandId !== DEBUG_LENS_COMMAND) {
    return null;
  }
  const parts = cargoRunnable(row.arguments[0]);
  if (parts === null) {
    return null;
  }
  const subcommand = parts.cargoArgs[0];
  let buildSubcommand: string;
  let wantsTest: boolean;
  if (subcommand === "test" || subcommand === "bench") {
    buildSubcommand = subcommand;
    wantsTest = true;
  } else if (subcommand === "run") {
    buildSubcommand = "build";
    wantsTest = false;
  } else {
    return null;
  }
  const buildArgv = ["cargo", buildSubcommand, ...parts.cargoArgs.slice(1)];
  if (wantsTest && !buildArgv.includes("--no-run")) {
    buildArgv.push("--no-run");
  }
  buildArgv.push("--message-format=json");
  if (parts.executableArgs.length > 0) {
    buildArgv.push("--", ...parts.executableArgs);
  }
  if (buildArgv.length > RUNNABLE_PREVIEW_MAX_ARGV) {
    return null;
  }
  return {
    label: parts.label,
    buildArgv,
    executableArgs: parts.executableArgs,
    cwd: parts.cwd,
  };
}

/**
 * The "Update Tests" preview. rust-analyzer emits it as a `runSingle` lens whose runnable label ends
 * in `+ ↺ Update Tests (…)` and whose environment carries `UPDATE_EXPECT` / `INSTA_UPDATE` /
 * `SNAPSHOTS`; that environment is the only machine-readable marker (the command id is shared with a
 * plain run), so the UI requires it before showing the snapshot-update tone.
 */
export function updateTestLensPreview(row: CodeLensRow): UpdateTestPreview | null {
  if (row.commandId !== "rust-analyzer.runSingle") {
    return null;
  }
  const parts = cargoRunnable(row.arguments[0]);
  if (parts === null) {
    return null;
  }
  const environment = Object.keys(parts.environment).filter((name) =>
    UPDATE_TEST_ENV_NAMES.includes(name),
  );
  if (environment.length === 0) {
    return null;
  }
  const argv = [
    "cargo",
    ...parts.cargoArgs,
    ...(parts.executableArgs.length === 0 ? [] : ["--", ...parts.executableArgs]),
  ];
  if (argv.length > RUNNABLE_PREVIEW_MAX_ARGV) {
    return null;
  }
  return { label: parts.label, argv, environment, cwd: parts.cwd };
}

/** The action class of one code lens (the widget's tooltip and the editor's dialog use it). */
export function codeLensAction(row: CodeLensRow): CodeLensAction {
  if (row.executable) {
    if (row.commandId === DEBUG_LENS_COMMAND) {
      return debugLensPreview(row) === null ? "command" : "debug";
    }
    if (row.commandId === "rust-analyzer.runSingle") {
      return updateTestLensPreview(row) === null ? "run" : "update-test";
    }
    return "command";
  }
  return clientLensCommand(row) === null ? "read-only" : "navigate";
}

/** The DAP session a debug-lens `execute_command` result started (`null` for any other result). */
export interface DebugLensResult {
  /** The DAP session id (`dap_…`). */
  sessionId: string;
  /** The registry adapter id that is debugging the program (`codelldb`, `lldb-dap`). */
  adapter: string;
  /** The compiled program the adapter launched, when the engine echoed it. */
  program: string | null;
  /** The session state at creation. */
  state: string | null;
}

/**
 * The engine's outcome for one started Debug-lens job (`GET /v1/lsp/code_lens/debug/{id}`).
 *
 * `pending` covers the queued/running build and the short resolve window; `started` carries the
 * real DAP session; `refused`/`failed` carry the engine's typed token; `cancelled`/`interrupted`
 * mean no session was started. The job's own phase is polled separately from `GET /v1/jobs/{id}`.
 */
export type DebugLensJobState =
  "pending" | "started" | "refused" | "failed" | "cancelled" | "interrupted";

/** The typed outcome of one started Debug-lens job. */
export interface DebugLensOutcome {
  /** The engine's mapped state. */
  state: DebugLensJobState;
  /** The started DAP session id, when `state` is `started`. */
  sessionId: string | null;
  /** The DAP adapter of the started session. */
  adapter: string | null;
  /** The compiled program the adapter launched. */
  program: string | null;
  /** The DAP session state at creation (`initializing`, …). */
  sessionState: string | null;
  /** The typed refusal token (`debug_target_unresolved`, `dap_adapter_not_found`, …). */
  refusal: string | null;
  /** The engine's sentence for a refusal/failure. */
  message: string | null;
}

/** Every state the engine can report for a started Debug-lens job. */
const DEBUG_LENS_JOB_STATES: readonly string[] = [
  "pending",
  "started",
  "refused",
  "failed",
  "cancelled",
  "interrupted",
];

/** Parse the engine's `LspDebugLensStatusResponse` (`null` when the shape is unusable). */
export function debugLensOutcome(status: unknown): DebugLensOutcome | null {
  const outcome = asRecord(asRecord(status)?.outcome);
  if (outcome === null || typeof outcome.state !== "string") {
    return null;
  }
  if (!DEBUG_LENS_JOB_STATES.includes(outcome.state)) {
    return null;
  }
  const session = asRecord(outcome.session);
  return {
    state: outcome.state as DebugLensJobState,
    sessionId: typeof session?.id === "string" && session.id.length > 0 ? session.id : null,
    adapter: typeof session?.adapter === "string" ? session.adapter : null,
    program: typeof session?.program === "string" ? session.program : null,
    sessionState: typeof session?.state === "string" ? session.state : null,
    refusal: typeof outcome.refusal === "string" ? outcome.refusal : null,
    message: typeof outcome.message === "string" ? outcome.message : null,
  };
}

/** True when the engine's outcome can no longer change (the poll may stop). */
export function debugLensOutcomeSettled(outcome: DebugLensOutcome): boolean {
  return outcome.state !== "pending";
}

/** Parse the engine's opaque `{"codedon":{"kind":"debug",…}}` result. */
export function debugLensResult(result: unknown): DebugLensResult | null {
  const codedon = asRecord(asRecord(result)?.codedon);
  if (codedon === null || codedon.kind !== "debug") {
    return null;
  }
  const session = asRecord(codedon.session);
  const sessionId = typeof session?.id === "string" ? session.id : null;
  if (sessionId === null || sessionId.length === 0) {
    return null;
  }
  const launch = asRecord(codedon.launch);
  return {
    sessionId,
    adapter: typeof codedon.adapter === "string" ? codedon.adapter : "",
    program: typeof launch?.program === "string" ? launch.program : null,
    state: typeof session?.state === "string" ? session.state : null,
  };
}

/** True when a known-runnable result was the separately confirmed snapshot-update job. */
export function runnableIsUpdateTest(result: unknown): boolean {
  const codedon = asRecord(asRecord(result)?.codedon);
  return codedon !== null && codedon.kind === "job" && codedon.update_test === true;
}

/** Parse the engine's `signatureTriggers` capability probe; `null` when it is unusable/unsupported. */
export function signatureTriggersFrom(result: unknown): string[] | null {
  const record = asRecord(result);
  if (record === null || !Array.isArray(record.triggerCharacters)) {
    return null;
  }
  const triggers = record.triggerCharacters.filter(
    (trigger): trigger is string => typeof trigger === "string" && trigger.length > 0,
  );
  return triggers.length === 0 ? null : triggers;
}

/**
 * The triggers the signature popup listens for: the server's own characters when it declared any,
 * the client's `(`/`,` fallback otherwise.
 */
export function effectiveSignatureTriggers(serverTriggers: readonly string[] | null): string[] {
  return serverTriggers !== null && serverTriggers.length > 0
    ? [...serverTriggers]
    : [...DEFAULT_SIGNATURE_TRIGGERS];
}
