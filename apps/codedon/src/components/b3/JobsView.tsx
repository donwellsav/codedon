/**
 * The Jobs panel (phase B3): list → detail → bounded log tail, cancel and retry.
 *
 * The rows and every decision (cancel eligibility, retryability, the redaction fact) come from the
 * engine's `/v1/jobs` response; the panel polls the list while it is visible and the log while a
 * running job is selected. The log text is the engine's control-escaped text and is rendered
 * verbatim inside a `<pre>`: the client never interprets ANSI.
 */
import type { JSX } from "react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { Tab, TabList, TabPanel, Tabs } from "react-aria-components";

import type { JobLogQuery } from "../../lib/api/generated/JobLogQuery";
import type { JobView } from "../../lib/api/generated/JobView";
import {
  argvPreview,
  detailFacts,
  filterJobs,
  JOB_PHASES,
  jobRows,
  liveCount,
  logTail,
  phaseLabel,
} from "../../lib/model/jobs";
import { useCommandClient } from "../useShell";
import { Badge, usePolled } from "./common";

const LOG_POLL_MS = 1000;

export function JobsView(): JSX.Element {
  const client = useCommandClient();
  const [filter, setFilter] = useState<string>("all");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [logText, setLogText] = useState("");
  const [logOffset, setLogOffset] = useState(0);
  const [logEof, setLogEof] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const list = usePolled(() => client.jobsList({ limit: 100 }), 2000, []);
  const rows = useMemo(() => jobRows(list.data?.jobs ?? []), [list.data]);
  const filtered = useMemo(() => filterJobs(rows, filter), [rows, filter]);
  const selected = rows.find((row) => row.id === selectedId) ?? null;

  useEffect(() => {
    setLogText("");
    setLogOffset(0);
    setLogEof(false);
  }, [selectedId]);

  // Poll the selected job's log from the last byte offset (a bounded chunk per poll).
  useEffect(() => {
    if (selectedId === null) {
      return;
    }
    let cancelled = false;
    async function poll(): Promise<void> {
      const query: JobLogQuery = { offset: logOffset, max: 65_536 };
      try {
        const chunk = await client.jobLog(selectedId as string, query);
        if (cancelled) {
          return;
        }
        setLogText((current) => {
          const next = current + chunk.data;
          return next.length > 256 * 1024 ? next.slice(next.length - 256 * 1024) : next;
        });
        setLogOffset(chunk.next_offset);
        setLogEof(chunk.eof);
      } catch {
        // A log that is not there yet is not an error: the next poll picks it up.
      }
    }
    void poll();
    const timer = setInterval(() => {
      void poll();
    }, LOG_POLL_MS);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, [selectedId, logEof, client]);

  const act = useCallback(
    async (action: "cancel" | "retry") => {
      if (selectedId === null) {
        return;
      }
      setBusy(true);
      setActionError(null);
      try {
        if (action === "cancel") {
          await client.jobCancel(selectedId);
        } else {
          await client.jobRetry(selectedId);
        }
        list.reload();
      } catch (failure) {
        setActionError(failure instanceof Error ? failure.message : String(failure));
      } finally {
        setBusy(false);
      }
    },
    [client, selectedId, list],
  );

  const lines = logTail(logText, 500);

  return (
    <div className="cd-b3" role="region" aria-label="Jobs">
      <header className="cd-b3-head">
        <h1 className="cd-b3-title">Jobs</h1>
        <span className="cd-b3-row-sub">
          {liveCount(rows)} live · {rows.length} shown · every row is the engine&apos;s durable job
        </span>
      </header>

      <div className="cd-b3-toolbar" role="group" aria-label="Filter jobs by phase">
        {["all", ...JOB_PHASES].map((phase) => (
          <button
            key={phase}
            type="button"
            aria-pressed={filter === phase}
            onClick={() => {
              setFilter(phase);
            }}
          >
            {phase === "all" ? "All" : phaseLabel(phase)}
          </button>
        ))}
        <button type="button" onClick={list.reload} disabled={list.loading}>
          Refresh
        </button>
      </div>

      {list.error !== null ? (
        <p className="cd-b3-error" role="alert">
          {list.error}
        </p>
      ) : null}

      <div className="cd-b3-panes">
        <section className="cd-b3-pane" aria-label="Job list">
          <h2>Jobs</h2>
          {filtered.length === 0 ? (
            <p className="cd-b3-empty">
              No job matches this filter. Jobs appear here when a check or a workflow step runs.
            </p>
          ) : (
            <ul className="cd-b3-list" aria-label="Jobs">
              {filtered.map((row) => (
                <li key={row.id}>
                  <button
                    type="button"
                    className="cd-b3-row"
                    aria-current={row.id === selectedId}
                    onClick={() => {
                      setSelectedId(row.id);
                    }}
                  >
                    <span className="cd-b3-row-main">
                      <Badge tone={row.tone} label={row.phaseLabel} /> {row.label}
                    </span>
                    <span className="cd-b3-row-sub">
                      {row.kind}
                      {row.duration !== null ? ` · ${row.duration}` : ""}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>

        <section className="cd-b3-pane" aria-label="Job detail">
          <h2>Detail</h2>
          {selected === null ? (
            <p className="cd-b3-empty">Select a job to see its argv, limits and log.</p>
          ) : (
            <Tabs>
              <TabList aria-label="Job detail sections" className="cd-b3-toolbar">
                <Tab id="facts">Facts</Tab>
                <Tab id="log">Log</Tab>
              </TabList>
              <TabPanel id="facts">
                <dl className="cd-b3-facts">
                  {detailFacts(selected).map((fact) => (
                    <div key={fact.label} style={{ display: "contents" }}>
                      <dt>{fact.label}</dt>
                      <dd>{fact.value}</dd>
                    </div>
                  ))}
                </dl>
                <p className="cd-b3-row-sub">Argv: {argvPreview(selected)}</p>
                {selected.logTruncated ? (
                  <p className="cd-b3-row-sub">
                    The log reached its 500 KB cap; the file carries the truncation marker.
                  </p>
                ) : null}
                <div className="cd-b3-toolbar" role="group" aria-label="Job actions">
                  <button
                    type="button"
                    onClick={() => void act("cancel")}
                    disabled={busy || !selected.cancellable}
                    title={
                      selected.cancellable
                        ? "Ask the engine to cancel this job"
                        : "The engine would not accept a cancel for this job"
                    }
                  >
                    Cancel
                  </button>
                  <button
                    type="button"
                    onClick={() => void act("retry")}
                    disabled={busy || !selected.retryable}
                    title={selected.retryRefusal ?? "Submit a new job with the stored argv"}
                  >
                    Retry
                  </button>
                </div>
                {selected.retryRefusal !== null ? (
                  <p className="cd-b3-row-sub">Retry refused: {selected.retryRefusal}</p>
                ) : null}
                {actionError !== null ? (
                  <p className="cd-b3-error" role="alert">
                    {actionError}
                  </p>
                ) : null}
              </TabPanel>
              <TabPanel id="log">
                <pre className="cd-b3-log" aria-label="Job log">
                  {lines.length === 0 ? "No log output yet." : lines.join("\n")}
                </pre>
                <p className="cd-b3-row-sub">
                  {selected.logBytes} bytes · {logEof ? "end of file" : "polling"}
                </p>
              </TabPanel>
            </Tabs>
          )}
        </section>
      </div>
    </div>
  );
}

/** The job row type the panel feeds the shared badge (kept exported for the tests). */
export type { JobView };
