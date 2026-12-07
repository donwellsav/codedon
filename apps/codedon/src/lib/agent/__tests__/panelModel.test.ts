/**
 * The agent panel's view-model tests (research §9.9: Vitest for the pure model).
 *
 * These are the rules that were bugs in the previous panel: a closed row-kind set, seq dedupe/sort,
 * tool-card correlation with a final status that never moves back, plan replacement in place, gap
 * reset, transcript caps, permission option selection and queue mutation availability.
 */
import { describe, expect, it } from "vitest";

import {
  MAX_ROWS,
  actionEvidenceRows,
  actionEvidenceSummary,
  applyEvents,
  composerModel,
  emptyProjection,
  mcpCard,
  newSessionModel,
  permissionCard,
  policyBanner,
  queueStrip,
  receiptRows,
  sessionRail,
  tierBadge,
  tierRows,
} from "../panelModel";
import type {
  AgentEventView,
  AgentEventsResponse,
  AgentPermissionView,
  AgentQueueView,
  AgentSessionView,
} from "../wire";

function event(
  seq: number,
  kind: AgentEventView["kind"],
  payload: Record<string, unknown>,
): AgentEventView {
  return { seq, ts: "2026-12-02T11:41:42.000Z", kind, payload };
}

function update(seq: number, body: Record<string, unknown>): AgentEventView {
  return event(seq, "update", { sessionId: "acp-1", update: body });
}

function page(
  events: AgentEventView[],
  meta: Partial<AgentEventsResponse["meta"]> = {},
): AgentEventsResponse {
  return {
    events,
    meta: {
      dropped: 0,
      emitted: events.length,
      first_seq: events[0]?.seq ?? 0,
      last_seq: events.at(-1)?.seq ?? 0,
      count: events.length,
      gap: false,
      ...meta,
    },
  };
}

function session(overrides: Partial<AgentSessionView> = {}): AgentSessionView {
  return {
    id: "sess-01a237e5eb7f74ed94e921b02117af38",
    harness: "claude-code",
    adapter: "claude-code-acp@0.16.2",
    cwd: "C:/work/proj",
    root: "C:/work/proj",
    policy: "workspace-write",
    sandbox: "staged:stage-1",
    tier: "t1",
    state: "idle",
    created_at: "2026-12-02T11:41:42.000Z",
    updated_at: "2026-12-02T11:41:42.000Z",
    last_activity: "2026-12-02T11:41:42.000Z",
    queue: queue(),
    pending_permissions: [],
    limits: {
      kill_on_close: false,
      limitations: ["no OS process limits are applied at t1"],
    },
    ...overrides,
  };
}

function queue(overrides: Partial<AgentQueueView> = {}): AgentQueueView {
  return {
    items: [],
    count: 0,
    queued: 0,
    failed: 0,
    sent: 0,
    max: 50,
    phase: "idle",
    ...overrides,
  };
}

function queueItem(
  id: string,
  position: number,
  state: "queued" | "sending" | "sent" | "failed",
  text = id,
) {
  return {
    id,
    text,
    chars: text.length,
    position,
    state,
    attempts: 0,
    retry_after_ms: 0,
    created_at: "2026-12-02T11:41:42.000Z",
    updated_at: "2026-12-02T11:41:42.000Z",
  };
}

