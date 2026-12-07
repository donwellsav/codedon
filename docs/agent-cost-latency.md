# Agent cost/latency

*App-side slice; no contract change.*

ACP can report `usage_update` with context `used`/`size` and an optional cumulative session
`cost { amount, currency }`. It is optional, so codedon treats absence as a fact:

- **Turn latency** is always measured from the settled turn's `started_at`/`ended_at`.
- **Context usage** is shown only when the adapter reported `usage_update`.
- **Tool argument hashes** are SHA-256 of ACP `rawInput`; arguments are discarded, never stored.
- **Session cost** is shown only when the adapter supplied a cost, labelled *session cumulative*.
- **Turn cost** is the delta between cumulative session costs at two settled turn boundaries. The
  first turn has no baseline and reads "no cumulative baseline"; codedon never estimates a price.
  codedon never derives money from tokens.
- A missing value reads "not reported by the adapter", not zero.

The Evidence tab keeps these next to the turn evidence and transcript index, so a task's latency is
measured and its cost is either the adapter's number or explicitly absent.

- **Per-tool duration** is derived from the transcript event timestamps for a `pending` →
  `completed`/`failed` pair and labelled **observed**. It is not an adapter-reported duration.

Named limit: ACP has no per-tool cost, and a turn cost exists only when two cumulative snapshots
bracket it. Policy replay is a separate dry-run surface, not a cost fact.
