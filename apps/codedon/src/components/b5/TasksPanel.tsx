/**
 * The Tasks panel (phase B5): detection → picker → run → bounded log tail, plus the dock's Output
 * tail.
 *
 * Every fact is the engine's: the task list is `GET /v1/tasks`, the run is `POST /v1/tasks/run`
 * (a durable job), the log comes from `GET /v1/jobs/{id}/log`. The panel never composes a command
 * string — the argument line is split into argv values locally by `parseTaskArgs`, and the engine
 * re-detects and re-validates the task before it submits anything.
 */
import type { JSX } from "react";
import { useEffect, useMemo, useState } from "react";
import { Button } from "react-aria-components";

import type { TaskView } from "../../lib/api/generated/TaskView";
import {
  filterTasks,
  groupTasks,
  parseTaskArgs,
  taskActionState,
  taskCommandPreview,
  taskKindLabel,
  taskRunRequest,
} from "../../lib/model/b5";
import { useCommandClient, useShellDispatch } from "../useShell";
import { usePolled, useRootId, Badge } from "../b3/common";
import "./b5.css";

const LOG_POLL_MS = 1000;
const TASK_POLL_MS = 15_000;

/** Which task the picker shows, filtered and grouped; selection survives a refresh by id. */
function visibleTasks(tasks: readonly TaskView[], query: string): TaskView[] {
  return filterTasks(tasks, query);
}