describe("the transcript row model", () => {
  it("maps every known update kind to its closed row kind", () => {
    let projection = emptyProjection();
    projection = applyEvents(
      projection,
      page([
        update(1, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "hi" } }),
        update(2, {
          sessionUpdate: "agent_thought_chunk",
          content: { type: "text", text: "thinking" },
        }),
        update(3, {
          sessionUpdate: "tool_call",
          toolCallId: "tc-1",
          title: "Edit a.rs",
          status: "pending",
        }),
        update(4, { sessionUpdate: "plan", entries: [{ content: "step", status: "pending" }] }),
        update(5, { sessionUpdate: "subagent_update", agentName: "child", state: "running" }),
        update(6, { sessionUpdate: "notice", content: { type: "text", text: "heads up" } }),
        update(7, { sessionUpdate: "compaction" }),
        event(8, "permission", { decision: "allow_once" }),
        event(9, "turn", { strip_reason: undefined, stop_reason: "end_turn", turn_id: "turn-1" }),
        event(10, "error", { message: "boom" }),
        event(11, "status", { state: "idle" }),
      ]),
    );
    expect(projection.rows.map((row) => row.kind)).toEqual([
      "message",
      "thought",
      "tool",
      "plan",
      "child",
      "notice",
      "compact",
      "status",
      "status",
      "error",
      "status",
    ]);
    expect(projection.ignored).toBe(0);
    expect(projection.unknown).toBe(0);
  });

  it("degrades an unknown update kind to a counted unknown row, never a fake bubble", () => {
    const projection = applyEvents(
      emptyProjection(),
      page([update(1, { sessionUpdate: "brand_new_thing" })]),
    );
    expect(projection.rows[0]?.kind).toBe("unknown-count");
    expect(projection.unknown).toBe(1);
  });

  it("sorts a page and discards events at or below the applied cursor", () => {
    let projection = applyEvents(
      emptyProjection(),
      page([
        update(2, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "b" } }),
        update(1, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "a" } }),
      ]),
    );
    expect(projection.rows[0]?.text).toBe("ab");
    expect(projection.appliedSeq).toBe(2);

    projection = applyEvents(
      projection,
      page([
        update(2, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "b" } }),
        update(3, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "c" } }),
      ]),
    );
    expect(projection.ignored).toBe(1);
    expect(projection.rows[0]?.text).toBe("abc");
  });

  it("resets the projection on a gap instead of stitching across it", () => {
    let projection = applyEvents(
      emptyProjection(),
      page([
        update(1, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "a" } }),
      ]),
    );
    projection = applyEvents(projection, page([], { gap: true }));
    expect(projection.rows).toHaveLength(0);
    expect(projection.appliedSeq).toBe(0);
    expect(projection.gap).toBe(true);
  });

  it("correlates tool updates by toolCallId and never moves a final status back", () => {
    const projection = applyEvents(
      emptyProjection(),
      page([
        update(1, {
          sessionUpdate: "tool_call",
          toolCallId: "tc-1",
          title: "Edit",
          status: "pending",
        }),
        update(2, {
          sessionUpdate: "tool_call_update",
          toolCallId: "tc-1",
          title: "Edit",
          status: "in_progress",
        }),
        update(3, {
          sessionUpdate: "tool_call_update",
          toolCallId: "tc-1",
          title: "Edit",
          status: "completed",
        }),
        // A stale update after the final status is ignored by protocol.
        update(4, {
          sessionUpdate: "tool_call_update",
          toolCallId: "tc-1",
          title: "Edit",
          status: "pending",
        }),
      ]),
    );
    const cards = projection.rows.filter((row) => row.kind === "tool");
    expect(cards).toHaveLength(1);
    expect(cards[0]?.tool?.status).toBe("completed");
  });

  it("replaces a plan in place and bounds the transcript with a counted drop", () => {
    let projection = applyEvents(
      emptyProjection(),
      page([
        update(1, { sessionUpdate: "plan", entries: [{ content: "one", status: "pending" }] }),
        update(2, {
          sessionUpdate: "plan_update",
          entries: [{ content: "one", status: "completed" }],
        }),
      ]),
    );
    expect(projection.rows.filter((row) => row.kind === "plan")).toHaveLength(2);
    expect(projection.rows.filter((row) => row.kind === "plan")[1]?.plan?.[0]?.status).toBe(
      "completed",
    );

    const flood: AgentEventView[] = [];
    for (let index = 1; index <= MAX_ROWS + 20; index += 1) {
      flood.push(
        update(index, { sessionUpdate: "notice", content: { type: "text", text: `n${index}` } }),
      );
    }
    projection = applyEvents(emptyProjection(), page(flood));
    expect(projection.rows.length).toBe(MAX_ROWS);
    expect(projection.dropped).toBe(20);
  });

  it("surfaces the engine's transcript-write failure", () => {
    const projection = applyEvents(
      emptyProjection(),
      page([], { persist_error: "disk full", gap: false }),
    );
    expect(projection.persistError).toBe("disk full");
  });
});

describe("the permission card", () => {
  function card(overrides: Partial<AgentPermissionView> = {}): AgentPermissionView {
    return {
      request_id: "pm-1",
      category: "write",
      inside_cwd: false,
      tool_title: "Write C:/outside.txt",
      locations: ["C:/outside.txt"],
      options: [
        { option_id: "allow-once", name: "Allow once", kind: "allow_once" },
        { option_id: "allow-always", name: "Always allow", kind: "allow_always" },
        { option_id: "reject-once", name: "Deny", kind: "reject_once" },
      ],
      at: "2026-12-02T11:41:42.000Z",
      ...overrides,
    };
  }

  it("offers the three answers with their keyboard hints, by kind not by option id", () => {
    const model = permissionCard(card(), "workspace-write");
    expect(model.decisions.map((entry) => entry.decision)).toEqual([
      "allow_once",
      "allow_always",
      "deny",
    ]);
    expect(model.decisions.map((entry) => entry.hint)).toEqual(["A", "Shift+A", "D / Esc"]);
    expect(model.allowAlways).toBe(true);
  });

  it("withholds always-allow for a full session and explains read-only", () => {
    expect(permissionCard(card(), "full").allowAlways).toBe(false);
    const readOnly = permissionCard(card(), "read-only");
    expect(readOnly.denyReason).toContain("read-only");
    // The override is still offered once; the next request asks again.
    expect(readOnly.decisions[0]?.decision).toBe("allow_once");
  });

  it("hides always-allow when the adapter offered no such option", () => {
    const model = permissionCard(
      card({ options: [{ option_id: "x", name: "Allow", kind: "allow_once" }] }),
      "workspace-write",
    );
    expect(model.allowAlways).toBe(false);
    expect(model.decisions.map((entry) => entry.decision)).toEqual(["allow_once", "deny"]);
  });
});

