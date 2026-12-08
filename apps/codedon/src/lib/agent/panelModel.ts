/**
 * The agent panel's view-model: pure functions from engine rows to display rows.
 *
 * The rules are the research's §9.2/§9.3, encoded so the tests can prove them:
 *
 * 1. **The engine is the source of truth.** Nothing here keeps a second queue, a second permission
 *    list or a second transcript; every function takes the engine's row and projects it.
 * 2. **The row model is a closed set.** An unknown `sessionUpdate` becomes `unknown-count`, never a
 *    fabricated bubble; a plan replaces in place; tool cards correlate by `toolCallId` and a final
 *    status is never moved back to `pending`.
 * 3. **Dedupe by `seq`.** A page is sorted before applying, events at or below the cursor are
 *    discarded, and a `gap` meta resets the projection (the panel never stitches across a gap).
 * 4. **The transcript is bounded** (400 rows, 24 000 stream characters) and says what it dropped.
 */
import type {
  AgentEventView,
  AgentEventsMeta,
  AgentEventsResponse,
  AgentHarnessView,
  AgentLimitsResponse,
  AgentPermissionDecision,
  AgentPermissionView,
  AgentPolicy,
  AgentProbeResponse,
  AgentQueueView,
  AgentSessionView,
  AgentTierView,
  McpStatusResponse,
  ReceiptSummary,
} from "./wire";

/** The transcript keeps this many rows (the rest is counted, not silently lost). */
export const MAX_ROWS = 400;
/** One merged text stream is cut at this many characters. */
export const MAX_STREAM_CHARS = 24_000;
/** The direct prompt counter shown by the composer when the engine's limits are not loaded. */
export const DEFAULT_DIRECT_CHARS = 8_000;

export type RowKind =
  | "message"
  | "thought"
  | "tool"
  | "plan"
  | "child"
  | "notice"
  | "compact"
  | "status"
  | "error"
  | "unknown-count";

export interface ToolRow {
  kind: "tool";
  seq: number;
  toolCallId: string;
  title: string;
  status: string;
  toolKind?: string;
  locations: string[];
  /** Event timestamp of the first observation. */
  at?: string;
  /** Event timestamp of the terminal observation. */
  endedAt?: string;
  /** Observed pending→completed/failed wall-clock, when both timestamps exist. */
  observedMs?: number;
}

/** One tool card, flattened into the action-evidence rail. */
export interface ActionEvidenceRow {
  id: string;
  seq: number;
  title: string;
  kind?: string;
  status: string;
  locations: string[];
  /** True once the adapter reported completed/failed. */
  settled: boolean;
  /** Observed pending→settled wall-clock, when timestamped. */
  observedMs?: number;
}

export interface ActionEvidenceSummary {
  total: number;
  completed: number;
  failed: number;
  open: number;
}

/** Index the transcript's tool cards by `toolCallId`, keeping the final status. */
export function actionEvidenceRows(rows: readonly TranscriptRow[]): ActionEvidenceRow[] {
  const byId = new Map<string, ActionEvidenceRow>();
  for (const row of rows) {
    if (row.kind !== "tool" || row.tool === undefined) {
      continue;
    }
    const tool = row.tool;
    byId.set(tool.toolCallId, {
      id: tool.toolCallId,
      seq: tool.seq,
      title: tool.title,
      ...(tool.toolKind === undefined ? {} : { kind: tool.toolKind }),
      status: tool.status,
      locations: [...tool.locations],
      settled: tool.status === "completed" || tool.status === "failed",
      ...(tool.observedMs === undefined ? {} : { observedMs: tool.observedMs }),
    });
  }
  return [...byId.values()].sort((left, right) => left.seq - right.seq);
}

export function actionEvidenceSummary(rows: readonly ActionEvidenceRow[]): ActionEvidenceSummary {
  let completed = 0;
  let failed = 0;
  for (const row of rows) {
    if (row.status === "completed") {
      completed += 1;
    } else if (row.status === "failed") {
      failed += 1;
    }
  }
  return {
    total: rows.length,
    completed,
    failed,
    open: rows.length - completed - failed,
  };
}

export interface PlanEntry {
  content: string;
  status: string;
}

export interface TranscriptRow {
  kind: RowKind;
  seq: number;
  text: string;
  /** `tool` rows only. */
  tool?: ToolRow;
  /** `plan` rows only (one checklist replaced in place). */
  plan?: PlanEntry[];
  /** `child` rows only. */
  child?: { label: string; state: string; cost?: string };
}

