/**
 * Phase B5's view-models: the task picker, the tool cards, the convert sheet, the recipes list, the
 * security-scan table and the output tail.
 *
 * Everything here is pure (no React, no IPC): the engine's typed responses go in and the facts the
 * panels paint come out. That is what the Vitest suite tests, and it keeps the rule "the UI never
 * invents a fact" checkable without a browser: a status word, a consent gate and a validation
 * message are computed here from the engine's own values.
 *
 * The two hard rules from the phase research:
 *
 * * **argument values, never a command string.** `parseTaskArgs` splits a typed line into argv
 *   entries exactly once, locally; `; rm -rf /` is four argument values, never a command.
 * * **a disabled control says why.** `taskActionState`/`toolActionState` return the reason the
 *   engine gave (or the consent rule), so the button can be disabled *with* an accessible reason
 *   instead of a dead control.
 */
import type { ConvertCapabilitiesResponse } from "../api/generated/ConvertCapabilitiesResponse";
import type { ConvertRequest } from "../api/generated/ConvertRequest";
import type { ConvertResponse } from "../api/generated/ConvertResponse";
import type { RecipeView } from "../api/generated/RecipeView";
import type { SecurityScanResponse } from "../api/generated/SecurityScanResponse";
import type { TaskRunRequest } from "../api/generated/TaskRunRequest";
import type { TaskView } from "../api/generated/TaskView";
import type { ToolActionView } from "../api/generated/ToolActionView";
import type { ToolView } from "../api/generated/ToolView";

// ── tasks ───────────────────────────────────────────────────────────────────────────────────

/** The presentation order of task kinds (the engine sorts, the UI keeps the same order). */
export const TASK_KIND_ORDER = [
  "check",
  "build",
  "test",
  "run",
  "make",
  "just",
  "python",
  "script",
] as const;

/** A human word for a task kind, never colour alone. */
export function taskKindLabel(kind: string): string {
  switch (kind) {
    case "check":
      return "Check";
    case "build":
      return "Build";
    case "test":
      return "Test";
    case "run":
      return "Run";
    case "make":
      return "Make";
    case "just":
      return "Just";
    case "python":
      return "Python";
    default:
      return "Script";
  }
}

/** One task group: the kind, its word and the tasks in engine order. */
export interface TaskGroup {
  kind: string;
  label: string;
  tasks: TaskView[];
}

/** Group the tasks by kind, in the closed kind order; unknown kinds come last as `script`. */
export function groupTasks(tasks: readonly TaskView[]): TaskGroup[] {
  const rank = (kind: string): number => {
    const index = TASK_KIND_ORDER.indexOf(kind as (typeof TASK_KIND_ORDER)[number]);
    return index === -1 ? TASK_KIND_ORDER.length : index;
  };
  const byKind = new Map<string, TaskView[]>();
  for (const task of tasks) {
    const kind = rank(task.kind) === TASK_KIND_ORDER.length ? "script" : task.kind;
    const list = byKind.get(kind) ?? [];
    list.push(task);
    byKind.set(kind, list);
  }
  return [...byKind.entries()]
    .sort(([left], [right]) => rank(left) - rank(right))
    .map(([kind, grouped]) => ({ kind, label: taskKindLabel(kind), tasks: grouped }));
}

/** Filter by the picker's query over id, label and description (case-insensitive). */
export function filterTasks(tasks: readonly TaskView[], query: string): TaskView[] {
  const needle = query.trim().toLowerCase();
  if (needle === "") {
    return [...tasks];
  }
  return tasks.filter((task) =>
    `${task.id} ${task.label} ${task.description ?? ""}`.toLowerCase().includes(needle),
  );
}

/** The argv preview: the command words, shown as data (never re-parsed into a shell). */
export function taskCommandPreview(task: TaskView): string {
  return task.command.join(" ");
}

/**
 * Parse a typed argument line into **argv values**.
 *
 * Whitespace separates values; double quotes keep a value together; a backslash escapes the next
 * character; a single quote is literal. Unbalanced quotes are an error, never a silent guess.
 * There is no expansion, no `;` handling, no shell: `; rm -rf /` becomes four values.
 */
