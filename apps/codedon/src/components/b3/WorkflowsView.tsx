/**
 * The Workflows panel (phase B3): definitions, run timeline and the durable gate decision.
 *
 * Starting a run sends the file definition's id + the resolved root id (the engine validates the
 * DAG and input types). A gate is a decision bound to the run/step/definition/inputs/nonce hashes:
 * the panel shows the binding and sends `{approve, note?}`; a deny requires a reason because the
 * engine refuses one without it.
 */
import type { JSX } from "react";
import { useCallback, useEffect, useMemo, useState } from "react";

import {
  definitionRows,
  denyAllowed,
  gateDecision,
  pendingGates,
  runProgress,
  runRow,
  shortDigest,
  stepPreview,
} from "../../lib/model/workflows";
import { useCommandClient } from "../useShell";
import { Badge, usePolled, useRootId } from "./common";

const RUN_POLL_MS = 1500;

export function WorkflowsView(): JSX.Element {
  const client = useCommandClient();
  const root = useRootId();
  const [selectedDefinition, setSelectedDefinition] = useState<string | null>(null);
  const [selectedRun, setSelectedRun] = useState<string | null>(null);
  const [note, setNote] = useState("");
  const [actionError, setActionError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const definitions = usePolled(() => client.workflowsList(), 10_000, []);
  const runs = usePolled(() => client.workflowRuns({ limit: 50 }), RUN_POLL_MS, []);
  const definitionRowsList = useMemo(
    () => definitionRows(definitions.data?.definitions ?? []),
    [definitions.data],
  );
  const runRowsList = useMemo(() => (runs.data?.runs ?? []).map(runRow), [runs.data]);
  const definition = definitionRowsList.find((row) => row.id === selectedDefinition) ?? null;
  const run = runRowsList.find((row) => row.id === selectedRun) ?? null;
  const preview =
    definitions.data?.definitions.find((row) => row.id === selectedDefinition) ?? null;

  useEffect(() => {
    if (selectedRun === null && runRowsList.length > 0) {
      setSelectedRun(runRowsList[0]?.id ?? null);
    }
  }, [runRowsList, selectedRun]);

  const start = useCallback(async () => {
    if (definition === null) {
      return;
    }
    if (root === null) {
      setActionError("No workspace is open; the run needs a registered root.");
      return;
    }
    if (!definition.valid) {
      setActionError("This definition is invalid; the engine will not run it.");
      return;
    }
    setBusy(true);
    setActionError(null);
    try {
      const response = await client.workflowRun(definition.id, {
        root,
        inputs: {},
        confirmed: true,
      });
      setSelectedRun(response.run.id);
      runs.reload();
    } catch (failure) {
      setActionError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }, [client, definition, root, runs]);

  const decide = useCallback(
    async (gateId: string, approve: boolean) => {
      if (run === null) {
        return;
      }
      setBusy(true);
      setActionError(null);
      try {
        await client.workflowGateDecide(run.id, gateId, gateDecision(approve, note));
        setNote("");
        runs.reload();
      } catch (failure) {
        setActionError(failure instanceof Error ? failure.message : String(failure));
      } finally {
        setBusy(false);
      }
    },
    [client, run, note, runs],
  );

  const cancel = useCallback(async () => {
    if (run === null) {
      return;
    }
    setBusy(true);
    setActionError(null);
    try {
      await client.workflowRunCancel(run.id);
      runs.reload();
    } catch (failure) {
      setActionError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }, [client, run, runs]);

  return (
    <div className="cd-b3" role="region" aria-label="Workflows">
      <header className="cd-b3-head">
        <h1 className="cd-b3-title">Workflows</h1>
        <span className="cd-b3-row-sub">
          Definitions are files; a run is a record; a gate is durable engine state.
        </span>
      </header>

      <div className="cd-b3-toolbar" role="group" aria-label="Workflow controls">
        <button
          type="button"
          onClick={() => void start()}
          disabled={busy || definition === null || !definition.valid}
        >
          Run workflow
        </button>
        <button type="button" onClick={runs.reload} disabled={runs.loading}>
          Refresh
        </button>
        <button
          type="button"
          onClick={() => void cancel()}
          disabled={
            busy || run === null || !["running", "awaiting_gate", "queued"].includes(run.status)
          }
        >
          Cancel run
        </button>
      </div>

      {actionError !== null ? (
        <p className="cd-b3-error" role="alert">
          {actionError}
        </p>
      ) : null}

      <div className="cd-b3-panes cd-b3-wide-left">
        <section className="cd-b3-pane" aria-label="Workflow definitions and runs">
          <h2>Definitions</h2>
          {definitionRowsList.length === 0 ? (
            <p className="cd-b3-empty">
              No definition is installed under the engine&apos;s workflows/definitions directory.
            </p>
          ) : (
            <ul className="cd-b3-list" aria-label="Workflow definitions">
              {definitionRowsList.map((row) => (
                <li key={row.id}>
                  <button
                    type="button"
                    className="cd-b3-row"
                    aria-current={row.id === selectedDefinition}
                    onClick={() => {
                      setSelectedDefinition(row.id);
                    }}
                  >
                    <span className="cd-b3-row-main">
                      <Badge
                        tone={row.valid ? "ok" : "fail"}
                        label={row.valid ? "Valid" : "Invalid"}
                      />{" "}
                      {row.name} <span className="cd-b3-row-sub">({row.id})</span>
                    </span>
                    <span className="cd-b3-row-sub">
                      {row.steps} step(s) · {row.source}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          )}

          {definition !== null ? (
            <>
              <h2 style={{ marginTop: 10 }}>This definition</h2>
              {definition.errors.length > 0 ? (
                <ul className="cd-b3-list" aria-label="Definition errors">
                  {definition.errors.map((error) => (
                    <li key={error} className="cd-b3-error">
                      {error}
                    </li>
                  ))}
                </ul>
              ) : (
                <ul className="cd-b3-list" aria-label="Step preview">
                  {preview !== null
                    ? stepPreview(preview).map((line) => (
                        <li key={line} className="cd-b3-row-sub">
                          {line}
                        </li>
                      ))
                    : null}
                </ul>
              )}
              {definition.confirm !== null ? (
                <p className="cd-b3-row-sub">
                  Pre-run confirmation: {definition.confirm} (Run workflow sends it as confirmed).
                </p>
              ) : null}
            </>
          ) : null}

          <h2 style={{ marginTop: 10 }}>Runs</h2>
          {runRowsList.length === 0 ? (
            <p className="cd-b3-empty">No run yet.</p>
          ) : (
            <ul className="cd-b3-list" aria-label="Workflow runs">
              {runRowsList.map((row) => (
                <li key={row.id}>
                  <button
                    type="button"
                    className="cd-b3-row"
                    aria-current={row.id === selectedRun}
                    onClick={() => setSelectedRun(row.id)}
                  >
                    <span className="cd-b3-row-main">
                      <Badge tone={row.tone} label={row.statusLabel} /> {row.workflow}{" "}
                      <span className="cd-b3-row-sub">({row.id})</span>
                    </span>
                    <span className="cd-b3-row-sub">{runProgress(row)}</span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>

        <section className="cd-b3-pane" aria-label="Run detail">
          <h2>Run detail</h2>
          {run === null ? (
            <p className="cd-b3-empty">Select a run to see its steps and gates.</p>
          ) : (
            <>
              <dl className="cd-b3-facts">
                <dt>Status</dt>
                <dd>
                  <Badge tone={run.tone} label={run.statusLabel} />
                </dd>
                <dt>Progress</dt>
                <dd>{runProgress(run)}</dd>
                <dt>Started</dt>
                <dd>{run.created}</dd>
                <dt>Receipt</dt>
                <dd>{run.receiptPath ?? "not written (the run has not settled)"}</dd>
                {run.error !== null ? (
                  <>
                    <dt>Error</dt>
                    <dd>{run.error}</dd>
                  </>
                ) : null}
              </dl>

              <h2>Steps</h2>
              <ul className="cd-b3-list" aria-label="Run steps">
                {run.steps.map((step) => (
                  <li key={step.id} className="cd-b3-row">
                    <span className="cd-b3-row-main">
                      <Badge tone={step.tone} label={step.label} /> {step.id}
                    </span>
                    <span className="cd-b3-row-sub">
                      {step.exitCode !== null ? `exit ${step.exitCode}` : ""} {step.note ?? ""}
                    </span>
                    {step.resultSummary !== null ? (
                      <span className="cd-b3-row-sub" aria-label={`${step.id} result`}>
                        {step.resultSummary}
                      </span>
                    ) : null}
                    {step.evidence.length > 0 ? (
                      <ul className="cd-b3-list" aria-label={`${step.id} step evidence citations`}>
                        {step.evidence.map((citation) => (
                          <li key={citation.evidenceId} className="cd-b3-row-sub">
                            cites step {citation.step} → {citation.evidenceId} ({citation.tier},{" "}
                            {citation.executor}) · log {shortDigest(citation.logDigest)} · result{" "}
                            {shortDigest(citation.resultDigest)} ·{" "}
                            {citation.artifactCount === 1
                              ? "1 artifact digest"
                              : `${citation.artifactCount} artifact digests`}
                          </li>
                        ))}
                      </ul>
                    ) : null}
                  </li>
                ))}
              </ul>

              <h2>Gates</h2>
              {run.gates.length === 0 ? (
                <p className="cd-b3-empty">This run has no gate.</p>
              ) : (
                run.gates.map((gate) => (
                  <div className="cd-b3-gate" key={gate.id} aria-label={`Gate ${gate.step}`}>
                    <div>
                      <Badge
                        tone={gate.decidable ? "warn" : gate.status === "approved" ? "ok" : "fail"}
                        label={gate.label}
                      />{" "}
                      step {gate.step}
                    </div>
                    <div>{gate.prompt}</div>
                    <div className="cd-b3-row-sub">
                      binding: {gate.binding} · expires {gate.expires}
                      {gate.action !== null ? ` · action ${gate.action.slice(0, 16)}…` : ""}
                    </div>
                    {gate.decidable ? (
                      <>
                        <label>
                          Deny reason (required for a deny)
                          <textarea
                            rows={2}
                            value={note}
                            onChange={(event) => setNote(event.target.value)}
                          />
                        </label>
                        <div className="cd-b3-toolbar" role="group" aria-label="Gate decision">
                          <button
                            type="button"
                            disabled={busy}
                            onClick={() => void decide(gate.id, true)}
                          >
                            Approve
                          </button>
                          <button
                            type="button"
                            disabled={busy || !denyAllowed(false, note)}
                            onClick={() => void decide(gate.id, false)}
                          >
                            Deny
                          </button>
                        </div>
                      </>
                    ) : (
                      <div className="cd-b3-row-sub">
                        {gate.note !== null ? `Note: ${gate.note}` : "Decided."}
                      </div>
                    )}
                  </div>
                ))
              )}

              {pendingGates(run).length > 0 ? (
                <p className="cd-b3-row-sub">
                  The run is paused at {pendingGates(run).length} gate(s); a decision resumes it.
                </p>
              ) : null}
            </>
          )}
        </section>
      </div>
    </div>
  );
}
