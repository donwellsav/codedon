/**
 * The Problems panel (phases B3 + B8.5): one list that merges the engine's `cargo check` diagnostics
 * with the language server's `lsp.diagnostics` batches.
 *
 * The old IDE's bottom-dock Problems is the model: every row names its **source** and severity, the
 * two filters are independent, stale LSP batches are never navigated as if current, and every row
 * navigates to its `path:line:column` in the editor (the engine's UTF-16 positions are 0-based; the
 * row shows 1-based like a compiler). Check diagnostics keep their 30 s cache and cap from the
 * engine; the LSP rows are the shell's applied event state, so the panel never invents a diagnostic.
 */
import type { JSX } from "react";
import { useCallback, useMemo, useState } from "react";

import {
  checkStatus,
  checkSummaryLine,
  problemsOf,
  type ProblemRow as CheckRow,
} from "../../lib/model/checks";
import {
  DEFAULT_PROBLEM_FILTERS,
  checkProblemRows,
  filterProblems,
  lspProblemRows,
  mergeDiagnosticSets,
  problemCounts,
  problemPosition,
  type ProblemFilters,
  type ProblemRow,
} from "../../lib/lsp/model";
import { useCommandClient, useShellController, useShellState } from "../useShell";
import { Badge, usePolled, useRootId } from "./common";

