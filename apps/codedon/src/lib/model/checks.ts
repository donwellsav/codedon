/**
 * The Problems panel's view-model: `check-result/1` diagnostics grouped the way a compiler user
 * reads them — by file, counted, with 1-based positions as the engine sends them.
 *
 * The engine owns parsing (rustc's JSON), dedupe and the 1,200 cap; this module only sorts and
 * counts. It never re-derives a status: `status` is the engine's `pass|fail|error`.
 */
import type { CheckDiagnosticView } from "../api/generated/CheckDiagnosticView";
import type { CheckResultView } from "../api/generated/CheckResultView";

/** One diagnostic flattened with its check. */
export interface ProblemRow {
  check: string;
  kind: string;
  status: string;
  path: string;
  line: number;
  column: number;
  endLine: number | null;
  endColumn: number | null;
  level: string;
  message: string;
  code: string | null;
}

/** One file's problems. */
export interface ProblemFile {
  path: string;
  problems: ProblemRow[];
  errors: number;
  warnings: number;
}

const LEVEL_ORDER: Record<string, number> = { error: 0, warning: 1, note: 2, help: 3 };

/** The status label + tone for a check (`pass|fail|error`). */
export function checkStatus(status: string): { label: string; tone: "ok" | "fail" | "warn" } {
  if (status === "pass") {
    return { label: "Passed", tone: "ok" };
  }
  if (status === "error") {
    return { label: "Could not run", tone: "warn" };
  }
  return { label: "Failed", tone: "fail" };
}

/** Flatten a check's diagnostics. */
export function problemsOf(check: CheckResultView): ProblemRow[] {
  return check.diagnostics.map((diagnostic: CheckDiagnosticView) => ({
    check: check.id,
    kind: check.kind,
    status: check.status,
    path: diagnostic.path,
    line: diagnostic.line,
    column: diagnostic.column,
    endLine: diagnostic.end_line ?? null,
    endColumn: diagnostic.end_column ?? null,
    level: diagnostic.level,
    message: diagnostic.message,
    code: diagnostic.code ?? null,
  }));
}

/** Group every check's problems by file, errors first inside a file. */
export function problemsByFile(checks: CheckResultView[]): ProblemFile[] {
  const files = new Map<string, ProblemRow[]>();
  for (const check of checks) {
    for (const problem of problemsOf(check)) {
      const rows = files.get(problem.path) ?? [];
      rows.push(problem);
      files.set(problem.path, rows);
    }
  }
  const grouped: ProblemFile[] = [];
  for (const [path, problems] of files) {
    problems.sort(
      (left, right) =>
        left.line - right.line ||
        left.column - right.column ||
        (LEVEL_ORDER[left.level] ?? 9) - (LEVEL_ORDER[right.level] ?? 9),
    );
    grouped.push({
      path,
      problems,
      errors: problems.filter((problem) => problem.level === "error").length,
      warnings: problems.filter((problem) => problem.level === "warning").length,
    });
  }
  grouped.sort((left, right) => right.errors - left.errors || left.path.localeCompare(right.path));
  return grouped;
}

/** Counted totals across every check (no percentages: only counts). */
export function problemCounts(checks: CheckResultView[]): {
  errors: number;
  warnings: number;
  files: number;
  checks: number;
} {
  let errors = 0;
  let warnings = 0;
  for (const check of checks) {
    for (const problem of check.diagnostics) {
      if (problem.level === "error") {
        errors += 1;
      } else if (problem.level === "warning") {
        warnings += 1;
      }
    }
  }
  return {
    errors,
    warnings,
    files: problemsByFile(checks).length,
    checks: checks.length,
  };
}

/** The one-line position label for a problem (`path:line:column`). */
export function positionLabel(problem: ProblemRow): string {
  return `${problem.path}:${problem.line}:${problem.column}`;
}

/** The summary sentence under a check row (counts, tail, cache). */
export function checkSummaryLine(check: CheckResultView): string {
  const status = checkStatus(check.status).label;
  const cached = check.cached ? " · cached" : "";
  return `${status} · ${check.summary.errors} error(s), ${check.summary.warnings} warning(s) · ${check.duration_ms} ms${cached}`;
}
