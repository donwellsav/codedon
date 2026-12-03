import { describe, expect, it } from "vitest";

import {
  definitionRow,
  denyAllowed,
  gateDecision,
  pendingGates,
  runProgress,
  runRow,
  runRows,
  runStatusLabel,
  stepPreview,
  stepResultSummary,
  runTone,
} from "../workflows";
import type { WorkflowDefinitionView } from "../api/generated/WorkflowDefinitionView";
import type { WorkflowRunView } from "../api/generated/WorkflowRunView";

function run(overrides: Partial<WorkflowRunView> = {}): WorkflowRunView {
  return {
    id: "run-1",
    workflow: "echo-gate",
    definition_sha256: "a".repeat(64),
    status: "awaiting_gate",
    inputs: { root: "workspace:test" },
    created_at: "2026-12-02T11:41:42.123Z",
    started_at: "2026-12-02T11:41:42.123Z",
    steps: [
      { id: "echo", status: "succeeded", exit_code: 0, produces: ["x"] },
      { id: "review", status: "awaiting_gate", produces: [] },
    ],
    gates: [
      {
        id: "gate-1",
        step: "review",
        status: "pending",
        prompt: "Continue?",
        definition_sha256: "a".repeat(64),
        inputs_sha256: "b".repeat(64),
        nonce: "n-1234567890",
        expires_at: "2026-12-03T11:41:42.123Z",
      },
    ],
    ...overrides,
  };
}

function definition(overrides: Partial<WorkflowDefinitionView> = {}): WorkflowDefinitionView {
  return {
    id: "echo-gate",
    name: "Echo and gate",
    source: "data-dir",
    valid: true,
    errors: [],
    inputs: [],
    steps: [
      { id: "echo", kind: "command", needs: [], optional: false, resume: "safe" },
      { id: "review", kind: "gate", needs: ["echo"], optional: false, resume: "restart" },
    ],
    outputs: [],
    ...overrides,
  };
}

describe("the workflows view-model", () => {
  it("maps the closed run statuses to labels and tones", () => {
    expect(runStatusLabel("awaiting_gate")).toBe("Awaiting gate");
    expect(runStatusLabel("nonsense")).toBe("nonsense");
    expect(runTone("succeeded")).toBe("ok");
    expect(runTone("failed")).toBe("fail");
    expect(runTone("awaiting_gate")).toBe("warn");
  });

  it("shows a pending gate as decidable and binds it to both hashes and the nonce", () => {
    const row = runRow(run());
    expect(row.statusLabel).toBe("Awaiting gate");
    const gates = pendingGates(row);
    expect(gates).toHaveLength(1);
    expect(gates[0]?.decidable).toBe(true);
    expect(gates[0]?.binding).toContain("aaaaaaaaaaaa");
    expect(gates[0]?.binding).toContain("n-123456");
    expect(gates[0]?.action).toBeNull();
  });

  it("counts settled steps instead of rendering a percentage", () => {
    const row = runRow(run());
    expect(runProgress(row)).toBe("1 of 2 steps settled");
    expect(runProgress(row)).not.toContain("%");
  });

  it("maps step statuses with their labels, and never drops the exit code", () => {
    const row = runRow(run());
    expect(row.steps[0]?.label).toBe("Succeeded");
    expect(row.steps[0]?.exitCode).toBe(0);
    expect(row.steps[0]?.produces).toEqual(["x"]);
    expect(row.steps[1]?.tone).toBe("warn");
  });

  it("projects a definition's invalid errors and pre-run step preview", () => {
    const row = definitionRow(
      definition({
        valid: false,
        errors: [{ code: "duplicate_id", message: "two steps share an id" }],
      }),
    );
    expect(row.valid).toBe(false);
    expect(row.errors[0]).toContain("duplicate_id");
    expect(stepPreview(definition())).toEqual(["echo: command", "review: gate (after echo)"]);
  });

  it("requires a deny reason and sends exactly what the operator typed", () => {
    expect(denyAllowed(false, "  ")).toBe(false);
    expect(denyAllowed(false, "not ready")).toBe(true);
    expect(denyAllowed(true, "")).toBe(true);
    expect(gateDecision(true, "ignored")).toEqual({ approve: true });
    expect(gateDecision(false, " not ready ")).toEqual({ approve: false, note: "not ready" });
  });

  it("projects a page of runs", () => {
    expect(runRows([run(), run({ id: "run-2", status: "succeeded" })])).toHaveLength(2);
  });

  it("renders an executed receipt.seal result instead of a dead skip", () => {
    const summary = stepResultSummary({
      route: "receipt.seal",
      receipt_id: "rcpt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      state: "sealed",
      sealed_digest: "a".repeat(64),
      verdict: "verified",
      signing: { signed: true, key_id: "f965df3c0ef082b2", signature_valid: true },
      dsse: { signed: true, digest: "b".repeat(64) },
      idempotent: false,
    });
    expect(summary).toContain("new rcpt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6 sealed");
    expect(summary).toContain("verified");
    expect(summary).toContain("signed with f965df3c");
    expect(summary).toContain("aaaaaaaaaaaa…");
    // A replayed seal says the receipt was reused, not re-created.
    expect(
      stepResultSummary({
        route: "receipt.seal",
        receipt_id: "rcpt_x",
        sealed_digest: "a".repeat(64),
        verdict: "unverified",
        signing: { signed: true },
        idempotent: true,
      }),
    ).toContain("reused rcpt_x sealed");
  });

  it("renders the exact library.verify counts, and FAILED when it failed", () => {
    expect(
      stepResultSummary({
        route: "library.verify",
        ok: true,
        entries: 1,
        files: 2,
        problem_count: 0,
      }),
    ).toBe("library verified · 1 entries · 2 files · 0 problem(s)");
    expect(
      stepResultSummary({
        route: "library.verify",
        ok: false,
        entries: 3,
        files: 0,
        problem_count: 2,
      }),
    ).toContain("library FAILED");
  });

  it("renders a typed refusal code and never hides a result", () => {
    expect(stepResultSummary({ refused: true, code: "receipt_inputs_missing" })).toBe(
      "refused: receipt_inputs_missing",
    );
    expect(stepResultSummary(null)).toBeNull();
    expect(stepResultSummary(undefined)).toBeNull();
    expect(stepResultSummary({ exit_code: 0, job: "job-1" })).toContain("job-1");
    // A long non-route result is bounded, never dropped.
    const long = stepResultSummary({ detail: "x".repeat(500) });
    expect(long).not.toBeNull();
    expect((long ?? "").length).toBeLessThanOrEqual(160);
  });

  it("carries the result summary through a run row's steps", () => {
    const row = runRow(
      run({
        status: "succeeded",
        steps: [
          {
            id: "seal",
            status: "succeeded",
            produces: [],
            result: {
              route: "receipt.seal",
              receipt_id: "rcpt_x",
              sealed_digest: "c".repeat(64),
              verdict: "unverified",
              signing: { signed: true, key_id: "abc12345" },
              idempotent: false,
            },
          },
          { id: "review", status: "succeeded", produces: [] },
        ],
        gates: [],
      }),
    );
    expect(row.steps[0]?.resultSummary).toContain("rcpt_x sealed");
    expect(row.steps[1]?.resultSummary).toBeNull();
  });
});