/** The last usage the adapter reported (`usage_update`), cumulative for the session cost. */
export interface UsageSnapshot {
  used: number;
  size: number;
  cost?: { amount: number; currency: string };
}

/** One turn boundary observed in the transcript. */
export interface TurnSummary {
  turn_id: string;
  started_at?: string;
  ended_at?: string;
  stop_reason?: string;
}

export interface TranscriptProjection {
  rows: TranscriptRow[];
  /** The highest applied seq (send it back as `?since=`). */
  appliedSeq: number;
  ignored: number;
  unknown: number;
  gap: boolean;
  dropped: number;
  /** Present when the engine reported a transcript-write failure. */
  persistError?: string;
  /** Last adapter-reported usage; null when it never reported one. */
  usage: UsageSnapshot | null;
  /** Per-turn cost deltas from cumulative adapter cost (first turn has no baseline). */
  turnCosts: Record<string, { amount: number; currency: string }>;
  /** Internal: cumulative cost at the previous settled turn. */
  costBaseline: { amount: number; currency: string } | null;
  /** Turn boundaries in first-seen order. */
  turns: TurnSummary[];
}

interface UpdateLike {
  sessionUpdate?: unknown;
  [key: string]: unknown;
}

function updateOf(event: AgentEventView): UpdateLike | undefined {
  if (event.kind !== "update") {
    return undefined;
  }
  const payload = event.payload as { update?: UpdateLike };
  return payload.update;
}

function usageOf(update: UpdateLike): UsageSnapshot | null {
  const used = update["used"];
  const size = update["size"];
  if (typeof used !== "number" || typeof size !== "number") {
    return null;
  }
  const cost = update["cost"] as { amount?: unknown; currency?: unknown } | undefined;
  return {
    used,
    size,
    ...(cost !== undefined && typeof cost.amount === "number" && typeof cost.currency === "string"
      ? { cost: { amount: cost.amount, currency: cost.currency } }
      : {}),
  };
}

function textOf(update: UpdateLike): string {
  const content = update["content"] as { type?: string; text?: string } | undefined;
  return content?.type === "text" && typeof content.text === "string" ? content.text : "";
}

function toolRow(seq: number, update: UpdateLike, at: string): ToolRow {
  const locations = Array.isArray(update["locations"])
    ? (update["locations"] as Array<{ path?: string }>)
        .map((location) => location.path)
        .filter((path): path is string => typeof path === "string")
    : [];
  return {
    kind: "tool",
    seq,
    toolCallId: typeof update["toolCallId"] === "string" ? update["toolCallId"] : "unknown",
    title:
      typeof update["title"] === "string"
        ? update["title"]
        : `tool ${typeof update["toolCallId"] === "string" ? update["toolCallId"] : "unknown"}`,
    status: typeof update["status"] === "string" ? update["status"] : "pending",
    ...(typeof update["kind"] === "string" ? { toolKind: update["kind"] } : {}),
    locations,
    at,
  };
}

function planOf(update: UpdateLike): PlanEntry[] {
  const entries = Array.isArray(update["entries"]) ? update["entries"] : [];
  return entries.map((entry) => {
    const record = entry as { content?: unknown; status?: unknown };
    return {
      content: typeof record.content === "string" ? record.content : "",
      status: typeof record.status === "string" ? record.status : "pending",
    };
  });
}

/**
 * Project one transcript page onto rows.
 *
 * `previous` is the current projection; the function returns the new one. Applying the same page
 * twice is a no-op (the cursor discards the duplicates), which is what makes the 1.2 s poll safe.
 */
