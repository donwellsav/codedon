/**
 * The Debug panel's view models (phase B4): pure functions over the `/v1/dap/*` wire types.
 *
 * Rules carried from the research record (§7.5):
 *
 * - **No local state merging**: the engine's session view and the `dap.*` events are truth; these
 *   helpers only *project* them (label, tone, enabled verb, flag).
 * - **The stop generation is a fence**: a variable page from an older generation is stale and must
 *   be re-fetched, not merged.
 * - **An adapter error is an inline row**, never a global banner unless the session failed.
 * - **ANSI is stripped defensively**: the client advertises `supportsANSIStyling:false`, but
 *   adapters still colour output.
 */
import type { DapAdapterInfo } from "../api/generated/DapAdapterInfo";
import type { DapBreakpointInput } from "../api/generated/DapBreakpointInput";
import type { DapBreakpointView } from "../api/generated/DapBreakpointView";
import type { DapCompoundConfigResultView } from "../api/generated/DapCompoundConfigResultView";
import type { DapCompoundStartResponse } from "../api/generated/DapCompoundStartResponse";
import type { DapConfigResponse } from "../api/generated/DapConfigResponse";
import type { DapExceptionFilterOption } from "../api/generated/DapExceptionFilterOption";
import type { DapFrameView } from "../api/generated/DapFrameView";
import type { DapInlineValueView } from "../api/generated/DapInlineValueView";
import type { DapProcessView } from "../api/generated/DapProcessView";
import type { DapScopeView } from "../api/generated/DapScopeView";
import type { DapSessionView } from "../api/generated/DapSessionView";
import type { DapVariableView } from "../api/generated/DapVariableView";
import type { DapVariablesResponse } from "../api/generated/DapVariablesResponse";

/** A session state with its human label and tone (`ok|warn|fail|idle`). */
export interface StatePresentation {
  label: string;
  tone: "ok" | "warn" | "fail" | "idle";
}

/** The session state's label and tone. Unknown states are shown honestly, never as "running". */
export function sessionState(state: string): StatePresentation {
  switch (state) {
    case "created":
    case "initializing":
      return { label: "Starting", tone: "warn" };
    case "configuring":
      return { label: "Configuring", tone: "warn" };
    case "configured":
    case "running":
      return { label: "Running", tone: "ok" };
    case "stopped":
      return { label: "Paused", tone: "warn" };
    case "terminated":
      return { label: "Terminated", tone: "idle" };
    case "disconnected":
      return { label: "Disconnected", tone: "idle" };
    case "failed":
      return { label: "Failed", tone: "fail" };
    default:
      return { label: state, tone: "idle" };
  }
}

/** A debug verb the toolbar can offer. */
export type DapVerb =
  | "start"
  | "continue"
  | "pause"
  | "stepOver"
  | "stepIn"
  | "stepOut"
  | "restart"
  | "stop"
  | "evaluate";

/**
 * Whether a verb is available in this session state.
 *
 * Optional requests are only offered when the adapter advertised the capability — an unadvertised
 * affordance is disabled with the reason, not a failed round-trip.
 */
export function verbEnabled(session: DapSessionView | null, verb: DapVerb): boolean {
  if (session === null) {
    return verb === "start";
  }
  const paused = session.state === "stopped";
  const running = session.state === "running" || session.state === "configured";
  switch (verb) {
    case "start":
      return false;
    case "continue":
    case "stepOver":
    case "stepIn":
    case "stepOut":
      return paused;
    case "pause":
      return running;
    case "restart":
      return (
        session.capabilities.restart &&
        !["terminated", "disconnected", "failed"].includes(session.state)
      );
    case "stop":
      return !["terminated", "disconnected", "failed"].includes(session.state);
    case "evaluate":
      return paused;
    default:
      return false;
  }
}

/** Why a disabled verb is disabled (a sentence the toolbar can show as a title). */
export function verbReason(session: DapSessionView | null, verb: DapVerb): string | null {
  if (verbEnabled(session, verb)) {
    return null;
  }
  if (session === null) {
    return "Start a debug session first";
  }
  switch (verb) {
    case "continue":
    case "stepOver":
    case "stepIn":
    case "stepOut":
    case "evaluate":
      return "Available while the session is paused";
    case "pause":
      return "Available while the session is running";
    case "restart":
      return session.capabilities.restart
        ? "The session has already ended"
        : "The adapter does not support restart";
    case "stop":
      return "The session has already ended";
    default:
      return null;
  }
}