export function ProblemsView({ inDock = false }: { inDock?: boolean }): JSX.Element {
  const client = useCommandClient();
  const state = useShellState();
  const controller = useShellController();
  const root = useRootId();
  const [kind, setKind] = useState<"check" | "test" | "clippy">("check");
  const [starting, setStarting] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [filters, setFilters] = useState<ProblemFilters>({ ...DEFAULT_PROBLEM_FILTERS });

  const checks = usePolled(
    () => client.checksList(root === null ? { limit: 50 } : { root, limit: 50 }),
    4000,
    [root],
  );
  const lspServers = usePolled(
    () =>
      root === null
        ? Promise.resolve(null)
        : client.lspServers({ workspace: root }).catch(() => null),
    10_000,
    [root],
  );
  const records = checks.data?.checks ?? [];
  const checkRows = useMemo(
    () =>
      checkProblemRows(
        records
          .flatMap((record) => problemsOf(record))
          .map((row: CheckRow) => ({
            file: row.path,
            line: row.line,
            column: row.column,
            level: row.level,
            message: row.message,
            code: row.code,
          })),
      ),
    [records],
  );
  const lspRows = useMemo(() => {
    // Push and pull diagnostics are two views of one document set: merge per path (a pull-capable
    // server's rows win, duplicate push rows are dropped) so the panel never shows one problem twice.
    const paths = new Set([
      ...Object.keys(state.lspDiagnostics),
      ...Object.keys(state.lspPullDiagnostics),
    ]);
    const rows: ProblemRow[] = [];
    for (const path of paths) {
      const merged = mergeDiagnosticSets(
        state.lspDiagnostics[path],
        state.lspPullDiagnostics[path],
        path,
      );
      if (merged !== undefined) {
        rows.push(...lspProblemRows({ [path]: merged }));
      }
    }
    return rows;
  }, [state.lspDiagnostics, state.lspPullDiagnostics]);
  const merged = useMemo(() => [...lspRows, ...checkRows], [lspRows, checkRows]);
  const visible = useMemo(() => filterProblems(merged, filters), [merged, filters]);
  const counts = useMemo(() => problemCounts(merged), [merged]);
  const latest = records[0] ?? null;
  const servers = lspServers.data?.servers ?? [];

  const run = useCallback(async () => {
    if (root === null) {
      setActionError("No workspace is open; open a workspace first.");
      return;
    }
    setStarting(true);
    setActionError(null);
    setNote(null);
    try {
      const started = await client.checksStart({ root, kind, refresh: false });
      setNote(`Check ${started.check} started as job ${started.job}.`);
      checks.reload();
    } catch (failure) {
      setActionError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setStarting(false);
    }
  }, [client, root, kind, checks]);

  return (
    <div className="cd-b3" role="region" aria-label="Problems" data-dock={inDock}>
      <header className="cd-b3-head">
        <h1 className="cd-b3-title">Problems</h1>
        <span className="cd-b3-row-sub" data-testid="problems-counts">
          {counts.files} file(s) · {counts.errors} error(s) · {counts.warnings} warning(s) ·{" "}
          {counts.lsp} LSP · {counts.check} check
        </span>
      </header>

      <div className="cd-b3-toolbar" role="group" aria-label="Problem filters and check controls">
        <label className="cd-checkbox-row">
          Source
          <select
            className="cd-input"
            aria-label="Filter by source"
            value={filters.source}
            onChange={(event) => {
              const value = event.target.value;
              setFilters((previous) => ({
                ...previous,
                source: value === "lsp" || value === "check" ? value : "all",
              }));
            }}
          >
            <option value="all">all</option>
            <option value="lsp">LSP</option>
            <option value="check">check</option>
          </select>
        </label>
        <label className="cd-checkbox-row">
          Severity
          <select
            className="cd-input"
            aria-label="Filter by severity"
            value={filters.severity}
            onChange={(event) => {
              const value = event.target.value;
              setFilters((previous) => ({
                ...previous,
                severity:
                  value === "error" || value === "warning" || value === "info" || value === "hint"
                    ? value
                    : "all",
              }));
            }}
          >
            <option value="all">all</option>
            <option value="error">errors</option>
            <option value="warning">warnings</option>
            <option value="info">info</option>
            <option value="hint">hints</option>
          </select>
        </label>
        <button type="button" aria-pressed={kind === "check"} onClick={() => setKind("check")}>
          check
        </button>
        <button type="button" aria-pressed={kind === "test"} onClick={() => setKind("test")}>
          test
        </button>
        <button type="button" aria-pressed={kind === "clippy"} onClick={() => setKind("clippy")}>
          clippy
        </button>
        <button
          type="button"
          onClick={() => void run()}
          disabled={starting || root === null}
          title={root === null ? "Open a workspace first" : "Run the check as a durable job"}
        >
          Run check
        </button>
        <button type="button" onClick={checks.reload} disabled={checks.loading}>
          Refresh
        </button>
        {inDock ? null : (
          <button
            type="button"
            onClick={() => {
              // The dock tab is the same merged list (phase B8.5); opening it needs no new command.
              const dispatch = controller.dispatch;
              dispatch({ type: "bottom/set", panel: "problems" });
            }}
          >
            Open in dock
          </button>
        )}
      </div>

      <p className="cd-b3-row-sub" data-testid="lsp-servers">
        {root === null
          ? "No workspace."
          : servers.length === 0
            ? "No language server reported yet (install one to get LSP diagnostics)."
            : servers.map((server) => `${server.id} (${server.state})`).join(" · ")}
      </p>

      {checks.error !== null ? (
        <p className="cd-b3-error" role="alert">
          {checks.error}
        </p>
      ) : null}
      {actionError !== null ? (
        <p className="cd-b3-error" role="alert">
          {actionError}
        </p>
      ) : null}
      {note !== null ? <p className="cd-b3-row-sub">{note}</p> : null}

      <div className="cd-b3-panes">
        <section className="cd-b3-pane" aria-label="Diagnostics">
          <h2>Diagnostics</h2>
          {visible.length === 0 ? (
            <p className="cd-b3-empty" data-testid="problems-empty">
              No diagnostics. {latest === null ? "" : `The latest check is ${latest.status}.`}
              {merged.length > 0 ? " The current filters hide every row." : ""}
            </p>
          ) : (
            <ul className="cd-b3-list" aria-label="Diagnostics">
              {visible.map((row) => (
                <li key={`${row.source}-${row.path}-${row.line}-${row.column}-${row.message}`}>
                  <button
                    type="button"
                    className="cd-b3-problem cd-problem-row"
                    data-source={row.source}
                    data-severity={row.severity}
                    onClick={() => {
                      if (root === null) {
                        return;
                      }
                      void controller.openFileAt(root, row.path, row.line, row.column);
                    }}
                    title="Open this diagnostic in the editor"
                  >
                    <span className="cd-chip">{row.source}</span>
                    <span className="cd-chip">{row.severity}</span>
                    <span>{problemPosition(row)}</span>
                    {row.code === null ? null : <span className="cd-chip">{row.code}</span>}
                    <span>
                      {row.sourceName === null ? "" : `${row.sourceName}: `}
                      {row.message}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>

        <section className="cd-b3-pane" aria-label="Checks">
          <h2>Checks</h2>
          {records.length === 0 ? (
            <p className="cd-b3-empty">No check has finished yet. Run one to fill Problems.</p>
          ) : (
            <ul className="cd-b3-checks" aria-label="Check records">
              {records.map((record) => {
                const status = checkStatus(record.status);
                return (
                  <li key={record.id}>
                    <div className="cd-b3-row" aria-current={record.id === latest?.id}>
                      <span className="cd-b3-row-main">
                        <Badge tone={status.tone} label={status.label} /> {record.kind} ·{" "}
                        {record.cwd}
                      </span>
                      <span className="cd-b3-row-sub">{checkSummaryLine(record)}</span>
                    </div>
                  </li>
                );
              })}
            </ul>
          )}
        </section>
      </div>
    </div>
  );
}