export function applyEvents(
  previous: TranscriptProjection,
  page: AgentEventsResponse,
): TranscriptProjection {
  const meta: AgentEventsMeta = page.meta;
  // A gap resets: the panel does not stitch a transcript across a hole.
  const reset = previous.gap || meta.gap;
  let rows = reset ? [] : [...previous.rows];
  let appliedSeq = reset ? 0 : previous.appliedSeq;
  let ignored = reset ? 0 : previous.ignored;
  let unknown = reset ? 0 : previous.unknown;
  let usage = reset ? null : previous.usage;
  const turnCosts = reset ? {} : { ...previous.turnCosts };
  let costBaseline = reset ? null : previous.costBaseline;
  const turns = reset ? [] : [...previous.turns];

  const events = [...page.events].sort((left, right) => left.seq - right.seq);
  for (const event of events) {
    if (event.seq <= appliedSeq) {
      ignored += 1;
      continue;
    }
    appliedSeq = event.seq;
    if (event.kind === "update") {
      const update = updateOf(event);
      if (update?.["sessionUpdate"] === "usage_update") {
        usage = usageOf(update);
      }
    }
    if (event.kind === "turn") {
      const turnId = event.payload["turn_id"];
      if (typeof turnId === "string") {
        let turn = turns.find((row) => row.turn_id === turnId);
        if (turn === undefined) {
          turn = { turn_id: turnId };
          turns.push(turn);
        }
        if (typeof event.payload["started_at"] === "string") {
          turn.started_at = event.payload["started_at"];
        }
        if (typeof event.payload["ended_at"] === "string") {
          turn.ended_at = event.payload["ended_at"];
        }
        if (typeof event.payload["stop_reason"] === "string") {
          turn.stop_reason = event.payload["stop_reason"];
        }
      }
    }
    if (event.kind === "turn" && typeof event.payload["stop_reason"] === "string") {
      const turnId = event.payload["turn_id"];
      const cost = usage?.cost;
      if (
        typeof turnId === "string" &&
        cost !== undefined &&
        costBaseline !== null &&
        costBaseline.currency === cost.currency &&
        cost.amount >= costBaseline.amount
      ) {
        const delta = Math.round((cost.amount - costBaseline.amount) * 1e9) / 1e9;
        if (delta > 0) {
          turnCosts[turnId] = { amount: delta, currency: cost.currency };
        }
      }
      if (cost !== undefined) {
        costBaseline = { ...cost };
      }
    }
    rows.push(...rowsFor(event, () => unknown));
    unknown = rows.reduce((count, row) => count + (row.kind === "unknown-count" ? 1 : 0), 0);
    // A plan replaces in place and tool updates correlate by `toolCallId`.
    rows = mergeAdjacent(rows);
    rows = correlateTools(rows);
  }

  // Bound the transcript: count what the row cap dropped.
  let dropped = previous.dropped;
  if (reset) {
    dropped = 0;
  }
  if (rows.length > MAX_ROWS) {
    dropped += rows.length - MAX_ROWS;
    rows = rows.slice(rows.length - MAX_ROWS);
  }
  rows = capStream(rows);

  return {
    rows,
    appliedSeq,
    ignored,
    unknown,
    gap: meta.gap,
    dropped,
    usage,
    turnCosts,
    costBaseline,
    turns,
    ...(meta.persist_error === undefined ? {} : { persistError: meta.persist_error }),
  };
}

function rowsFor(event: AgentEventView, unknownCount: () => number): TranscriptRow[] {
  if (event.kind === "update") {
    const update = updateOf(event);
    if (update === undefined) {
      return [{ kind: "unknown-count", seq: event.seq, text: "" }];
    }
    const kind = update["sessionUpdate"];
    switch (kind) {
      case "agent_message_chunk":
        return [{ kind: "message", seq: event.seq, text: textOf(update) }];
      case "agent_thought_chunk":
        return [{ kind: "thought", seq: event.seq, text: textOf(update) }];
      case "tool_call":
      case "tool_call_update": {
        const tool = toolRow(event.seq, update, event.ts);
        return [{ kind: "tool", seq: event.seq, text: tool.title, tool }];
      }
      case "plan":
      case "plan_update":
        return [{ kind: "plan", seq: event.seq, text: "plan", plan: planOf(update) }];
      case "plan_removed":
        return [{ kind: "status", seq: event.seq, text: "plan removed" }];
      case "subagent_update": {
        const label = typeof update["agentName"] === "string" ? update["agentName"] : "subagent";
        const state = typeof update["state"] === "string" ? update["state"] : "running";
        return [{ kind: "child", seq: event.seq, text: label, child: { label, state } }];
      }
      case "compaction":
      case "compact":
        return [{ kind: "compact", seq: event.seq, text: "context compacted" }];
      case "notice":
        return [{ kind: "notice", seq: event.seq, text: textOf(update) }];
      case "usage_update":
        return [{ kind: "status", seq: event.seq, text: "usage updated" }];
      default: {
        unknownCount();
        return [{ kind: "unknown-count", seq: event.seq, text: String(kind ?? "unknown") }];
      }
    }
  }
  if (event.kind === "permission") {
    const decision = typeof event.payload["decision"] === "string" ? event.payload["decision"] : "";
    return [{ kind: "status", seq: event.seq, text: `permission · ${decision}` }];
  }
  if (event.kind === "turn") {
    const stop = event.payload["stop_reason"];
    return [
      {
        kind: "status",
        seq: event.seq,
        text:
          typeof stop === "string"
            ? `— idle · ${stop}`
            : `— turn ${String(event.payload["turn_id"] ?? "")}`,
      },
    ];
  }
  if (event.kind === "error") {
    const message = event.payload["message"];
    return [
      { kind: "error", seq: event.seq, text: typeof message === "string" ? message : "error" },
    ];
  }
  if (event.kind === "status") {
    const state = event.payload["state"];
    return [{ kind: "status", seq: event.seq, text: typeof state === "string" ? state : "status" }];
  }
  // `queue` rows are the queue block's job, not transcript rows.
  return [];
}