/** The stopped-line summary (`reason · adapter description`), the adapter's words second. */
export function stopSummary(session: DapSessionView): string | null {
  const stop = session.last_stop;
  if (stop === null || stop === undefined) {
    return null;
  }
  const thread =
    stop.thread === null || stop.thread === undefined ? "" : ` · thread ${stop.thread}`;
  const description =
    stop.description === null || stop.description === undefined ? "" : ` · ${stop.description}`;
  return `${stop.reason}${description}${thread}`;
}

/** A frame's display line (`name · file:line`); an outside-workspace frame shows the absolute path. */
export function frameLabel(frame: DapFrameView): string {
  const source = frame.path ?? frame.absolute_path ?? "(no source)";
  return `${frame.name} · ${source}:${frame.line}`;
}

/** One breakpoint row's label and tone for the table and the gutter. */
export function breakpointState(breakpoint: DapBreakpointView): {
  tone: "verified" | "unverified" | "disabled" | "stale";
  label: string;
} {
  const logPoint =
    breakpoint.log_message !== null && breakpoint.log_message !== undefined ? "Log point · " : "";
  if (!breakpoint.enabled) {
    return { tone: "disabled", label: `${logPoint}Disabled` };
  }
  if (breakpoint.stale === true) {
    return { tone: "stale", label: `${logPoint}Stale (the file changed)` };
  }
  if (breakpoint.verified) {
    const relocated =
      breakpoint.verified_line !== null &&
      breakpoint.verified_line !== undefined &&
      breakpoint.verified_line !== breakpoint.line;
    return {
      tone: "verified",
      label: relocated
        ? `${logPoint}Verified at line ${breakpoint.verified_line}`
        : `${logPoint}Verified`,
    };
  }
  return {
    tone: "unverified",
    label:
      breakpoint.message ?? `${logPoint}Not verified by the adapter (the breakpoint is still set)`,
  };
}

/** Group breakpoints by file, article order preserved. */
export function breakpointsByFile(
  breakpoints: DapBreakpointView[],
): Array<{ path: string; rows: DapBreakpointView[] }> {
  const byPath = new Map<string, DapBreakpointView[]>();
  for (const breakpoint of breakpoints) {
    const rows = byPath.get(breakpoint.path) ?? [];
    rows.push(breakpoint);
    byPath.set(breakpoint.path, rows);
  }
  return [...byPath.entries()].map(([path, rows]) => ({
    path,
    rows: [...rows].sort((left, right) => left.line - right.line),
  }));
}

/** A variable row in the flattened tree. */
export interface VariableRow {
  /** Stable key: `${reference}:${name}` (a leaf's name is unique inside its container). */
  key: string;
  name: string;
  value: string;
  type: string | null;
  depth: number;
  /** The variable's own expansion reference (0 for a leaf). */
  reference: number;
  /** The container this row was read from (`setVariable` writes into it). */
  container: number;
  expandable: boolean;
  truncated: boolean;
  generation: number;
}

/**
 * Merge a fetched page into a container's existing page list, enforcing the generation fence.
 *
 * A page from an older generation replaces the container (the old rows are stale); a page from the
 * current generation after `start = 0` replaces it too, a later page appends.
 */
export function mergeVariablePage(
  existing: DapVariablesResponse | undefined,
  page: DapVariablesResponse,
): DapVariablesResponse {
  if (existing === undefined || page.start === 0 || existing.generation !== page.generation) {
    return page;
  }
  const seen = new Set(existing.variables.map((variable) => variable.name));
  const appended = page.variables.filter((variable) => !seen.has(variable.name));
  return {
    ...page,
    start: existing.start,
    variables: [...existing.variables, ...appended],
  };
}

/** The next page request for a container (`start` after the fetched children, 100 per page). */
export function nextVariablePage(
  variablesReference: number,
  fetched: number,
  generation: number,
): { reference: number; start: number; count: number; generation: number } {
  return { reference: variablesReference, start: fetched, count: 100, generation };
}

/**
 * Flatten the expanded scope/variable tree into rows.
 *
 * `pages` is keyed by `variablesReference`; the tree only renders containers whose parents are
 * expanded, so expansion state (not a recursive fetch) decides the depth.
 */
