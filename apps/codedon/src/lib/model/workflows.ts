/**
 * The Workflows panel's view-model: definitions, run timelines and durable gates.
 *
 * The engine owns the machine; this module maps the wire's closed status strings to a timeline the
 * operator reads. A gate is shown with its binding (`definition_sha256` / `inputs_sha256` /
 * `nonce` / `action_sha256`), never as a prose "approved" flag: an approval exists only as the
 * durable decision row the engine returns.
 */
import type { WorkflowDefinitionView } from "../api/generated/WorkflowDefinitionView";
import type { WorkflowGateView } from "../api/generated/WorkflowGateView";
import type { WorkflowRunView } from "../api/generated/WorkflowRunView";
import type { WorkflowStepRunView } from "../api/generated/WorkflowStepRunView";

/** One definition row for the picker. */
export interface DefinitionRow {
  id: string;
  name: string;
  source: string;
  valid: boolean;
  steps: number;
  confirm: string | null;
  errors: string[];
}

/** One step in the run timeline. */
export interface StepRow {
  id: string;
  status: string;
  label: string;
  tone: "live" | "ok" | "fail" | "warn" | "muted";
  exitCode: number | null;
  note: string | null;
  produces: string[];
}

/** One gate row with the decision binding. */
export interface GateRow {
  id: string;
  step: string;
  status: string;
  label: string;
  prompt: string;
  binding: string;
  expires: string;
  note: string | null;
  action: string | null;
  decidable: boolean;
}

/** One run row for the list. */
export interface RunRow {
  id: string;
  workflow: string;
  status: string;
  statusLabel: string;
  tone: "live" | "ok" | "fail" | "warn" | "muted";
  created: string;
  durationMs: number | null;
  error: string | null;
  gates: GateRow[];
  steps: StepRow[];
  receiptPath: string | null;
}

const RUN_LABEL: Record<string, string> = {
  queued: "Queued",
  running: "Running",
  awaiting_gate: "Awaiting gate",
  succeeded: "Succeeded",
  failed: "Failed",
  cancelled: "Cancelled",
  interrupted: "Interrupted",
};

const RUN_TONE: Record<string, RunRow["tone"]> = {
  queued: "muted",
  running: "live",
  awaiting_gate: "warn",
  succeeded: "ok",
  failed: "fail",
  cancelled: "warn",
  interrupted: "warn",
};

const STEP_LABEL: Record<string, string> = {
  pending: "Pending",
  running: "Running",
  awaiting_gate: "Awaiting gate",
  succeeded: "Succeeded",
  failed: "Failed",
  skipped: "Skipped",
  cancelled: "Cancelled",
  interrupted: "Interrupted",
};

const STEP_TONE: Record<string, StepRow["tone"]> = {
  pending: "muted",
  running: "live",
  awaiting_gate: "warn",
  succeeded: "ok",
  failed: "fail",
  skipped: "warn",
  cancelled: "warn",
  interrupted: "warn",
};

/** The run status label (a value the client does not know is rendered raw). */
export function runStatusLabel(status: string): string {
  return RUN_LABEL[status] ?? status;
}

/** The run tone (always rendered with the label). */
export function runTone(status: string): RunRow["tone"] {
  return RUN_TONE[status] ?? "muted";
}

/** Project a definition row. */
export function definitionRow(definition: WorkflowDefinitionView): DefinitionRow {
  return {
    id: definition.id,
    name: definition.name,
    source: definition.source,
    valid: definition.valid,
    steps: definition.steps.length,
    confirm: definition.confirm ?? null,
    errors: definition.errors.map((error) => `${error.code}: ${error.message}`),
  };
}

/** Project definition rows. */
export function definitionRows(definitions: WorkflowDefinitionView[]): DefinitionRow[] {
  return definitions.map(definitionRow);
}

function stepRow(step: WorkflowStepRunView): StepRow {
  return {
    id: step.id,
    status: step.status,
    label: STEP_LABEL[step.status] ?? step.status,
    tone: STEP_TONE[step.status] ?? "muted",
    exitCode: step.exit_code ?? null,
    note: step.note ?? null,
    produces: [...step.produces],
  };
}

function gateRow(gate: WorkflowGateView): GateRow {
  return {
    id: gate.id,
    step: gate.step,
    status: gate.status,
    label:
      gate.status === "pending"
        ? "Awaiting your decision"
        : gate.status === "approved"
          ? "Approved"
          : gate.status === "denied"
            ? "Denied"
            : "Expired",
    prompt: gate.prompt,
    binding: `${gate.definition_sha256.slice(0, 12)}… / ${gate.inputs_sha256.slice(0, 12)}… / ${gate.nonce.slice(0, 8)}…`,
    expires: gate.expires_at,
    note: gate.note ?? null,
    action: gate.action_sha256 ?? null,
    decidable: gate.status === "pending",
  };
}

/** Project one run. */
export function runRow(run: WorkflowRunView): RunRow {
  const started = run.started_at ? Date.parse(run.started_at) : null;
  const finished = run.finished_at ? Date.parse(run.finished_at) : null;
  return {
    id: run.id,
    workflow: run.workflow,
    status: run.status,
    statusLabel: runStatusLabel(run.status),
    tone: runTone(run.status),
    created: run.created_at,
    durationMs: started !== null && finished !== null ? finished - started : null,
    error: run.error ?? null,
    gates: run.gates.map(gateRow),
    steps: run.steps.map(stepRow),
    receiptPath: run.receipt_path ?? null,
  };
}

/** Project runs. */
export function runRows(runs: WorkflowRunView[]): RunRow[] {
  return runs.map(runRow);
}

/** The gates a user can still decide. */
export function pendingGates(run: RunRow): GateRow[] {
  return run.gates.filter((gate) => gate.decidable);
}

/** The definition's step labels for the pre-run preview (kind + optional label). */
export function stepPreview(definition: WorkflowDefinitionView): string[] {
  return definition.steps.map((step) => {
    const needs = step.needs.length > 0 ? ` (after ${step.needs.join(", ")})` : "";
    const label = step.label ? ` — ${step.label}` : "";
    return `${step.id}: ${step.kind}${label}${needs}`;
  });
}

/** The run's progress as counted facts (never a percentage). */
export function runProgress(run: RunRow): string {
  const settled = run.steps.filter((step) =>
    ["succeeded", "failed", "skipped", "cancelled", "interrupted"].includes(step.status),
  ).length;
  return `${settled} of ${run.steps.length} steps settled`;
}

/** The gate decision request body the panel sends. */
export function gateDecision(approve: boolean, note: string): { approve: boolean; note?: string } {
  const trimmed = note.trim();
  return approve ? { approve: true } : { approve: false, note: trimmed };
}

/** Whether a deny may be submitted (the engine requires a reason). */
export function denyAllowed(approve: boolean, note: string): boolean {
  return approve || note.trim().length > 0;
}
