# Agent evidence research — turn evidence bridge

*Research date: 2026-12-06. This note records the external prior art used for the turn-evidence
route; the implementation remains codedon's own and adds no dependency.*

## What the prior art says

- **Evidence tracing vs execution provenance.** The survey *From Agent Traces to Trust*
  (arXiv:2606.04990v5) separates the full execution-provenance graph from its evidence-support
  projection. It argues that final-answer accuracy is not accountability: a trace needs the
  evidence units, execution units (tool invocations, parameters, permission scopes), and typed
  relations between them. It positions tool-call and permission data as execution units and
  distinguishes runtime guardrails from post-hoc audit.
- **Action receipts.** Garl (`Garl-Protocol/garl`) signs each agent action as a receipt with an
  agent/task identity, duration, SHA-256 digest and signature. The useful design lesson is the
  per-action record and digest, not the chain/anchoring layer; codedon deliberately does not claim
  cryptographic authenticity here.
- **Trace interoperability.** Trail (`trail-otel`) models LLM calls, tool invocations, MCP calls
  and skill executions as signed OpenTelemetry spans. The useful lesson is a stable per-action
  record with a digest and a clear producer, not a second transport inside the app.
- The survey also maps AgentOps/AgentTrace-style observability systems: traces and spans are the
  substrate, while audit/verification are separate trust functions.

## What codedon already had

The engine's `codedon-agents` crate already built `TurnEvidence`: session/harness/adapter, policy,
tier, turn window, prompt SHA-256, transcript path/lines/SHA-256, tool calls with status and
locations, changed paths and an explicit `heuristic` attribution label. It was only read internally
when creating a receipt. The rail previously indexed the transcript because that draft had no route.

## What this slice adds

- `GET /v1/agents/sessions/{id}/turn_evidence` returning `AgentTurnEvidenceResponse` (the draft or
  no evidence). Contract revision **36**, 702 goldens, 309 routes.
- The engine now merges the turn **start** event and **settle** event, so `started_at` and
  `prompt_sha256` are present rather than empty.
- A permission answer is bound to the exact adapter `toolCallId` internally; the turn evidence's
  tool calls can therefore carry the request id, decision, policy SHA-256 and nonce.
- The agent **Evidence** tab shows the turn window, prompt/transcript digests, changed paths and
  per-tool permission decisions, while keeping a separate transcript index and saying it is not a
  receipt.
- The shell command is typed and capability-scoped (`agent_turn_evidence`), not a filesystem read.

## Deliberate limits

- No signature/Merkle/VSA claim: codedon's receipts remain the verdict layer; this is a T4 draft.
- Changed paths remain heuristic (the agent runs as the user).
- No argument hashes or per-action durations yet; ACP's tool updates do not carry them. The UI labels
  the index as an index rather than inventing them.

## Sources

- [From Agent Traces to Trust: A Survey of Evidence Tracing and Execution Provenance in LLM Agents](https://arxiv.org/abs/2606.04990)
- [Garl — cryptographic action receipts](https://github.com/Garl-Protocol/garl)
- [trail-otel — signed OpenTelemetry GenAI spans](https://pypi.org/project/trail-otel/1.0.0/)