export function flattenVariables(
  scopes: DapScopeView[],
  pages: Map<number, DapVariablesResponse>,
  expanded: ReadonlySet<number>,
  generation: number,
  depth = 0,
): VariableRow[] {
  const rows: VariableRow[] = [];
  const pageFor = (reference: number): DapVariableView[] => {
    const page = pages.get(reference);
    if (page === undefined || page.generation !== generation) {
      return [];
    }
    return page.variables;
  };
  const visit = (variables: DapVariableView[], currentDepth: number, container: number): void => {
    for (const variable of variables) {
      const expandable = variable.variables_reference !== 0;
      rows.push({
        key: `${variable.variables_reference}:${currentDepth}:${variable.name}`,
        name: variable.name,
        value: variable.value,
        type: variable.type ?? null,
        depth: currentDepth,
        reference: variable.variables_reference,
        container,
        expandable,
        truncated: variable.truncated,
        generation,
      });
      if (expandable && expanded.has(variable.variables_reference)) {
        visit(
          pageFor(variable.variables_reference),
          currentDepth + 1,
          variable.variables_reference,
        );
      }
    }
  };
  if (depth === 0) {
    for (const scope of scopes) {
      const expandable = scope.variables_reference !== 0;
      rows.push({
        key: `scope:${scope.name}`,
        name: scope.name,
        value: `${scope.named_variables ?? "?"} ${scope.named_variables === 1 ? "child" : "children"}`,
        type: "scope",
        depth: 0,
        reference: scope.variables_reference,
        container: scope.variables_reference,
        expandable,
        truncated: false,
        generation,
      });
      if (expandable && expanded.has(scope.variables_reference)) {
        visit(pageFor(scope.variables_reference), 1, scope.variables_reference);
      }
    }
    return rows;
  }
  visit(pageFor(0), depth, 0);
  return rows;
}

/** One console transcript entry. */
export interface ConsoleEntry {
  id: string;
  kind: "output" | "expression" | "error" | "notice";
  category: string | null;
  text: string;
  /** The expression, for an `expression` entry. */
  expression?: string;
  /** The adapter's type, for an `expression` entry. */
  type?: string | null;
}

/** The console's ANSI stripper (mirror of the engine's defensive scanner, for output that slipped). */
export function stripAnsi(text: string): string {
  let out = "";
  let index = 0;
  while (index < text.length) {
    const code = text.charCodeAt(index);
    if (code === 0x1b) {
      index += 1;
      if (index >= text.length) {
        break;
      }
      const next = text[index];
      if (next === "[") {
        index += 1;
        while (index < text.length) {
          const final = text.charCodeAt(index);
          index += 1;
          if (final >= 0x40 && final <= 0x7e) {
            break;
          }
        }
      } else if (next === "]") {
        index += 1;
        while (index < text.length) {
          const character = text[index];
          if (character === "\u0007") {
            index += 1;
            break;
          }
          if (character === "\u001b" && text[index + 1] === "\\") {
            index += 2;
            break;
          }
          index += 1;
        }
      } else {
        index += 1;
      }
      continue;
    }
    if (code < 0x20 && code !== 0x0a && code !== 0x0d && code !== 0x09) {
      index += 1;
      continue;
    }
    out += text[index];
    index += 1;
  }
  return out;
}

/** Append an output line to the bounded console transcript (4,000 lines, newest last). */
export function appendOutput(
  entries: ConsoleEntry[],
  event: { id: string; category: string; text: string; line: number | null; column: number | null },
): ConsoleEntry[] {
  const rows = stripAnsi(event.text)
    .split("\n")
    .filter((line) => line.length > 0)
    .map((line, index) => ({
      id: `${event.id}:${index}`,
      kind: "output" as const,
      category: event.category,
      text: line,
    }));
  if (rows.length === 0) {
    return entries;
  }
  const next = [...entries, ...rows];
  return next.length > 4000 ? next.slice(next.length - 4000) : next;
}

/** Append a REPL/watch evaluation to the transcript. */
export function appendEvaluation(
  entries: ConsoleEntry[],
  id: string,
  expression: string,
  response: { success: boolean; result: string; type?: string | null },
): ConsoleEntry[] {
  const entry: ConsoleEntry = {
    id,
    kind: response.success ? "expression" : "error",
    category: null,
    text: stripAnsi(response.result),
    expression,
    type: response.type ?? null,
  };
  return [...entries, entry];
}