describe("the queue strip", () => {
  it("derives the header and the per-row actions from the engine's rows", () => {
    const strip = queueStrip(
      queue({
        items: [
          queueItem("qt-1", 0, "failed", "first"),
          queueItem("qt-2", 1, "queued", "second"),
          queueItem("qt-3", 2, "sending", "third"),
        ],
        count: 3,
        queued: 1,
        failed: 1,
      }),
    );
    expect(strip.header).toContain("1 queued");
    expect(strip.header).toContain("1 failed");
    expect(strip.header).toContain("1 sending");
    expect(strip.rows.map((row) => row.id)).toEqual(["qt-1", "qt-2", "qt-3"]);
    expect(strip.rows[0]?.canRetry).toBe(true);
    expect(strip.rows[0]?.canMoveUp).toBe(false);
    expect(strip.rows[1]?.canMoveDown).toBe(true);
    expect(strip.rows[2]?.canRemove).toBe(false);
    expect(strip.canClear).toBe(true);
  });

  it("shows the halted reason and an empty header", () => {
    const strip = queueStrip(queue({ phase: "halted", halted_reason: "cancelled" }));
    expect(strip.header).toBe("queue empty · 0/50");
    expect(strip.haltedReason).toBe("cancelled");
    expect(strip.rows).toHaveLength(0);
  });
});

describe("the session rail, banner and composer", () => {
  it("projects the engine's measured tier and limitations, never a guess", () => {
    const rows = sessionRail([session()], "sess-01a237e5eb7f74ed94e921b02117af38");
    expect(rows[0]?.tierBadge).toContain("T1 staged");
    expect(rows[0]?.tierBadge).toContain("network open");
    expect(rows[0]?.limitations[0]).toContain("no OS process limits");
    expect(rows[0]?.active).toBe(true);
    expect(tierBadge("t2", { kill_on_close: true, limitations: [] })).toContain("job limits");
  });

  it("disables an undetected harness and says why", () => {
    const model = newSessionModel([
      {
        id: "claude-code",
        detected: false,
        version_timeout: false,
        detail: "the adapter executable was not found",
        capabilities: { load_session: false, resume: false, mcp_config: false, subagents: false },
      },
    ]);
    expect(model.harnesses[0]?.disabled).toBe(true);
    expect(model.harnesses[0]?.detail).toContain("not found");
    expect(model.harnesses[0]?.models).toEqual([]);
    expect(model.policies).toHaveLength(3);
  });

  it("states the sandbox limits in the banner, with the probe facts when they exist", () => {
    expect(policyBanner(null)).toContain("network access is open");
    const banner = policyBanner({
      rows: [],
      tier: "t1",
      backend: "staged",
      capabilities: { fs: true, network_denied: false, process_limits: false },
      limitations: ["no OS process limits are applied at t1"],
      measured_at: "2026-12-02T11:41:42.000Z",
    });
    expect(banner).toContain("staged (t1)");
    expect(banner).toContain("no OS process limits");
  });

  it("counts the composer against the right cap and says what Enter does", () => {
    const idle = composerModel("hello", session(), null);
    expect(idle.label).toBe("Send");
    expect(idle.willQueue).toBe(false);
    const running = composerModel("hello", session({ state: "prompting" }), null);
    expect(running.label).toBe("Queue");
    expect(running.willQueue).toBe(true);
    expect(composerModel("x", null, null).max).toBe(8000);
    expect(
      composerModel("x".repeat(9), null, {
        policies: [],
        sessions_per_workspace: 4,
        turn_clock_s: 1800,
        pending_permission_deadline_s: 600,
        queue_max: 50,
        queued_chars_max: 32000,
        direct_chars_max: 8,
        stage_max_files: 50000,
        stage_max_bytes: 200 * 1024 * 1024,
      }).over,
    ).toBe(true);
  });

  it("keeps unavailable tiers unavailable with a reason", () => {
    const rows = tierRows([
      { tier: "t1", name: "staged", available: true },
      { tier: "t4", name: "kernel jail", available: false, reason: "no sandbox-exec on this host" },
    ]);
    expect(rows[1]?.badge).toContain("unavailable");
    expect(rows[1]?.reason).toContain("sandbox-exec");
  });
});

