/**
 * The engine-event intent map (phase B8.1 adds the `git.*` family).
 *
 * A successful git mutation publishes `git.changed`; the shell must turn it into a SCM refresh
 * (never a file-tree refresh, and never "ignore").
 */
import { describe, expect, it } from "vitest";

import type { EngineEventFrame } from "../../api/generated/EngineEventFrame";
import { eventEffect } from "../events";

function frame(
  type: string,
  workspace: string | null = "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
): EngineEventFrame {
  return {
    kind: "event",
    event: {
      id: `evt_${"0".repeat(8)}`,
      seq: 1,
      type,
      workspace,
      ts: "2026-12-02T11:41:42.123Z",
      payload: {},
    },
  } as unknown as EngineEventFrame;
}

describe("eventEffect", () => {
  it("maps git.changed to a SCM refresh and keeps the workspace", () => {
    const effect = eventEffect(frame("git.changed"));
    expect(effect.kind).toBe("refresh-git");
    if (effect.kind === "refresh-git") {
      expect(effect.workspace).toBe("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6");
      expect(effect.reason).toBe("git.changed");
    }
  });

  it("still maps file/workspace families and ignores the rest", () => {
    expect(eventEffect(frame("file.changed")).kind).toBe("refresh-files");
    expect(eventEffect(frame("workspace.opened")).kind).toBe("refresh-workspaces");
    expect(eventEffect(frame("agent.event")).kind).toBe("ignore");
  });
});