export function TasksPanel(props: { inDock?: boolean }): JSX.Element {
  const client = useCommandClient();
  const root = useRootId();
  const dispatch = useShellDispatch();
  const [query, setQuery] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [argsText, setArgsText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [startedJob, setStartedJob] = useState<string | null>(null);
  const [log, setLog] = useState("");
  const [logOffset, setLogOffset] = useState(0);
  const [busy, setBusy] = useState(false);

  const list = usePolled(
    async () => (root === null ? null : client.tasksList({ root })),
    TASK_POLL_MS,
    [root],
  );
  const tasks = useMemo(() => list.data?.tasks ?? [], [list.data]);
  const groups = useMemo(() => groupTasks(visibleTasks(tasks, query)), [tasks, query]);
  const selected = tasks.find((task) => task.id === selectedId) ?? null;
  const action = taskActionState(selected, root);

  // The started job's log tail: one bounded chunk per poll, from the last byte offset.
  useEffect(() => {
    if (startedJob === null) {
      return;
    }
    let cancelled = false;
    async function poll(): Promise<void> {
      try {
        const chunk = await client.jobLog(startedJob as string, {
          offset: logOffset,
          max: 65_536,
        });
        if (cancelled) {
          return;
        }
        setLog((current) => (current + chunk.data).slice(-256 * 1024));
        setLogOffset(chunk.next_offset);
      } catch {
        // The log may not exist yet; the next poll picks it up.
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
  }, [startedJob, logOffset, client]);

  async function run(): Promise<void> {
    if (root === null || selected === null) {
      return;
    }
    const { request, error: validationError } = taskRunRequest(root, selected, argsText);
    if (validationError !== null || request === null) {
      setError(validationError);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const response = await client.taskRun(request);
      setStartedJob(response.job.id);
      setLog("");
      setLogOffset(0);
      dispatch({
        type: "announce",
        text: `Task ${response.task.label} started as job ${response.job.id} (${response.job.phase}).`,
      });
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }

  const heading = props.inDock === true ? "h3" : "h1";

  return (
    <section className="cd-b5" aria-label="Tasks">
      <div className="cd-b5-head">
        {heading === "h1" ? (
          <h1 className="cd-b5-title">Tasks</h1>
        ) : (
          <h3 className="cd-b5-title">Tasks</h3>
        )}
        <span className="cd-b5-muted">
          {root === null
            ? "no workspace open"
            : `${tasks.length} detected task(s) in ${list.data?.root_name ?? "the workspace"}`}
        </span>
      </div>
      <div className="cd-b5-toolbar">
        <label className="cd-b5-field" style={{ flexDirection: "row", alignItems: "center" }}>
          <span>Filter tasks</span>
          <input
            type="search"
            value={query}
            placeholder="check, test, build…"
            onChange={(event) => {
              setQuery(event.target.value);
            }}
          />
        </label>
        <Button
          className="cd-b5-refresh"
          onPress={() => {
            list.reload();
          }}
        >
          Refresh
        </Button>
        {list.error !== null ? <span className="cd-b5-error">{list.error}</span> : null}
      </div>
      <div className="cd-b5-panes">
        <div className="cd-b5-pane" role="region" aria-label="Task picker">
          {root === null ? (
            <p className="cd-b5-muted">Open or register a workspace to detect its tasks.</p>
          ) : tasks.length === 0 && !list.loading ? (
            <p className="cd-b5-muted">
              No task was detected here. Detection reads manifests only (Cargo.toml, package.json,
              pyproject.toml, Makefile, justfile, .codedon/tasks.json).
            </p>
          ) : (
            groups.map((group) => (
              <section key={group.kind} aria-label={`${group.label} tasks`}>
                <h4 className="cd-b5-group-title">{group.label}</h4>
                <ul className="cd-b5-list">
                  {group.tasks.map((task) => (
                    <li key={task.id}>
                      <Button
                        aria-pressed={task.id === selectedId}
                        onPress={() => {
                          setSelectedId(task.id);
                          setArgsText("");
                          setError(null);
                        }}
                      >
                        <span>{task.label}</span>
                        <code className="cd-b5-muted">{task.id}</code>
                      </Button>
                    </li>
                  ))}
                </ul>
              </section>
            ))
          )}
          {(list.data?.warnings ?? []).length > 0 ? (
            <div role="region" aria-label="Detection warnings">
              <h4 className="cd-b5-group-title">Warnings</h4>
              <ul className="cd-b5-notes">
                {(list.data?.warnings ?? []).map((warning) => (
                  <li key={warning}>{warning}</li>
                ))}
              </ul>
            </div>
          ) : null}
        </div>
        <div className="cd-b5-pane" role="region" aria-label="Task">
          {selected === null ? (
            <p className="cd-b5-muted">Pick a task to see its argv and run it.</p>
          ) : (
            <section aria-label="Task detail">
              <h3>
                {selected.label} <Badge tone="info" label={taskKindLabel(selected.kind)} />
              </h3>
              <dl className="cd-b5-facts">
                <dt>Id</dt>
                <dd>
                  <code>{selected.id}</code>
                </dd>
                <dt>Command</dt>
                <dd>
                  <code>{taskCommandPreview(selected)}</code>
                </dd>
                <dt>Cwd</dt>
                <dd>{selected.cwd === "" ? "(workspace root)" : selected.cwd}</dd>
                <dt>Detected from</dt>
                <dd>{selected.detected_from.join(", ")}</dd>
                {selected.description === undefined || selected.description === null ? null : (
                  <>
                    <dt>Description</dt>
                    <dd>{selected.description}</dd>
                  </>
                )}
              </dl>
              <div className="cd-b5-form" style={{ marginTop: 8 }}>
                {selected.needs_args ? (
                  <label className="cd-b5-field">
                    <span>Arguments (one line; each value is one argv entry)</span>
                    <input
                      type="text"
                      value={argsText}
                      placeholder='--flag "two words"'
                      onChange={(event) => {
                        setArgsText(event.target.value);
                      }}
                    />
                  </label>
                ) : (
                  <p className="cd-b5-muted">
                    This task takes no arguments. A task that declares parameters (just recipes,
                    custom tasks) shows the argument field.
                  </p>
                )}
                <div className="cd-b5-actions">
                  <Button isDisabled={!action.enabled || busy} onPress={() => void run()}>
                    Run task
                  </Button>
                  {action.reason === null ? null : (
                    <span className="cd-b5-muted">{action.reason}</span>
                  )}
                </div>
                {argsText.trim() !== "" ? (
                  <p className="cd-b5-muted" aria-label="Argument preview">
                    {parseTaskArgs(argsText).error ??
                      `${parseTaskArgs(argsText).args.length} argument value(s), sent as argv`}
                  </p>
                ) : null}
                {error === null ? null : <p className="cd-b5-error">{error}</p>}
              </div>
              {startedJob === null ? null : (
                <section aria-label="Task job">
                  <h4 className="cd-b5-group-title">Job {startedJob}</h4>
                  <pre className="cd-b5-pre" aria-label="Task log">
                    {log === "" ? "(no output yet)" : log}
                  </pre>
                </section>
              )}
            </section>
          )}
        </div>
      </div>
    </section>
  );
}

/** The dock's Output tab: the most recent durable job's bounded log tail. */
export function OutputPanel(): JSX.Element {
  const client = useCommandClient();
  const jobs = usePolled(() => client.jobsList({ limit: 10 }), 2000, []);
  const latest = jobs.data?.jobs[0] ?? null;
  const [log, setLog] = useState("");
  const [offset, setOffset] = useState(0);
  const [jobId, setJobId] = useState<string | null>(null);

  useEffect(() => {
    if (latest === null) {
      return;
    }
    if (latest.id !== jobId) {
      setJobId(latest.id);
      setLog("");
      setOffset(0);
      return;
    }
    let cancelled = false;
    const job = latest;
    async function poll(): Promise<void> {
      try {
        const chunk = await client.jobLog(job.id, { offset, max: 65_536 });
        if (cancelled) {
          return;
        }
        setLog((current) => (current + chunk.data).slice(-256 * 1024));
        setOffset(chunk.next_offset);
      } catch {
        // No log yet.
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
  }, [latest, jobId, offset, client]);

  return (
    <div className="cd-b5-dock-panel-inner">
      <div className="cd-b5-dock-head">
        <h3 className="cd-b5-title">Output</h3>
        {latest === null ? (
          <span className="cd-b5-muted">no durable job yet</span>
        ) : (
          <span className="cd-b5-muted">
            {latest.kind} · {latest.phase} · {latest.id}
          </span>
        )}
      </div>
      <pre className="cd-b5-pre cd-b5-output" aria-label="Output log">
        {log === "" ? "(no output yet — start a task or a tool action)" : log}
      </pre>
    </div>
  );
}