/** Merge adjacent message/thought chunks (text blocks join without a separator). */
function mergeAdjacent(rows: TranscriptRow[]): TranscriptRow[] {
  const merged: TranscriptRow[] = [];
  for (const row of rows) {
    const last = merged[merged.length - 1];
    if (
      last !== undefined &&
      last.kind === row.kind &&
      (row.kind === "message" || row.kind === "thought")
    ) {
      merged[merged.length - 1] = { ...last, seq: row.seq, text: last.text + row.text };
      continue;
    }
    merged.push(row);
  }
  return merged;
}

/** Cut one merged stream over [`MAX_STREAM_CHARS`] and say so, once. */
function capStream(rows: TranscriptRow[]): TranscriptRow[] {
  return rows.map((row) => {
    if ((row.kind === "message" || row.kind === "thought") && row.text.length > MAX_STREAM_CHARS) {
      return {
        ...row,
        text: `${row.text.slice(0, MAX_STREAM_CHARS)}\n… (stream truncated)`,
      };
    }
    return row;
  });
}

/** Collapse tool updates into one card per `toolCallId`; a final status never moves back. */
function correlateTools(rows: TranscriptRow[]): TranscriptRow[] {
  const index = new Map<string, number>();
  const output: TranscriptRow[] = [];
  for (const row of rows) {
    if (row.kind !== "tool" || row.tool === undefined) {
      output.push(row);
      continue;
    }
    const id = row.tool.toolCallId;
    const existing = index.get(id);
    if (existing === undefined) {
      index.set(id, output.length);
      output.push(row);
      continue;
    }
    const current = output[existing];
    if (current?.tool === undefined) {
      output.push(row);
      continue;
    }
    const terminal = current.tool.status === "completed" || current.tool.status === "failed";
    if (terminal) {
      // Keep the final card; a later `pending`/`in_progress` update is stale.
      continue;
    }
    const next = { ...row.tool };
    if (
      (next.status === "completed" || next.status === "failed") &&
      current.tool.at !== undefined &&
      row.tool.at !== undefined
    ) {
      const observed = Date.parse(row.tool.at) - Date.parse(current.tool.at);
      if (Number.isFinite(observed) && observed >= 0) {
        next.observedMs = observed;
        next.endedAt = row.tool.at;
        next.at = current.tool.at;
      }
    }
    output[existing] = { ...row, tool: next };
  }
  return output;
}

/** An empty projection. */
export function emptyProjection(): TranscriptProjection {
  return {
    rows: [],
    appliedSeq: 0,
    ignored: 0,
    unknown: 0,
    gap: false,
    dropped: 0,
    usage: null,
    turnCosts: {},
    costBaseline: null,
    turns: [],
  };
}

// ── permission cards ─────────────────────────────────────────────────────────────────────

export interface PermissionCardModel {
  requestId: string;
  title: string;
  category: string;
  insideCwd: boolean;
  locations: string[];
  /** True when the adapter offered `allow_always` **and** the policy can remember it. */
  allowAlways: boolean;
  /** The read-only explanation, when the policy is read-only. */
  denyReason?: string;
  decisions: Array<{ decision: AgentPermissionDecision; label: string; hint: string }>;
}

/**
 * Project a pending card.
 *
 * The panel sends `{request_id, decision}`; the engine picks the adapter's `optionId` **by kind**.
 * "Always allow" is offered only when the adapter offered an `allow_always` option and the policy is
 * not `full` (a full session has nothing to remember).
 */