export function parseTaskArgs(text: string): { args: string[]; error: string | null } {
  const args: string[] = [];
  let current = "";
  let started = false;
  let quote: '"' | null = null;
  let escaped = false;
  for (const character of text) {
    if (escaped) {
      current += character;
      started = true;
      escaped = false;
      continue;
    }
    if (character === "\\" && quote !== null) {
      escaped = true;
      continue;
    }
    if (character === '"') {
      quote = quote === null ? '"' : null;
      started = true;
      continue;
    }
    if (quote === null && (character === " " || character === "\t" || character === "\n")) {
      if (started) {
        args.push(current);
        current = "";
        started = false;
      }
      continue;
    }
    current += character;
    started = true;
  }
  if (quote !== null) {
    return { args: [], error: "the argument line has an unclosed double quote" };
  }
  if (started) {
    args.push(current);
  }
  return { args, error: null };
}

/** A task run request from the picker's state; the engine re-detects and re-validates. */
export function taskRunRequest(
  root: string,
  task: TaskView,
  argsText: string,
): { request: TaskRunRequest | null; error: string | null } {
  const { args, error } = parseTaskArgs(argsText);
  if (error !== null) {
    return { request: null, error };
  }
  if (args.length > 0 && !task.needs_args) {
    return {
      request: null,
      error: "this task takes no arguments; clear the argument line to run it",
    };
  }
  return { request: { root, task_id: task.id, args }, error: null };
}

/** Whether the picker may submit the task (a trusted root is the engine's rule, shown here). */
export function taskActionState(
  task: TaskView | null,
  root: string | null,
): {
  enabled: boolean;
  reason: string | null;
} {
  if (root === null) {
    return { enabled: false, reason: "open or register a workspace first" };
  }
  if (task === null) {
    return { enabled: false, reason: "pick a task first" };
  }
  return { enabled: true, reason: null };
}

// ── tools ───────────────────────────────────────────────────────────────────────────────────

/** The closed status vocabulary; anything else is shown as `unavailable`, never invented. */
export function toolStatusTone(status: string): string {
  switch (status) {
    case "ready":
      return "ok";
    case "needs_build":
    case "needs_install":
      return "warn";
    case "installed":
      return "info";
    case "unavailable":
      return "error";
    default:
      return "muted";
  }
}

/** The word the card paints next to the badge (the badge is never colour alone). */
export function toolStatusLabel(status: string): string {
  switch (status) {
    case "ready":
      return "Ready";
    case "needs_build":
      return "Needs build";
    case "needs_install":
      return "Needs install";
    case "installed":
      return "Installed";
    case "unavailable":
      return "Unavailable";
    default:
      return "Missing";
  }
}

/** The consent sentence: what the mutating tier means for this tool. */
export function consentSentence(tool: ToolView): string {
  if (tool.consent_granted) {
    return "Consent granted for the mutating/network tier. Revoke to refuse those actions again.";
  }
  return "The mutating/network tier is not granted. Actions that install, launch or build stay disabled until you grant consent.";
}

/** Whether an action may run now, and the exact reason when it may not. */
export function toolActionState(
  tool: ToolView,
  action: ToolActionView,
): { enabled: boolean; reason: string | null } {
  if (!action.enabled) {
    return { enabled: false, reason: action.hint ?? "the tool is not ready for this action" };
  }
  if (action.needs_consent && !tool.consent_granted) {
    return { enabled: false, reason: "grant consent for the mutating/network tier first" };
  }
  return { enabled: true, reason: action.hint ?? null };
}

/** The mutating actions need both the grant and the explicit `confirm:"call"` token. */
export function toolRunBody(
  action: ToolActionView,
  granted: boolean,
): {
  confirm?: "call";
  error: string | null;
} {
  if (!action.needs_consent) {
    return { error: null };
  }
  if (!granted) {
    return { error: "grant consent before running this action" };
  }
  return { confirm: "call", error: null };
}

