import { describe, expect, it } from "vitest";

import { buildAttentionItems, attentionSourceCount } from "../attention";
import type { AgentSessionView } from "../../agent/wire";
import type { JobView } from "../../api/generated/JobView";

function job(overrides: Partial<JobView> = {}): JobView {
  return {
    id: "job-1",
    kind: "check",
    phase: "failed",
    cancel_requested: false,
    argv: ["cargo", "check"],
    argv_redacted: false,
    env_names: [],
    created_at: "2026-12-06T00:00:00.000Z",
    retryable: true,
    log: { bytes: 0, truncated: false },
    ...overrides,
  } as JobView;
}

function session(overrides: Partial<AgentSessionView> = {}): AgentSessionView {
  return {
    id: "sess-1",
    harness: "claude",
    adapter: "acp",
    cwd: "/tmp",
    root: "/tmp",
    policy: "workspace-write",
    sandbox: "job-object",
    tier: "t1",
    state: "waiting",
    created_at: "2026-12-06T00:00:00.000Z",
    updated_at: "2026-12-06T00:00:00.000Z",
    last_activity: "2026-12-06T00:00:00.000Z",
    queue: { items: [], limits: { max: 0, chars: 0 } },
    pending_permissions: [
      {
        id: "perm-1",
        kind: "tool",
        title: "write",
        detail: "write README.md",
        created_at: "2026-12-06T00:00:00.000Z",
      },
    ],
    limits: {
      tier: "t1",
      cpuSeconds: 0,
      memoryBytes: 0,
      fileBytes: 0,
      processCount: 0,
      network: "open",
    },
    ...overrides,
  } as unknown as AgentSessionView;
}

describe("attention items", () => {
  it("ranks approvals before failures and warnings, and maps each to its surface", () => {
    const items = buildAttentionItems({
      jobs: [job()],
      sessions: [session()],
      diagnostics: {
        "src/main.rs": {
          path: "src/main.rs",
          diagnostics: [
            { line: 0, character: 0, endLine: 0, endCharacter: 1, severity: 1, message: "boom" },
          ],
          truncated: false,
          stale: false,
        },
      },
    });
    expect(items.map((item) => item.source)).toEqual(["agent", "job", "problems"]);
    expect(items[0]?.command).toBe("activity.agents");
    expect(attentionSourceCount(items, "job")).toBe(1);
    expect(items[1]?.title).toContain("check");
  });

  it("ignores healthy jobs and sessions with no pending approval", () => {
    const items = buildAttentionItems({
      jobs: [job({ phase: "succeeded" })],
      sessions: [session({ pending_permissions: [] })],
      diagnostics: {},
    });
    expect(items).toEqual([]);
  });
});