export function permissionCard(
  card: AgentPermissionView,
  policy: AgentPolicy,
): PermissionCardModel {
  const kinds = new Set(card.options.map((option) => option.kind));
  const allowAlways = policy !== "full" && kinds.has("allow_always");
  const decisions: PermissionCardModel["decisions"] = [
    { decision: "allow_once", label: "Allow once", hint: "A" },
    ...(allowAlways
      ? [{ decision: "allow_always" as const, label: "Always allow this tool", hint: "Shift+A" }]
      : []),
    { decision: "deny", label: "Deny", hint: "D / Esc" },
  ];
  return {
    requestId: card.request_id,
    title: card.tool_title,
    category: card.category,
    insideCwd: card.inside_cwd,
    locations: card.locations,
    allowAlways,
    ...(policy === "read-only"
      ? {
          denyReason:
            "this session is read-only: only reads are allowed without a prompt; allow once is an explicit override",
        }
      : {}),
    decisions,
  };
}

// ── queue strip ─────────────────────────────────────────────────────────────────────────

export interface QueueRowModel {
  id: string;
  text: string;
  state: string;
  position: number;
  canEdit: boolean;
  canMoveUp: boolean;
  canMoveDown: boolean;
  canRetry: boolean;
  canRemove: boolean;
  attempts: number;
  retryAfterMs: number;
  error?: string;
}

export interface QueueStripModel {
  header: string;
  phase: string;
  haltedReason?: string;
  rows: QueueRowModel[];
  canClear: boolean;
}

/** Project the engine's queue block (the strip mutates through the routes, never locally). */
export function queueStrip(queue: AgentQueueView): QueueStripModel {
  const items = [...queue.items].sort((left, right) => left.position - right.position);
  const visible = items.filter((item) => item.state !== "sent");
  const parts: string[] = [];
  if (queue.queued > 0) {
    parts.push(`${queue.queued} queued`);
  }
  if (queue.failed > 0) {
    parts.push(`${queue.failed} failed`);
  }
  const sending = items.filter((item) => item.state === "sending").length;
  if (sending > 0) {
    parts.push(`${sending} sending`);
  }
  if (parts.length === 0) {
    parts.push("queue empty");
  }
  return {
    header: `${parts.join(" · ")} · ${queue.count}/${queue.max}`,
    phase: queue.phase,
    ...(queue.halted_reason === undefined ? {} : { haltedReason: queue.halted_reason }),
    rows: visible.map((item, index) => ({
      id: item.id,
      text: item.text,
      state: item.state,
      position: item.position,
      canEdit: item.state === "queued" || item.state === "failed",
      canMoveUp: item.state === "queued" && index > 0,
      canMoveDown: item.state === "queued" && index < visible.length - 1,
      canRetry: item.state === "failed",
      canRemove: item.state !== "sending",
      attempts: item.attempts,
      retryAfterMs: item.retry_after_ms,
      ...(item.error === undefined ? {} : { error: item.error }),
    })),
    canClear: visible.length > 0,
  };
}

// ── session rail / receipts / MCP ───────────────────────────────────────────────────────

export interface SessionRailRow {
  id: string;
  title: string;
  isolationLabel: string;
  state: string;
  policyLabel: string;
  tierBadge: string;
  queueLabel: string;
  /** The engine's limitation sentences, shown next to the tier badge. */
  limitations: string[];
  active: boolean;
}

/** The isolation the engine actually created (never inferred from the request). */
export function isolationLabel(sandbox: string): string {
  if (sandbox.startsWith("worktree:")) {
    return "worktree";
  }
  if (sandbox.startsWith("staged:")) {
    return "staged copy";
  }
  return "direct";
}

const POLICY_LABELS: Record<AgentPolicy, string> = {
  "read-only": "Read-only",
  "workspace-write": "Workspace write",
  full: "Full access",
};

/** The tier badge text; it is the engine's measured tier, never a guess. */
export function tierBadge(tier: string, limits: AgentSessionView["limits"]): string {
  const parts = [`${tier.toUpperCase()} staged`];
  if (tier === "t2") {
    parts.push("job limits");
  }
  if (limits.kill_on_close) {
    parts.push("kill-on-close");
  }
  parts.push("network open");
  return parts.join(" · ");
}

/** Project the session rail. */
export function sessionRail(sessions: AgentSessionView[], activeId?: string): SessionRailRow[] {
  return sessions.map((session) => ({
    id: session.id,
    title: `${session.harness}${session.model === undefined ? "" : `/${session.model}`} · ${session.id.slice(-6)}`,
    isolationLabel: isolationLabel(session.sandbox),
    state: session.state,
    policyLabel: POLICY_LABELS[session.policy],
    tierBadge: tierBadge(session.tier, session.limits),
    queueLabel: `${session.queue.queued} queued`,
    limitations: session.limits.limitations,
    active: session.id === activeId,
  }));
}

