# Agent plan artifact (schema revision 47)

The Plan tab is the safe, editable artifact between an inline draft and a write-capable agent turn.

## Lifecycle

1. `draft` — created/edited with `PUT /v1/agents/sessions/{id}/plan`. The file is the only thing
   written; the workspace is untouched. Every edit increments `revision` and clears approval.
2. `approved` — `POST …/plan/approve` with the exact revision. Approval is revision-guarded.
3. `started` — `POST …/plan/start` with the same revision. The engine sends the titled, numbered
   steps as one ordinary prompt. The turn id is stored on the plan, and the settled turn evidence
   carries an `AgentTurnPlanView` when the turn was started from the plan.

A started plan is read-only; make a new plan for another run. A stale editor receives
`agent_plan_revision_stale`, never a silent overwrite.

## Storage and limits

- One atomically replaced JSON file per session under `<data>/agent-plans/<session>.json`.
- 1–30 steps, 1,000 characters per step, 1–200 characters for the title.
- New error codes: `agent_plan_invalid` (400), `agent_plan_revision_stale` (409),
  `agent_plan_not_draft` (409).

## UI

- **Agents → Plan** edits, reorders, removes and adds steps, saves a draft, approves it, and starts
  it only after approval. The start button is disabled in every other state.
- The composer's **Plan first** chip opens the Plan tab for write-capable sessions.
- Inline selection actions fill the composer; they do not start a turn.

## Honest limits

- The API accepts `queue:true`, but the Plan UI starts directly so the plan's turn id is known. A
  queued plan does not yet attach to evidence after the queued turn drains; wait for the active turn
  instead.
- Step completion is not inferred from agent output. The plan records the approved steps, not a
  claim that each step succeeded.
- Plans are per session and survive engine restarts; closing a session does not delete its plan file.
