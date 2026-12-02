/**
 * The Problems panel (phase B3): run a cargo check as a durable job, then read the
 * `check-result/1` diagnostics grouped by file.
 *
 * The panel shows exactly what the engine parsed (1-based positions, the rustc code, the level);
 * it does not run cargo itself and does not re-derive a status. A check appears when it finishes:
 * the job is the live progress surface (`Jobs` panel).
 */
import type { JSX } from "react";
import { useCallback, useMemo, useState } from "react";

import {
  checkStatus,
  checkSummaryLine,
  positionLabel,
  problemCounts,
  problemsByFile,
} from "../../lib/model/checks";
import { useCommandClient } from "../useShell";
import { Badge, usePolled, useRootId } from "./common";

export function ProblemsView(): JSX.Element {
  const client = useCommandClient();
  const root = useRootId();
  const [kind, setKind] = useState<"check" | "test" | "clippy">("check");
  const [starting, setStarting] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);

  const checks = usePolled(
    () => client.checksList(root === null ? { limit: 50 } : { root, limit: 50 }),
    4000,
    [root],
  );
  const records = checks.data?.checks ?? [];
  const files = useMemo(() => problemsByFile(records), [records]);
  const counts = useMemo(() => problemCounts(records), [records]);
  const latest = records[0] ?? null;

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
    <div className="cd-b3" role="region" aria-label="Problems">
      <header className="cd-b3-head">
        <h1 className="cd-b3-title">Problems</h1>
        <span className="cd-b3-row-sub">
          {counts.files} file(s) · {counts.errors} error(s) · {counts.warnings} warning(s) ·{" "}
          {counts.checks} check(s)
        </span>
      </header>

      <div className="cd-b3-toolbar" role="group" aria-label="Check controls">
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
      </div>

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

        <section className="cd-b3-pane" aria-label="Diagnostics">
          <h2>Diagnostics</h2>
          {files.length === 0 ? (
            <p className="cd-b3-empty">
              No diagnostics. {latest === null ? "" : `The latest check is ${latest.status}.`}
            </p>
          ) : (
            <div className="cd-b3-problems">
              {files.map((file) => (
                <section key={file.path} className="cd-b3-file" aria-label={file.path}>
                  <h3>
                    {file.path}{" "}
                    <span className="cd-b3-row-sub">
                      ({file.errors} error(s), {file.warnings} warning(s))
                    </span>
                  </h3>
                  <ul className="cd-b3-list">
                    {file.problems.map((problem) => (
                      <li
                        key={`${problem.check}-${positionLabel(problem)}-${problem.message}`}
                        className="cd-b3-problem"
                      >
                        <span>{problem.level}</span>
                        <span>
                          {positionLabel(problem)}
                          {problem.code !== null ? ` [${problem.code}]` : ""} — {problem.message}
                        </span>
                      </li>
                    ))}
                  </ul>
                </section>
              ))}
            </div>
          )}
        </section>
      </div>
    </div>
  );
}