export interface NewSessionModel {
  harnesses: Array<{
    id: string;
    label: string;
    disabled: boolean;
    detail: string;
    models: string[];
    defaultModel: string;
    reasoningEfforts: string[];
    defaultReasoningEffort: string;
  }>;
  policies: Array<{ id: AgentPolicy; label: string; detail: string }>;
}

/** The start form's choices; an undetected harness is disabled and says why. */
export function newSessionModel(harnesses: AgentHarnessView[]): NewSessionModel {
  return {
    harnesses: harnesses.map((harness) => ({
      id: harness.id,
      label:
        harness.cli_version === undefined ? harness.id : `${harness.id} ${harness.cli_version}`,
      disabled: !harness.detected,
      detail: harness.detail,
      models: harness.models ?? [],
      defaultModel: harness.default_model ?? "",
      reasoningEfforts: harness.reasoning_efforts ?? [],
      defaultReasoningEffort: harness.default_reasoning_effort ?? "",
    })),
    policies: [
      { id: "read-only", label: "Read-only", detail: "reads only; writes and exec prompt" },
      {
        id: "workspace-write",
        label: "Workspace write",
        detail:
          "adapter-reported writes inside the session folder; everything else prompts (not an OS sandbox)",
      },
      { id: "full", label: "Full", detail: "every matrix cell allows; the warning still applies" },
    ],
  };
}

/** The policy banner's sentence (persistent and non-dismissible; research §9.5). */
export function policyBanner(probe: AgentProbeResponse | null): string {
  const base =
    "a staged copy contains engine-mediated writes; the adapter's own file APIs are not confined at this tier; network access is open.";
  if (probe === null) {
    return `${base} The sandbox probe has not run.`;
  }
  const detail = probe.limitations.slice(0, 2).join(" ");
  return `${base} Measured backend: ${probe.backend} (${probe.tier}). ${detail}`;
}

/** Project the probe table rows (a failed probe paints the failure, never a green dot). */
export function probeRows(probe: AgentProbeResponse | null): Array<{
  id: string;
  expected: string;
  observed: string;
  pass: boolean;
  detail: string;
}> {
  return (probe?.rows ?? []).map((row) => ({
    id: row.id,
    expected: row.expected,
    observed: row.observed,
    pass: row.pass,
    detail: row.detail,
  }));
}

export interface TierRowModel extends AgentTierView {
  badge: string;
}

/** Project the tier table (unavailable tiers keep their reason). */
export function tierRows(tiers: AgentTierView[]): TierRowModel[] {
  return tiers.map((tier) => ({
    ...tier,
    badge: tier.available ? tier.name : `${tier.name} — unavailable`,
  }));
}

/** The composer's character counter and route label. */
export function composerModel(
  text: string,
  session: AgentSessionView | null,
  limits: AgentLimitsResponse | null,
): { count: number; max: number; label: string; over: boolean; willQueue: boolean } {
  const direct = limits?.direct_chars_max ?? DEFAULT_DIRECT_CHARS;
  const prompting = session?.state === "prompting";
  const max = prompting ? (limits?.queued_chars_max ?? 32_000) : direct;
  return {
    count: text.length,
    max,
    label: prompting ? "Queue" : "Send",
    over: text.length > max,
    willQueue: prompting,
  };
}

/** Project the receipt list (verdict is the stored seal; a mismatch is surfaced). */
export function receiptRows(
  receipts: ReceiptSummary[],
): Array<ReceiptSummary & { detail: string }> {
  return receipts.map((receipt) => ({
    ...receipt,
    detail: receipt.sealed_at === undefined ? "draft (not sealed)" : `sealed ${receipt.sealed_at}`,
  }));
}

/** The MCP card's counts and the refusals (the refusal list is part of the surface). */
export function mcpCard(status: McpStatusResponse | null): {
  mounted: boolean;
  endpoint: string;
  tools: number;
  digest: string;
  resources: number;
  templates: number;
  refusals: string[];
} {
  return {
    mounted: status?.mounted ?? false,
    endpoint: status?.endpoint ?? "/v1/mcp",
    tools: status?.tools ?? 0,
    digest: status?.tool_digest ?? "unavailable",
    resources: status?.resources ?? 0,
    templates: status?.templates ?? 0,
    refusals: status?.refusals ?? [],
  };
}
