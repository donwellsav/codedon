import { describe, expect, it } from "vitest";

import {
  checkStatus,
  checkSummaryLine,
  latestProjectTest,
  positionLabel,
  problemCounts,
  problemsByFile,
  problemsOf,
  projectChecks,
  projectTestLine,
} from "../checks";
import type { CheckResultView } from "../api/generated/CheckResultView";

function check(overrides: Partial<CheckResultView> = {}): CheckResultView {
  return {
    schema: "check-result/1",
    id: "check-1",
    kind: "check",
    status: "fail",
    duration_ms: 42,
    diagnostics: [],
    summary: { errors: 0, warnings: 0, ran: true },
    output_sha256: "0".repeat(64),
    output_tail: "",
    truncated: false,
    timeout_s: 600,
    cached: false,
    command_args: ["cargo", "check"],
    cwd: ".",
    finished_at: "2026-12-02T11:41:42.123Z",
    ...overrides,
  };
}

const TWO_FILES = check({
  diagnostics: [
    {
      path: "src/main.rs",
      line: 7,
      column: 9,
      level: "error",
      message: "mismatched types",
      code: "E0308",
    },
    {
      path: "src/main.rs",
      line: 2,
      column: 1,
      level: "warning",
      message: "unused import",
      code: "unused_imports",
    },
    {
      path: "src/lib.rs",
      line: 1,
      column: 1,
      level: "error",
      message: "expected item",
    },
  ],
  summary: { errors: 2, warnings: 1, ran: true },
});

describe("the problems view-model", () => {
  it("groups by file and orders by position then severity", () => {
    const files = problemsByFile([TWO_FILES]);
    // Errors-first, then path order on a tie: lib.rs sorts before main.rs.
    expect(files.map((file) => file.path)).toEqual(["src/lib.rs", "src/main.rs"]);
    const main = files.find((file) => file.path === "src/main.rs")!;
    expect(main?.errors).toBe(1);
    expect(main?.warnings).toBe(1);
    expect(main?.problems.map((problem) => problem.line)).toEqual([2, 7]);
  });

  it("counts errors/warnings/files across checks, never a percentage", () => {
    expect(problemCounts([TWO_FILES])).toEqual({ errors: 2, warnings: 1, files: 2, checks: 1 });
  });

  it("keeps the engine's 1-based positions and code verbatim", () => {
    const rows = problemsOf(TWO_FILES);
    expect(positionLabel(rows.find((row) => row.code === "E0308")!)).toBe("src/main.rs:7:9");
    expect(rows.find((row) => row.code === "E0308")?.message).toBe("mismatched types");
  });

  it("labels the three closed check statuses and shows the cache flag", () => {
    expect(checkStatus("pass")).toEqual({ label: "Passed", tone: "ok" });
    expect(checkStatus("fail")).toEqual({ label: "Failed", tone: "fail" });
    expect(checkStatus("error")).toEqual({ label: "Could not run", tone: "warn" });
    expect(checkStatus("exploded").label).toBe("Failed");
    expect(checkSummaryLine(check({ cached: true }))).toContain("cached");
  });
});

describe("the project test view-model", () => {
  const projectTest = check({
    id: "check-project-test",
    kind: "test",
    status: "pass",
    cwd: "b8-app",
    command_args: ["cargo", "test", "--message-format=json"],
    finished_at: "2026-12-03T09:00:00.000Z",
  });
  const rootCheck = check({ id: "check-root", kind: "test", cwd: "." });
  const siblingProject = check({ id: "check-other", kind: "test", cwd: "other-app" });

  it("matches only the project's own directory (exact or below it)", () => {
    const nested = check({ id: "check-nested", kind: "test", cwd: "b8-app/crates/x" });
    expect(projectChecks([rootCheck, projectTest, siblingProject, nested], "b8-app")).toEqual([
      projectTest,
      nested,
    ]);
    // Windows separators are normalized before matching.
    const windows = check({ cwd: "b8-app\\crates\\x" });
    expect(projectChecks([windows], "b8-app")).toEqual([windows]);
  });

  it("picks the newest test, never a check of another kind", () => {
    const buildCheck = check({ id: "check-build", kind: "check", cwd: "b8-app" });
    expect(latestProjectTest([buildCheck, projectTest], "b8-app")).toEqual(projectTest);
    expect(latestProjectTest([buildCheck], "b8-app")).toBeUndefined();
    expect(latestProjectTest([projectTest], "unnamed")).toBeUndefined();
  });

  it("states not-run and the engine's own status, with no invented pass", () => {
    expect(projectTestLine(undefined)).toContain("not run");
    expect(projectTestLine(projectTest)).toContain("Passed");
    expect(projectTestLine(projectTest)).toContain("check check-project-test");
    expect(projectTestLine(check({ kind: "test", status: "fail" }))).toContain("Failed");
    expect(projectTestLine(check({ kind: "test", status: "error" }))).toContain("Could not run");
  });
});