/** REPL history: append once, cycle with Up/Down, never grow past 200 entries. */
export function pushHistory(history: string[], expression: string): string[] {
  const trimmed = expression.trim();
  if (trimmed.length === 0) {
    return history;
  }
  const next = [...history, trimmed];
  return next.length > 200 ? next.slice(next.length - 200) : next;
}

/** The history entry `offset` steps back from the newest (clamped). */
export function historyEntry(history: string[], offset: number): string {
  if (history.length === 0) {
    return "";
  }
  const index = Math.min(Math.max(offset, 0), history.length - 1);
  return history[history.length - 1 - index] ?? "";
}

/**
 * The adapter picker's label and, when unavailable, the install hint with the searched paths — the
 * old product's "adapter missing" state, kept.
 */
export function adapterOption(adapter: DapAdapterInfo): {
  label: string;
  available: boolean;
  hint: string | null;
} {
  if (adapter.available) {
    return {
      label: `${adapter.label}${adapter.version === null || adapter.version === undefined ? "" : ` (${adapter.version})`}`,
      available: true,
      hint: null,
    };
  }
  return {
    label: `${adapter.label} — not installed`,
    available: false,
    hint: `${adapter.install_hint}${adapter.reason === null || adapter.reason === undefined ? "" : ` · searched: ${adapter.reason}`}`,
  };
}

/** The capability summary the panel footer shows (why an affordance is missing). */
export function unsupportedNotes(session: DapSessionView): string[] {
  const notes: string[] = [];
  if (!session.capabilities.variable_paging) {
    notes.push("The adapter does not page variables; containers are read in one response.");
  }
  if (!session.capabilities.restart) {
    notes.push("The adapter does not support restart.");
  }
  if (!session.capabilities.terminate) {
    notes.push("The adapter does not advertise terminate; stop closes the connection.");
  }
  return notes;
}

// ── phase B4b: variable writes, exception filters, function breakpoints, launch import ───────

/** Whether the variable view can edit a value: a paused session whose adapter advertises it. */
export function canSetVariable(session: DapSessionView | null): boolean {
  return session !== null && session.state === "stopped" && session.capabilities.set_variable;
}

/** Why the variable edit is unavailable (a sentence for the disabled control's title). */
export function setVariableReason(session: DapSessionView | null): string | null {
  if (canSetVariable(session)) {
    return null;
  }
  if (session === null) {
    return "Start a debug session first";
  }
  return "The adapter does not support setVariable";
}

/** One advertised exception filter, parsed from the capability's `id:label` pair. */
export interface ExceptionFilterRow {
  id: string;
  label: string;
  enabled: boolean;
}

/**
 * Project the session's advertised filters and the client's enabled set into checkbox rows.
 * The capability list is `id:label` (the wire form the engine builds); an id without a label shows
 * the id itself rather than fabricating a name.
 */
export function exceptionFilterRows(
  session: DapSessionView | null,
  enabled: ReadonlySet<string>,
): ExceptionFilterRow[] {
  const rows: ExceptionFilterRow[] = [];
  for (const pair of session?.capabilities.exception_filters ?? []) {
    const separator = pair.indexOf(":");
    const id = separator === -1 ? pair : pair.slice(0, separator);
    const label = separator === -1 ? pair : pair.slice(separator + 1);
    if (id.length === 0) {
      continue;
    }
    rows.push({ id, label: label.length === 0 ? id : label, enabled: enabled.has(id) });
  }
  return rows;
}

/** The enabled filter ids before any session exists: the persisted list is the next-session truth. */
export function persistedFilters(filters: string[]): Set<string> {
  return new Set(filters);
}

/** One function breakpoint row's label and tone (mirrors `breakpointState` for source points). */
export function functionBreakpointState(breakpoint: {
  verified: boolean;
  message?: string | null;
}): { tone: "verified" | "unverified"; label: string } {
  if (breakpoint.verified) {
    return { tone: "verified", label: "Verified" };
  }
  return {
    tone: "unverified",
    label: breakpoint.message ?? "Not verified by the adapter (the breakpoint is still set)",
  };
}