/** True when the action is the one the old card called the primary (map/analyze/build/install). */
export function isPrimaryToolAction(action: ToolActionView): boolean {
  return ["map", "analyze", "install", "launch", "connect"].includes(action.id);
}

/** The last-run facts as label/value rows (the engine's values, never a computed guess). */
export function lastRunRows(tool: ToolView): Array<{ label: string; value: string }> {
  const run = tool.last_run;
  if (run === undefined || run === null) {
    return [];
  }
  const rows = [
    { label: "Action", value: run.action },
    { label: "Job", value: run.job },
    { label: "Started", value: run.started_at },
  ];
  if (run.finished_at !== undefined && run.finished_at !== null) {
    rows.push({ label: "Finished", value: run.finished_at });
  }
  if (run.exit_code !== undefined && run.exit_code !== null) {
    rows.push({ label: "Exit code", value: String(run.exit_code) });
  }
  rows.push({ label: "Outcome", value: run.ok ? "succeeded" : "failed" });
  return rows;
}

// ── convert ────────────────────────────────────────────────────────────────────────────────

/** The engine's filename rule: a bare name with a supported extension, no path component. */
export const CONVERT_FILENAME_PATTERN = /^[A-Za-z0-9][A-Za-z0-9 ._-]{0,120}\.(docx|md|html|htm)$/;
/** The decoded-input cap (5 MiB), enforced here so the sheet can refuse before a base64 upload. */
export const MAX_CONVERT_BYTES = 5 * 1024 * 1024;

/** Validate a filename without touching the engine (the engine still re-validates). */
export function convertFilenameValid(filename: string): boolean {
  return CONVERT_FILENAME_PATTERN.test(filename);
}

/** Validate a target against the capabilities the sidecar advertised. */
export function convertTargetValid(
  target: string,
  capabilities: ConvertCapabilitiesResponse | null,
): boolean {
  if (capabilities === null) {
    return target === "md" || target === "txt" || target === "html";
  }
  return capabilities.targets.some((entry) => entry.id === target);
}

/** A base64 string's decoded length (the fast `4/3` estimate: the engine decodes for real). */
export function decodedBase64Bytes(base64: string): number {
  const trimmed = base64.trim();
  if (trimmed === "") {
    return 0;
  }
  const padding = trimmed.endsWith("==") ? 2 : trimmed.endsWith("=") ? 1 : 0;
  return Math.max(0, Math.floor((trimmed.length * 3) / 4) - padding);
}

/** The sheet's validation result: the request to send, or the sentence to show. */
export function validateConvert(
  root: string,
  filename: string,
  target: string,
  contentBase64: string,
  capabilities: ConvertCapabilitiesResponse | null,
): { request: ConvertRequest | null; error: string | null } {
  if (root === "") {
    return { request: null, error: "open or register a workspace first" };
  }
  if (!convertFilenameValid(filename)) {
    return {
      request: null,
      error:
        "the filename must be a bare name ending in .docx, .md, .html or .htm (no path components)",
    };
  }
  if (!convertTargetValid(target, capabilities)) {
    return { request: null, error: "the sidecar does not advertise that target format" };
  }
  if (decodedBase64Bytes(contentBase64) > MAX_CONVERT_BYTES) {
    return { request: null, error: "the input exceeds the 5 MiB decoded cap" };
  }
  return { request: { root, filename, target, content_base64: contentBase64 }, error: null };
}

/** The dropped-content rows, with a count sentence for the sheet. */
export function droppedRows(response: ConvertResponse): {
  rows: Array<{ kind: string; reason: string }>;
  sentence: string;
} {
  const rows = response.dropped.map((dropped) => ({
    kind: dropped.kind,
    reason: dropped.reason,
  }));
  const sentence =
    rows.length === 0
      ? "nothing was dropped"
      : `${rows.length} piece(s) of content could not be represented`;
  return { rows, sentence };
}

/** The converted content's facts (size and target are the engine's values). */
export function convertFacts(response: ConvertResponse): Array<{ label: string; value: string }> {
  return [
    { label: "Target", value: response.target },
    { label: "Output", value: response.filename },
    { label: "Bytes", value: String(response.bytes) },
    { label: "Sidecar", value: response.server_version },
  ];
}

