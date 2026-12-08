/**
 * The shell attention model: one ranked list for things that need a human.
 *
 * Sources are engine facts, never UI guesses: agent sessions with pending permissions, failed jobs,
 * and the merged push/pull LSP diagnostics. The list is polled at a low rate; a row carries the one
 * command that opens its surface. DND is a local preference and mutes toasts, not the center.
 */
import type { AgentSessionView } from "../agent/wire";
import type { JobView } from "../api/generated/JobView";
import { diagnosticsSummary, type DiagnosticsState } from "./indexLsp";
import { mergeDiagnosticSets } from "../lsp/model";

export type AttentionSource = "agent" | "job" | "check" | "terminal" | "problems";

export interface AttentionItem {
  id: string;
  source: AttentionSource;
  /** Higher sorts first: needs-you > failure > warning. */
  severity: "needs-you" | "failure" | "warning";
  title: string;
  detail: string;
  command: string;
  action: string;
}

export const ATTENTION_DND_KEY = "codedon:attention-dnd/v1";

export function readAttentionMuted(): boolean {
  try {
    return globalThis.localStorage?.getItem(ATTENTION_DND_KEY) === "1";
  } catch {
    return false;
  }
}

export function writeAttentionMuted(muted: boolean): void {
  try {
    globalThis.localStorage?.setItem(ATTENTION_DND_KEY, muted ? "1" : "0");
  } catch {
    // A denied storage write only means DND does not survive the session.
  }
}

/** Merge the push/pull diagnostic views exactly like the Problems panel. */
export function mergedDiagnostics(
  push: DiagnosticsState,
  pull: DiagnosticsState,
): DiagnosticsState {
  const paths = new Set([...Object.keys(push), ...Object.keys(pull)]);
  const merged: Record<string, ReturnType<typeof mergeDiagnosticSets>> = {};
  for (const path of paths) {
    const document = mergeDiagnosticSets(push[path], pull[path], path);
    if (document !== undefined) {
      merged[path] = document;
    }
  }
  return merged as DiagnosticsState;
}

export interface AttentionInput {
  jobs: readonly JobView[];
  sessions: readonly AgentSessionView[];
  diagnostics: DiagnosticsState;
}

const SEVERITY_RANK: Record<AttentionItem["severity"], number> = {
  "needs-you": 0,
  failure: 1,
  warning: 2,
};

export function buildAttentionItems(input: AttentionInput): AttentionItem[] {
  const items: AttentionItem[] = [];
  for (const session of input.sessions) {
    if (session.pending_permissions.length === 0) {
      continue;
    }
    items.push({
      id: `agent:${session.id}`,
      source: "agent",
      severity: "needs-you",
      title: `${session.harness} needs approval`,
      detail:
        session.pending_permissions.length === 1
          ? "One permission request is waiting."
          : `${session.pending_permissions.length} permission requests are waiting.`,
      command: "activity.agents",
      action: "Review",
    });
  }
  for (const job of input.jobs) {
    if (job.phase !== "failed" && job.phase !== "interrupted") {
      continue;
    }
    items.push({
      id: `job:${job.id}`,
      source: "job",
      severity: "failure",
      title: `${job.label ?? job.kind} ${job.phase}`,
      detail: job.error ?? `Exit ${job.exit_code ?? "unknown"}; open the job log for details.`,
      command: "activity.jobs",
      action: "Open job",
    });
  }
  const counts = diagnosticsSummary(input.diagnostics);
  if (counts.total > 0) {
    items.push({
      id: "problems:workspace",
      source: "problems",
      severity: counts.errors > 0 ? "failure" : "warning",
      title:
        counts.errors > 0
          ? `${counts.errors} error${counts.errors === 1 ? "" : "s"}`
          : `${counts.warnings} warning${counts.warnings === 1 ? "" : "s"}`,
      detail: "Language-server diagnostics in the active workspace.",
      command: "activity.problems",
      action: "Open Problems",
    });
  }
  return items.sort(
    (left, right) =>
      SEVERITY_RANK[left.severity] - SEVERITY_RANK[right.severity] ||
      left.id.localeCompare(right.id),
  );
}

export function attentionSourceCount(
  items: readonly AttentionItem[],
  source: AttentionSource,
): number {
  return items.filter((item) => item.source === source).length;
}