/** The wire input for a function breakpoint, dropping empty conditions. */
export function functionBreakpointInput(row: {
  name: string;
  condition?: string | null;
  hit_condition?: string | null;
}): { name: string; condition?: string; hit_condition?: string } {
  return {
    name: row.name.trim(),
    ...(row.condition === null || row.condition === undefined || row.condition.trim() === ""
      ? {}
      : { condition: row.condition }),
    ...(row.hit_condition === null ||
    row.hit_condition === undefined ||
    row.hit_condition.trim() === ""
      ? {}
      : { hit_condition: row.hit_condition }),
  };
}

/** The launch.json import report's one-line summary (counts are the engine's). */
export function importSummary(report: {
  sources: Array<{ present: boolean; configs: number }>;
  imported: unknown[];
  compounds?: unknown[];
  skipped: unknown[];
}): string {
  const present = report.sources.filter((source) => source.present).length;
  const files = present === 1 ? "file" : "files";
  const imported = report.imported.length;
  const compounds = report.compounds?.length ?? 0;
  const skipped = report.skipped.length;
  return `Read ${present} launch.json ${files}: imported ${imported} configuration${
    imported === 1 ? "" : "s"
  } and ${compounds} compound${compounds === 1 ? "" : "s"}${
    skipped === 0 ? "" : `, skipped ${skipped}`
  }.`;
}

/** Why a launch.json source produced nothing, for the report list. */
export function importSourceLine(source: {
  path: string;
  present: boolean;
  configs: number;
  compounds?: number;
  detail?: string | null;
}): string {
  if (!source.present) {
    return `${source.path}: not found (nothing to import)`;
  }
  const detail = source.detail === null || source.detail === undefined ? "" : ` — ${source.detail}`;
  const compounds = source.compounds ?? 0;
  return `${source.path}: ${source.configs} configuration${
    source.configs === 1 ? "" : "s"
  } and ${compounds} compound${compounds === 1 ? "" : "s"}${detail}`;
}

// ── phase B4c: the attach browser, frame source and exception-filter conditions ─────────────

/**
 * DAP vendors spell the attach target differently. debugpy/dlv/netcoredbg take `processId`;
 * lldb-dap/codelldb take `pid`. The picker writes the adapter's own spelling, never both.
 */
export function attachPidKey(adapter: string): "processId" | "pid" {
  return adapter === "lldb-dap" || adapter === "codelldb" ? "pid" : "processId";
}

/** The typed positive pid in an attach configuration, accepting either vendor spelling. */
export function attachPidValue(config: unknown): number | null {
  if (typeof config !== "object" || config === null || Array.isArray(config)) {
    return null;
  }
  const record = config as Record<string, unknown>;
  const value = record["processId"] ?? record["pid"];
  if (typeof value !== "number" || !Number.isInteger(value) || value <= 0) {
    return null;
  }
  return value;
}

/**
 * Put a selected pid into the attach configuration under the adapter's spelling and drop the
 * other spelling, so the engine's "both spellings must agree" validator never sees a stale key.
 */
export function attachConfigWithPid(
  config: Record<string, unknown>,
  adapter: string,
  pid: number,
): Record<string, unknown> {
  const next = { ...config };
  const key = attachPidKey(adapter);
  delete next[key === "processId" ? "pid" : "processId"];
  next[key] = pid;
  return next;
}

/** The minimal attach configuration the picker starts from (the engine validates every key). */
export function attachConfigDefault(): Record<string, unknown> {
  return { cwd: "${workspaceFolder}" };
}

/** A process row's one-line label (name, pid and the honest arch-or-unknown word). */
export function processLabel(row: DapProcessView): string {
  return `${row.name} (pid ${row.pid}, ${row.arch ?? "architecture unknown"})`;
}

/** The filter-option map for `exceptionFilterRows`: id → condition (empty conditions omitted). */
export function filterConditions(
  options: ReadonlyArray<DapExceptionFilterOption> | undefined,
): Map<string, string> {
  const map = new Map<string, string>();
  for (const option of options ?? []) {
    const condition = option.condition?.trim() ?? "";
    if (option.filter.length > 0 && condition.length > 0) {
      map.set(option.filter, condition);
    }
  }
  return map;
}

/** The wire payload for the enabled filters and their conditions (conditions only when enabled). */
export function exceptionFilterPayload(
  enabled: ReadonlySet<string>,
  conditions: ReadonlyMap<string, string>,
): { filters: string[]; filter_options: DapExceptionFilterOption[] } {
  const filters = [...enabled];
  const filter_options: DapExceptionFilterOption[] = [];
  for (const filter of filters) {
    const condition = conditions.get(filter)?.trim() ?? "";
    if (condition.length > 0) {
      filter_options.push({ filter, condition });
    }
  }
  return { filters, filter_options };
}