describe("receipts and the MCP card", () => {
  it("marks an unsealed receipt as a draft and a sealed one with its time", () => {
    const rows = receiptRows([
      {
        id: "rcpt_1",
        verdict: "partial",
        intent: "fix",
        claim: "fixed",
        created_at: "2026-12-02T11:41:42.000Z",
        signing: "unsigned",
      },
      {
        id: "rcpt_2",
        verdict: "verified",
        intent: "fix",
        claim: "fixed",
        created_at: "2026-12-02T11:41:42.000Z",
        sealed_at: "2026-12-02T11:42:42.000Z",
        signing: "unsigned",
      },
    ]);
    expect(rows[0]?.detail).toContain("draft");
    expect(rows[1]?.detail).toContain("sealed");
  });

  it("reports the MCP mount's counts and refusals, and unavailable when absent", () => {
    expect(mcpCard(null).mounted).toBe(false);
    const card = mcpCard({
      mounted: true,
      endpoint: "/v1/mcp",
      tool_digest: "fnv1a128:00",
      tools: 21,
      resources: 3,
      templates: 4,
      refusals: ["git_*: not built"],
    });
    expect(card.tools).toBe(21);
    expect(card.refusals[0]).toContain("git_*");
  });
});

describe("measured adapter facts", () => {
  it("keeps the last usage_update and clears it on a gap", () => {
    const projection = applyEvents(
      emptyProjection(),
      page([
        update(1, {
          sessionUpdate: "usage_update",
          used: 12288,
          size: 200000,
          cost: { amount: 0.42, currency: "USD" },
        }),
      ]),
    );
    expect(projection.usage).toEqual({
      used: 12288,
      size: 200000,
      cost: { amount: 0.42, currency: "USD" },
    });
    expect(applyEvents(projection, page([], { gap: true })).usage).toBeNull();
  });

  it("measures a tool's pending-to-completed duration from event timestamps", () => {
    const started = {
      ...update(1, {
        sessionUpdate: "tool_call",
        toolCallId: "tc-9",
        title: "Edit src/main.rs",
        status: "pending",
      }),
      ts: "2026-12-02T11:41:42.000Z",
    };
    const ended = {
      ...update(2, {
        sessionUpdate: "tool_call_update",
        toolCallId: "tc-9",
        title: "Edit src/main.rs",
        status: "completed",
      }),
      ts: "2026-12-02T11:41:44.500Z",
    };
    const rows = actionEvidenceRows(
      applyEvents(emptyProjection(), page([started, ended])).rows,
    );
    expect(rows).toHaveLength(1);
    expect(rows[0]?.observedMs).toBe(2500);
    expect(rows[0]?.settled).toBe(true);
  });
});

describe("per-turn cost", () => {
  it("derives a delta only after a cumulative baseline exists", () => {
    let projection = applyEvents(
      emptyProjection(),
      page([
        update(1, {
          sessionUpdate: "usage_update",
          used: 10,
          size: 100,
          cost: { amount: 1.0, currency: "USD" },
        }),
        event(2, "turn", { turn_id: "turn-1", stop_reason: "end_turn" }),
      ]),
    );
    expect(projection.turnCosts).toEqual({});
    projection = applyEvents(
      projection,
      page([
        update(3, {
          sessionUpdate: "usage_update",
          used: 20,
          size: 100,
          cost: { amount: 1.25, currency: "USD" },
        }),
        event(4, "turn", { turn_id: "turn-2", stop_reason: "end_turn" }),
      ]),
    );
    expect(projection.turnCosts["turn-2"]).toEqual({ amount: 0.25, currency: "USD" });
  });
});

describe("turn history", () => {
  it("merges a turn start and settle into one row", () => {
    const projection = applyEvents(
      emptyProjection(),
      page([
        event(1, "turn", {
          turn_id: "turn-2",
          started_at: "2026-12-02T11:41:42.000Z",
          prompt_sha256: "c".repeat(64),
        }),
        event(2, "turn", {
          turn_id: "turn-2",
          stop_reason: "end_turn",
          ended_at: "2026-12-02T11:42:10.000Z",
        }),
      ]),
    );
    expect(projection.turns).toEqual([
      {
        turn_id: "turn-2",
        started_at: "2026-12-02T11:41:42.000Z",
        ended_at: "2026-12-02T11:42:10.000Z",
        stop_reason: "end_turn",
      },
    ]);
  });
});
