/**
 * The Plan tab: the editable, approve-to-run artifact for one agent session.
 *
 * The engine is authoritative. Saving an edit writes only the plan file; it does not touch the
 * workspace. Approval is revision-guarded, and "Start approved plan" is the only action that sends
 * a prompt. A started plan is read-only.
 */
import { useCallback, useEffect, useState } from "react";
import type { JSX } from "react";

import { type AgentPlan, type AgentPlanStepInput, type AgentPlanStep } from "../../lib/agent/wire";
import { useCommandClient } from "../useShell";

interface DraftStep {
  /** Existing step id; a new step has none until saved. */
  id?: string;
  text: string;
}

function draftSteps(plan: AgentPlan | null): DraftStep[] {
  if (plan === null || plan.steps.length === 0) {
    return [{ text: "" }];
  }
  return plan.steps.map((step: AgentPlanStep) => ({ id: step.id, text: step.text }));
}

/** One session's plan editor. */
export function AgentPlanPanel({ session }: { session: string | undefined }): JSX.Element {
  const client = useCommandClient();
  const [plan, setPlan] = useState<AgentPlan | null>(null);
  const [title, setTitle] = useState("");
  const [steps, setSteps] = useState<DraftStep[]>([{ text: "" }]);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);

  const apply = useCallback((next: AgentPlan | null): void => {
    setPlan(next);
    setTitle(next?.title ?? "");
    setSteps(draftSteps(next));
  }, []);

  const load = useCallback(async (): Promise<void> => {
    if (session === undefined) {
      apply(null);
      return;
    }
    setLoading(true);
    setError(null);
    try {
      const response = await client.agentPlan(session);
      apply(response.plan ?? null);
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
      apply(null);
    } finally {
      setLoading(false);
    }
  }, [apply, client, session]);

  useEffect(() => {
    void load();
  }, [load]);

  const editable = plan === null || plan.state === "draft" || plan.state === "approved";

  const save = async (): Promise<void> => {
    if (session === undefined) return;
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      const inputs: AgentPlanStepInput[] = steps.map((step) => ({
        ...(step.id === undefined ? {} : { id: step.id }),
        text: step.text,
      }));
      const response = await client.agentPlanWrite(session, {
        ...(plan === null ? {} : { expected_revision: plan.revision }),
        title,
        steps: inputs,
      });
      apply(response.plan ?? null);
      setNote("Draft saved. Nothing has been written to the workspace.");
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  };

  const approve = async (): Promise<void> => {
    if (session === undefined || plan === null) return;
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      const response = await client.agentPlanApprove(session, { revision: plan.revision });
      apply(response.plan ?? null);
      setNote("Plan approved. Review the steps once more before starting it.");
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  };

  const start = async (): Promise<void> => {
    if (session === undefined || plan === null) return;
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      // Start directly so the plan's turn id is known and evidence can name the plan. If another
      // turn is active the engine refuses with turn_active; the user waits and retries.
      const response = await client.agentPlanStart(session, {
        revision: plan.revision,
        queue: false,
      });
      apply(response.plan);
      setNote(
        response.prompt.queued === undefined
          ? `Started as turn ${response.prompt.turn_id ?? "(unknown)"}.`
          : "The plan is queued behind the active turn.",
      );
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  };

  if (session === undefined) {
    return (
      <section aria-label="Agent plan" className="cd-agent-plan">
        <h2 className="cd-agent-title">Plan</h2>
        <p className="cd-muted">Select a session to edit its plan.</p>
      </section>
    );
  }

  return (
    <section aria-label="Agent plan" className="cd-agent-plan" data-testid="agent-plan">
      <header className="cd-agent-plan-head">
        <div>
          <h2 className="cd-agent-title">Plan</h2>
          <p className="cd-muted">
            A durable, editable plan. Saving changes only the plan file. Approval is required before
            it can start, and starting sends the numbered steps as one prompt.
          </p>
        </div>
        <span className="cd-agent-chip" data-testid="agent-plan-state">
          {plan === null ? "no plan" : `${plan.state} · revision ${plan.revision}`}
        </span>
      </header>

      {loading ? <p className="cd-muted">Loading the plan…</p> : null}
      {error === null ? null : (
        <p className="cd-agent-error" role="alert">
          {error}
        </p>
      )}
      {note === null ? null : (
        <p className="cd-muted" role="status">
          {note}
        </p>
      )}

      <label className="cd-field">
        <span className="cd-field-label">Plan title</span>
        <input
          className="cd-input"
          value={title}
          disabled={!editable || busy}
          onChange={(event) => setTitle(event.target.value)}
        />
      </label>

      <ol className="cd-agent-plan-steps" aria-label="Plan steps">
        {steps.map((step, index) => (
          <li key={step.id ?? `new-${index}`} className="cd-agent-plan-step">
            <span className="cd-agent-plan-index">{index + 1}.</span>
            <textarea
              className="cd-input"
              rows={2}
              aria-label={`Step ${index + 1}`}
              value={step.text}
              disabled={!editable || busy}
              onChange={(event) => {
                const next = [...steps];
                next[index] = { ...step, text: event.target.value };
                setSteps(next);
              }}
            />
            <span className="cd-agent-plan-step-actions">
              <button
                type="button"
                className="cd-button"
                aria-label={`Move step ${index + 1} up`}
                disabled={!editable || busy || index === 0}
                onClick={() => {
                  const next = [...steps];
                  [next[index - 1], next[index]] = [next[index]!, next[index - 1]!];
                  setSteps(next);
                }}
              >
                ↑
              </button>
              <button
                type="button"
                className="cd-button"
                aria-label={`Move step ${index + 1} down`}
                disabled={!editable || busy || index === steps.length - 1}
                onClick={() => {
                  const next = [...steps];
                  [next[index], next[index + 1]] = [next[index + 1]!, next[index]!];
                  setSteps(next);
                }}
              >
                ↓
              </button>
              <button
                type="button"
                className="cd-button"
                aria-label={`Remove step ${index + 1}`}
                disabled={!editable || busy || steps.length === 1}
                onClick={() => setSteps(steps.filter((_, at) => at !== index))}
              >
                Remove
              </button>
            </span>
          </li>
        ))}
      </ol>
      <button
        type="button"
        className="cd-button"
        disabled={!editable || busy || steps.length >= 30}
        onClick={() => setSteps([...steps, { text: "" }])}
      >
        Add step
      </button>

      <div className="cd-agent-actions">
        <button
          type="button"
          className="cd-button"
          disabled={!editable || busy || title.trim().length === 0}
          onClick={() => void save()}
        >
          {plan === null ? "Create draft" : "Save draft"}
        </button>
        <button
          type="button"
          className="cd-button"
          disabled={plan?.state !== "draft" || busy}
          onClick={() => void approve()}
        >
          Approve plan
        </button>
        <button
          type="button"
          className="cd-button cd-button-primary"
          disabled={plan?.state !== "approved" || busy}
          onClick={() => void start()}
        >
          Start approved plan
        </button>
      </div>

      {plan?.approved_at === undefined ? null : (
        <p className="cd-muted">Approved at {plan.approved_at}.</p>
      )}
      {plan?.started_at === undefined ? null : (
        <p className="cd-muted">
          Started at {plan.started_at}
          {plan.turn_id === undefined ? " and queued." : ` as turn ${plan.turn_id}.`}
        </p>
      )}
      <p className="cd-muted">
        Safety: no workspace write happens from this tab. Only “Start approved plan” sends a prompt,
        and only after the revision you see has been approved. If another turn is active, wait for
        it to finish; this start does not silently queue.
      </p>
    </section>
  );
}