/** One source a stack frame names: a workspace file, an outside path, or an adapter reference. */
export type FrameSource =
  | { kind: "file"; path: string; line: number; column: number }
  | { kind: "absolute"; path: string; line: number; column: number }
  | { kind: "reference"; reference: number; line: number; column: number };

/** Project a frame onto what the source pane can show (outside paths are shown, never opened). */
export function frameSource(frame: DapFrameView | null | undefined): FrameSource | null {
  if (frame === null || frame === undefined) {
    return null;
  }
  const column = frame.column ?? 1;
  if (frame.path !== null && frame.path !== undefined) {
    return { kind: "file", path: frame.path, line: frame.line, column };
  }
  if (frame.source_reference !== null && frame.source_reference !== undefined) {
    return { kind: "reference", reference: frame.source_reference, line: frame.line, column };
  }
  if (frame.absolute_path !== null && frame.absolute_path !== undefined) {
    return { kind: "absolute", path: frame.absolute_path, line: frame.line, column };
  }
  return null;
}

/** The source text's lines, without inventing a trailing empty line after a final newline. */
export function sourceLines(content: string): string[] {
  const lines = content.split(/\r\n|\r|\n/);
  if (lines.length > 1 && lines[lines.length - 1] === "") {
    lines.pop();
  }
  return lines;
}

/** Clamp a 1-based line into the rendered document (a stale stop after a file shrank). */
export function clampSourceLine(line: number, lineCount: number): number {
  if (lineCount <= 0) {
    return 1;
  }
  return Math.min(Math.max(Math.trunc(line), 1), lineCount);
}

// ── gaps-dap-source: source-pane breakpoint editing, log points, run-to-cursor, inline values ──

/** A table row back to the wire input shape (the engine replaces a source's whole set). */
export function breakpointInput(row: DapBreakpointView): DapBreakpointInput {
  return {
    line: row.line,
    ...(row.column === null || row.column === undefined ? {} : { column: row.column }),
    ...(row.condition === null || row.condition === undefined ? {} : { condition: row.condition }),
    ...(row.hit_condition === null || row.hit_condition === undefined
      ? {}
      : { hit_condition: row.hit_condition }),
    ...(row.log_message === null || row.log_message === undefined
      ? {}
      : { log_message: row.log_message }),
    enabled: row.enabled,
  };
}

/** One editable breakpoint option (the table and the source pane expose the same three). */
export type BreakpointEditField = "condition" | "hit_condition" | "log_message";

/**
 * Replace one field on one line's wire input. The engine replaces the whole file set, so the caller
 * re-sends every row; an empty value removes the field rather than sending `""`.
 */
export function breakpointInputsWithField(
  rows: DapBreakpointView[],
  line: number,
  field: BreakpointEditField,
  value: string,
): DapBreakpointInput[] {
  return rows.map((row) => {
    const input = breakpointInput(row);
    if (row.line !== line) {
      return input;
    }
    const trimmed = value.trim();
    if (trimmed === "") {
      delete input[field];
    } else {
      input[field] = trimmed;
    }
    return input;
  });
}

/** Whether a live session can edit a log message (the adapter advertises log points). */
export function logPointEditable(session: DapSessionView | null): boolean {
  return session === null || session.capabilities.log_points;
}

/** Why a log message is read-only (a sentence for the disabled field's title). */
export function logPointReason(session: DapSessionView | null): string | null {
  if (logPointEditable(session)) {
    return null;
  }
  return "The adapter does not advertise log points (supportsLogPoints); a log message cannot be applied.";
}

/**
 * Why run-to-cursor is unavailable, or null when it is available: the session must be paused and the
 * pane must show an in-workspace file. (The engine also refuses an unverified temporary breakpoint
 * with its typed error — this is the affordance gate, not the protocol gate.)
 */
export function runToCursorReason(
  session: DapSessionView | null,
  sourceKind: "file" | "absolute" | "reference" | null,
  line: number,
): string | null {
  if (session === null) {
    return "Start a debug session first";
  }
  if (session.state !== "stopped") {
    return "Run to cursor is available while the session is paused";
  }
  if (sourceKind !== "file") {
    return "Run to cursor needs a workspace file in the source pane";
  }
  if (!Number.isInteger(line) || line < 1) {
    return "Select a source line first";
  }
  return null;
}