// ── recipes ────────────────────────────────────────────────────────────────────────────────

/** The honest empty state for the recipes list. */
export function recipesEmptyNote(rootConfigured: boolean, note: string | null | undefined): string {
  if (!rootConfigured) {
    return note ?? "no library root is configured; the recipes live in the library checkout";
  }
  return "the library root has no recipe crates under recipes/";
}

/** The last evidence run's label/value rows. */
export function recipeLastRunRows(recipe: RecipeView): Array<{ label: string; value: string }> {
  const run = recipe.last_run;
  if (run === undefined || run === null) {
    return [];
  }
  const rows = [
    { label: "Ran", value: run.ran_at },
    { label: "Job", value: run.job },
    { label: "Network", value: run.allow_network ? "allowed" : "offline" },
  ];
  if (run.exit_code !== undefined && run.exit_code !== null) {
    rows.push({ label: "Exit code", value: String(run.exit_code) });
  }
  if (run.evidence_path !== undefined && run.evidence_path !== null) {
    rows.push({ label: "Evidence", value: run.evidence_path });
  }
  return rows;
}

/** A recipe run request: the consent token is required (the engine refuses without it). */
export function recipeRunRequest(
  allowNetwork: boolean,
  consentGranted: boolean,
): { request: { wait: boolean; allow_network: boolean; confirm?: "call" }; error: string | null } {
  if (!consentGranted) {
    return { request: { wait: false, allow_network: allowNetwork }, error: "grant consent first" };
  }
  return { request: { wait: false, allow_network: allowNetwork, confirm: "call" }, error: null };
}

// ── security scan ──────────────────────────────────────────────────────────────────────────

/** The scan's grouping key: kind + rule (never a matched value, which the engine never sends). */
export function scanGroups(response: SecurityScanResponse): Array<{
  rule: string;
  kind: string;
  count: number;
  files: string[];
}> {
  const groups = new Map<string, { rule: string; kind: string; count: number; files: string[] }>();
  for (const finding of response.findings) {
    const key = `${finding.kind}\u0000${finding.rule}`;
    const group = groups.get(key) ?? {
      rule: finding.rule,
      kind: finding.kind,
      count: 0,
      files: [],
    };
    group.count += 1;
    if (!group.files.includes(finding.path)) {
      group.files.push(finding.path);
    }
    groups.set(key, group);
  }
  return [...groups.values()].sort((left, right) => right.count - left.count);
}

/** The scan's summary sentence: the engine's counts, never a percentage. */
export function scanSentence(response: SecurityScanResponse): string {
  const parts = [
    `${response.total} finding(s) in ${response.scanned_files} scanned file(s)`,
    `${response.skipped_total} skipped`,
  ];
  if (response.truncated) {
    parts.push("the scan hit a cap and is truncated");
  }
  return parts.join("; ");
}

/** One finding's row text: `path:line rule`. */
export function scanRowText(finding: {
  path: string;
  line: number;
  rule: string;
  kind: string;
}): string {
  return finding.kind === "filename"
    ? `${finding.path} — ${finding.rule}`
    : `${finding.path}:${finding.line} — ${finding.rule}`;
}

// ── output ─────────────────────────────────────────────────────────────────────────────────

/** The output tail: bounded like the dock's memory (the engine already capped the log). */
export const OUTPUT_TAIL_BYTES = 256 * 1024;

/** Append a polled chunk to the tail, trimming from the front (never mid-line semantics). */
export function appendOutput(current: string, chunk: string): string {
  const next = current + chunk;
  if (next.length <= OUTPUT_TAIL_BYTES) {
    return next;
  }
  return next.slice(next.length - OUTPUT_TAIL_BYTES);
}

/** The job a tab should follow: the most recent job id, so "Output" is a real tail. */
export function latestJobId(jobs: ReadonlyArray<{ id: string }>): string | null {
  return jobs.length === 0 ? null : (jobs[0]?.id ?? null);
}
