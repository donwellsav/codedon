import { describe, expect, it } from "vitest";

import {
  appendLog,
  argvPreview,
  canCancel,
  detailFacts,
  filterJobs,
  isKnownPhase,
  jobRow,
  jobRows,
  liveCount,
  logTail,
  phaseLabel,
  phaseTone,
} from "../jobs";
import type { JobView } from "../api/generated/JobView";

function job(overrides: Partial<JobView> = {}): JobView {
  return {
    id: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f9",
    kind: "check",
    phase: "running",
    cancel_requested: false,
    argv: ["cargo", "check"],
    argv_redacted: false,
    env_names: ["CARGO_TERM_COLOR"],
    created_at: "2026-12-02T11:41:42.123Z",
    retryable: true,
    log: {
      path: "C:/data/logs/jobs/job.log",
      bytes: 1024,
      truncated: false,
    },
    ...overrides,
  };
}

describe("the job view-model", () => {
  it("keeps the engine's phase vocabulary and never guesses an unknown one", () => {
    for (const phase of ["queued", "running", "succeeded", "failed", "cancelled", "interrupted"]) {
      expect(isKnownPhase(phase)).toBe(true);
      expect(phaseLabel(phase)).not.toBe(phase);
    }
    expect(isKnownPhase("exploded")).toBe(false);
    expect(phaseLabel("exploded")).toBe("exploded");
    expect(phaseTone("exploded")).toBe("muted");
    expect(phaseTone("running")).toBe("live");
  });

  it("projects a row with the server's retry/redaction decisions intact", () => {
    const row = jobRow(job({ argv_redacted: true, retryable: false, retry_refusal: "redacted" }));
    expect(row.label).toContain("check");
    expect(row.argvRedacted).toBe(true);
    expect(row.retryable).toBe(false);
    expect(row.retryRefusal).toBe("redacted");
    expect(argvPreview(row)).toBe("cargo check (redacted)");
  });

  it("only offers cancel while the engine would accept it", () => {
    expect(canCancel("running", false)).toBe(true);
    expect(canCancel("queued", false)).toBe(true);
    expect(canCancel("running", true)).toBe(false);
    expect(canCancel("succeeded", false)).toBe(false);
  });

  it("counts live rows and filters by phase", () => {
    const rows = jobRows([
      job({ id: "job-1", phase: "running" }),
      job({ id: "job-2", phase: "queued" }),
      job({ id: "job-3", phase: "failed" }),
    ]);
    expect(liveCount(rows)).toBe(2);
    expect(filterJobs(rows, "all")).toHaveLength(3);
    expect(filterJobs(rows, "queued").map((row) => row.id)).toEqual(["job-2"]);
  });

  it("derives the fact table from the row, including an absent phase detail", () => {
    const rendered = detailFacts(jobRow(job({ exit_code: 101, error: "exit code 101" })));
    const labels = rendered.map((fact) => fact.label);
    expect(labels).toContain("Exit code");
    expect(labels).toContain("Error");
    expect(rendered.find((fact) => fact.label === "Exit code")?.value).toBe("101");
  });

  it("appends log chunks by byte offset and keeps a bounded tail", () => {
    const first = appendLog("", { data: "[stdout] he", next_offset: 11, eof: false });
    expect(first.nextOffset).toBe(11);
    const second = appendLog(first.text, { data: "llo\n", next_offset: 16, eof: true });
    expect(second.text).toBe("[stdout] hello\n");
    expect(second.eof).toBe(true);
    const bounded = appendLog(
      "x".repeat(20),
      { data: "y".repeat(20), next_offset: 40, eof: true },
      10,
    );
    expect(bounded.text).toHaveLength(10);
    expect(bounded.text).toBe("y".repeat(10));
  });

  it("tails the log by lines without inventing content", () => {
    expect(logTail("")).toEqual([]);
    expect(logTail("a\nb\nc\n", 2)).toEqual(["b", "c"]);
    expect(logTail("a\nb\nc", 10)).toEqual(["a", "b", "c"]);
  });
});