/** The one inline value row (if any) that ends at `line` (adapter ranges are line-anchored here). */
export function inlineValuesAtLine(
  values: DapInlineValueView[],
  line: number,
): DapInlineValueView[] {
  return values.filter((value) => value.line === line || value.end_line === line);
}

/** A value's inline label: `name = text` for an expression, the adapter's text otherwise. */
export function inlineValueLabel(value: DapInlineValueView): string {
  if (value.name !== null && value.name !== undefined && value.evaluated) {
    return `${value.name} = ${value.text}`;
  }
  if (value.name !== null && value.name !== undefined) {
    return `${value.name} (unavailable: ${value.text})`;
  }
  return value.text;
}

/** One `dap.output` console line the shell keeps (bounded) for the Debug dock's console. */
export interface DapConsoleLine {
  id: string;
  session: string;
  category: string;
  text: string;
  line: number | null;
  column: number | null;
}

/**
 * Project a `dap.output` payload onto the console transcript. Unknown shapes are dropped (the shell
 * never invents a line); telemetry is already filtered engine-side.
 */
export function dapOutputLineOf(payload: unknown, eventId: string): DapConsoleLine | null {
  if (typeof payload !== "object" || payload === null) {
    return null;
  }
  const record = payload as Record<string, unknown>;
  const session = record["session"];
  const text = record["text"];
  if (typeof session !== "string" || typeof text !== "string") {
    return null;
  }
  const category = typeof record["category"] === "string" ? record["category"] : "console";
  const line = typeof record["line"] === "number" ? record["line"] : null;
  const column = typeof record["column"] === "number" ? record["column"] : null;
  return { id: eventId, session, category, text, line, column };
}

// ── schema revision 45: compound launch configurations ───────────────────────────────────────

/** One stored compound as the Debug dock paints it. */
export interface CompoundRow {
  name: string;
  configurations: string[];
  /** Referenced names that are not stored configurations; a non-empty list disables the start. */
  missing: string[];
  /** The one-line label (the name plus its member count). */
  label: string;
}

/**
 * The stored compounds as rows. A reference is resolved against the stored configurations, so a
 * dangling reference is shown as a reason and never silently dropped or started.
 */
export function compoundRows(config: DapConfigResponse | null): CompoundRow[] {
  const stored = new Set((config?.launch_configs ?? []).map((entry) => entry.name));
  return (config?.compounds ?? []).map((compound) => {
    const missing = compound.configurations.filter((name) => !stored.has(name));
    return {
      name: compound.name,
      configurations: compound.configurations,
      missing,
      label: `${compound.name} · ${compound.configurations.length} configuration${
        compound.configurations.length === 1 ? "" : "s"
      }`,
    };
  });
}

/** Why a compound cannot be started, or null when it can (the engine is still the gate). */
export function compoundStartReason(
  row: CompoundRow | null,
  workspaceOpen: boolean,
): string | null {
  if (!workspaceOpen) {
    return "Open a folder first";
  }
  if (row === null) {
    return "Select a compound";
  }
  if (row.configurations.length === 0) {
    return "This compound starts no configurations";
  }
  if (row.missing.length > 0) {
    return `Not stored: ${row.missing.join(", ")} — import the configuration or fix the compound first`;
  }
  return null;
}

/** The batch result's one-line summary: how many members started and how many were refused. */
export function compoundResultSummary(response: DapCompoundStartResponse): string {
  const started = response.results.filter((result) => result.session !== undefined).length;
  const refused = response.results.length - started;
  const noun = response.results.length === 1 ? "configuration" : "configurations";
  if (refused === 0) {
    return `Started ${started} of ${response.results.length} ${noun} for ${response.compound}.`;
  }
  return `Started ${started} of ${response.results.length} ${noun} for ${response.compound}; ${refused} refused.`;
}

/** One per-member result line: the session id, or the typed code and the engine's message. */
export function compoundResultLine(result: DapCompoundConfigResultView): string {
  if (result.session !== undefined) {
    return `${result.configuration}: session ${result.session}`;
  }
  if (result.error !== undefined) {
    return `${result.configuration}: refused — ${result.error.code}: ${result.error.message}`;
  }
  return `${result.configuration}: no session and no refusal reported (the engine never sends this)`;
}
