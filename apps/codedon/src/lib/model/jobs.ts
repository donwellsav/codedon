/**
 * The Jobs panel's view-model: pure reducers over the engine's `/v1/jobs` rows.
 *
 * Nothing here invents a state: the phase vocabulary is the engine's six values, the log text is
 * already control-escaped by the engine (the panel never interprets ANSI), and `retryable` /
 * `retry_refusal` are the engine's server-side decision. A phase the client does not know renders
 * raw and muted instead of being guessed.
 */
import type { JobLogChunk } from "../api/generated/JobLogChunk";
import type { JobView } from "../api/generated/JobView";

/** The closed phase vocabulary (schema revision 10). */
export const JOB_PHASES = [
  "queued",
  "running",
  "succeeded",
  "failed",
  "cancelled",
  "interrupted",
] as const;

export type JobPhase = (typeof JOB_PHASES)[number];

/** A row after projection (dates/durations already display strings/numbers). */
export interface JobRowModel {
  id: string;
  kind: string;
  label: string;
  phase: string;
  phaseLabel: string;
  tone: "live" | "ok" | "fail" | "warn" | "muted";
  cancelRequested: boolean;
  cancellable: boolean;
  retryable: boolean;
  retryRefusal: string | null;
  argv: string[];
  argvRedacted: boolean;
  cwd: string | null;
  workspace: string | null;
  created: string;
  started: string | null;
  finished: string | null;
  duration: string | null;
  exitCode: number | null;
  error: string | null;
  logPath: string;
  logBytes: number;
  logTruncated: boolean;
}

const PHASE_LABEL: Record<string, string> = {
  queued: "Queued",
  running: "Running",
  succeeded: "Succeeded",
  failed: "Failed",
  cancelled: "Cancelled",
  interrupted: "Interrupted",
};

const PHASE_TONE: Record<string, JobRowModel["tone"]> = {
  queued: "muted",
  running: "live",
  succeeded: "ok",
  failed: "fail",
  cancelled: "warn",
  interrupted: "warn",
};

/** Whether the client recognises the phase (an unknown one is shown raw, never guessed). */
export function isKnownPhase(phase: string): phase is JobPhase {
  return (JOB_PHASES as readonly string[]).includes(phase);
}

/** The human label for a phase. */
export function phaseLabel(phase: string): string {
  return PHASE_LABEL[phase] ?? phase;
}

/** The status tone (always paired with the label in the UI: never colour alone). */
export function phaseTone(phase: string): JobRowModel["tone"] {
  return PHASE_TONE[phase] ?? "muted";
}

/** Whether the engine would accept a cancel now. */
export function canCancel(phase: string, cancelRequested: boolean): boolean {
  return (phase === "queued" || phase === "running") && !cancelRequested;
}

/** Format a millisecond duration compactly. */
export function durationLabel(milliseconds: number | undefined | null): string | null {
  if (milliseconds === undefined || milliseconds === null) {
    return null;
  }
  if (milliseconds < 1000) {
    return `${milliseconds} ms`;
  }
  if (milliseconds < 60_000) {
    return `${(milliseconds / 1000).toFixed(1)} s`;
  }
  const minutes = Math.floor(milliseconds / 60_000);
  const seconds = Math.round((milliseconds % 60_000) / 1000);
  return `${minutes} m ${seconds} s`;
}

/** Project one wire row. */
export function jobRow(job: JobView): JobRowModel {
  return {
    id: job.id,
    kind: job.kind,
    label: job.label ?? `${job.kind} ${job.id.slice(-6)}`,
    phase: job.phase,
    phaseLabel: phaseLabel(job.phase),
    tone: phaseTone(job.phase),
    cancelRequested: job.cancel_requested,
    cancellable: canCancel(job.phase, job.cancel_requested),
    retryable: job.retryable,
    retryRefusal: job.retry_refusal ?? null,
    argv: [...job.argv],
    argvRedacted: job.argv_redacted,
    cwd: job.cwd ?? null,
    workspace: job.workspace ?? null,
    created: job.created_at,
    started: job.started_at ?? null,
    finished: job.finished_at ?? null,
    duration: durationLabel(job.duration_ms),
    exitCode: job.exit_code ?? null,
    error: job.error ?? null,
    logPath: job.log.path,
    logBytes: job.log.bytes,
    logTruncated: job.log.truncated,
  };
}

/** Project a page. */
export function jobRows(jobs: JobView[]): JobRowModel[] {
  return jobs.map(jobRow);
}

/** How many rows are live (for the panel's subtitle). */
export function liveCount(rows: JobRowModel[]): number {
  return rows.filter((row) => row.phase === "queued" || row.phase === "running").length;
}

/** Filter by a phase chip (`all` keeps everything). */
export function filterJobs(rows: JobRowModel[], filter: string): JobRowModel[] {
  if (filter === "all") {
    return rows;
  }
  return rows.filter((row) => row.phase === filter);
}

/**
 * Append one polled log chunk to the pane.
 *
 * The engine's chunk is a byte-offset slice whose first chunk may start mid-line; the client only
 * concatenates and keeps a bounded tail (256 KiB is the engine's own tail cap, so the pane is
 * bounded by construction). Newlines are preserved: the pane renders the text verbatim.
 */
export function appendLog(
  current: string,
  chunk: Pick<JobLogChunk, "data" | "next_offset" | "eof">,
  cap = 256 * 1024,
): { text: string; nextOffset: number; eof: boolean } {
  const text = current + chunk.data;
  return {
    text: text.length > cap ? text.slice(text.length - cap) : text,
    nextOffset: chunk.next_offset,
    eof: chunk.eof,
  };
}

/** The last `max` lines of a log pane (the engine already bounds the file). */
export function logTail(text: string, max = 500): string[] {
  if (text.length === 0) {
    return [];
  }
  const lines = text.split("\n");
  if (lines.length > 0 && lines[lines.length - 1] === "") {
    lines.pop();
  }
  return lines.slice(Math.max(0, lines.length - max));
}

/** Rows for the detail's fact table (label + already-formatted value). */
export function detailFacts(row: JobRowModel): Array<{ label: string; value: string }> {
  const facts: Array<{ label: string; value: string }> = [
    { label: "Kind", value: row.kind },
    { label: "Phase", value: row.phaseLabel },
    { label: "Created", value: row.created },
    { label: "Cancellation", value: row.cancelRequested ? "requested" : "not requested" },
    { label: "Log", value: `${row.logBytes} bytes${row.logTruncated ? " (capped)" : ""}` },
  ];
  if (row.cwd !== null) {
    facts.push({ label: "Working directory", value: row.cwd });
  }
  if (row.duration !== null) {
    facts.push({ label: "Duration", value: row.duration });
  }
  if (row.exitCode !== null) {
    facts.push({ label: "Exit code", value: String(row.exitCode) });
  }
  if (row.error !== null) {
    facts.push({ label: "Error", value: row.error });
  }
  if (row.retryRefusal !== null) {
    facts.push({ label: "Retry refused", value: row.retryRefusal });
  }
  return facts;
}

/** The argv preview line: values were already masked by the engine where needed. */
export function argvPreview(row: JobRowModel): string {
  const line = row.argv.join(" ");
  return row.argvRedacted ? `${line} (redacted)` : line;
}
