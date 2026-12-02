/**
 * The Changes panel's view-model: staged-workspace rows, diff summaries, per-file apply decisions
 * and the measured probe table.
 *
 * The stage's tier/backend/limitations are the engine's **measured probe**, never configuration;
 * this module lays them out. An apply is all-or-nothing on the engine side: the panel only chooses
 * the path set and shows what the engine reports happened (`applied`/`unchanged`/`deleted`).
 */
import type { FileDiff } from "../api/generated/FileDiff";
import type { StageProbeRow } from "../api/generated/StageProbeRow";
import type { StageView } from "../api/generated/StageView";

/** One changed file in the diff list. */
export interface DiffRow {
  path: string;
  change: "added" | "modified" | "deleted";
  added: number;
  removed: number;
  hunks: number;
}

/** The panel's row for one changed file. */
export function diffRow(file: FileDiff): DiffRow {
  const path = file.new_path ?? file.old_path ?? "(unknown)";
  let added = 0;
  let removed = 0;
  for (const hunk of file.hunks) {
    for (const line of hunk.lines) {
      if (line.kind === "added") {
        added += 1;
      } else if (line.kind === "removed") {
        removed += 1;
      }
    }
  }
  const change =
    file.old_path === undefined || file.old_path === null
      ? "added"
      : file.new_path === undefined || file.new_path === null
        ? "deleted"
        : "modified";
  return { path, change, added, removed, hunks: file.hunks.length };
}

/** Project a diff page. */
export function diffRows(files: FileDiff[]): DiffRow[] {
  return files.map(diffRow);
}

/** Counted diff totals (no percentages). */
export function diffTotals(rows: DiffRow[]): {
  files: number;
  added: number;
  removed: number;
  addedFiles: number;
  deletedFiles: number;
} {
  return rows.reduce(
    (totals, row) => ({
      files: totals.files + 1,
      added: totals.added + row.added,
      removed: totals.removed + row.removed,
      addedFiles: totals.addedFiles + (row.change === "added" ? 1 : 0),
      deletedFiles: totals.deletedFiles + (row.change === "deleted" ? 1 : 0),
    }),
    { files: 0, added: 0, removed: 0, addedFiles: 0, deletedFiles: 0 },
  );
}

/** The stage status label + tone (`ready|applying|stale|deleted`). */
export function stageStatus(status: string): { label: string; tone: "ok" | "warn" | "fail" } {
  if (status === "ready") {
    return { label: "Ready", tone: "ok" };
  }
  if (status === "applying") {
    return { label: "Applying", tone: "warn" };
  }
  if (status === "deleted") {
    return { label: "Deleted", tone: "fail" };
  }
  return { label: "Stale", tone: "fail" };
}

/** The stage row summary line (counts, never a percentage). */
export function stageSummary(stage: StageView): string {
  return `${stage.files} file(s) · ${stage.bytes} byte(s) · ${stage.changed} changed path(s)`;
}

/** The tier badge text + what the backend cannot do. */
export function tierBadge(stage: StageView): { tier: string; backend: string; caveats: string[] } {
  return {
    tier: stage.tier.toUpperCase(),
    backend: stage.backend,
    caveats: [...stage.limitations],
  };
}

/** The accept set an apply sends: selected paths minus explicit skips. */
export function applySelection(
  rows: DiffRow[],
  accepted: ReadonlySet<string>,
  skipped: ReadonlySet<string>,
): { paths: string[]; decisions: Array<{ path: string; decision: "accept" | "skip" }> } {
  const paths: string[] = [];
  const decisions: Array<{ path: string; decision: "accept" | "skip" }> = [];
  for (const row of rows) {
    if (skipped.has(row.path)) {
      decisions.push({ path: row.path, decision: "skip" });
    } else if (accepted.has(row.path)) {
      paths.push(row.path);
    }
  }
  return { paths, decisions };
}

/** The probe row's label (the measured row id is the contract's id). */
export function probeRowLabel(row: StageProbeRow): string {
  const labels: Record<string, string> = {
    stage_write: "Write inside the stage",
    outside_write_engine: "Engine resolver: outside path",
    outside_write_os: "OS: outside write by a child",
    network: "Network egress",
    process_limit: "Process limits",
    memory_limit: "Memory limits",
  };
  return labels[row.id] ?? row.id;
}

/** Whether the probe says the sandbox actually denies the row (never inferred from a badge). */
export function probeVerdict(row: StageProbeRow): "denied" | "allowed" | "recorded" {
  if (row.observed === "deny") {
    return "denied";
  }
  if (row.observed === "allow") {
    return "allowed";
  }
  return "recorded";
}

/** The probe table's summary sentence. */
export function probeSummary(rows: StageProbeRow[], tier: string): string {
  const denied = rows.filter((row) => row.observed === "deny").length;
  const recorded = rows.filter((row) => row.observed === "record").length;
  return `${tier.toUpperCase()} · ${rows.length} row(s) measured · ${denied} denied · ${recorded} recorded, not claimed`;
}
