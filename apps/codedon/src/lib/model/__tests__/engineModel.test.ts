import { describe, expect, it } from "vitest";

import {
  canQueryEngine,
  connectionView,
  contractPair,
  diagnosticsText,
  engineVersionLabel,
  failureSummary,
  formatDuration,
} from "../engineModel";
import type { EngineStatus } from "../../api/generated/EngineStatus";

const ready: EngineStatus = {
  state: "ready",
  source: "spawned",
  attempt: 0,
  nextRetryInMs: null,
  lastError: null,
  health: {
    engineVersion: "0.1.0",
    engineState: "ready",
    contractVersion: "v1",
    schemaRevision: 3,
    dbUserVersion: 3,
    pid: 10,
    startedAt: "2026-12-02T11:41:42.123Z",
    uptimeMs: 10,
    dataDir: null,
    registeredWorkspaces: null,
    openWorkspaces: null,
    watcherRoots: null,
    ringEntries: null,
  },
  restartDeferredReason: null,
  diagnostics: null,
  shellContractVersion: "v1",
  shellVersion: "0.1.0",
};

describe("connectionView", () => {
  it("reports 'unknown' before the shell has a status (never ready)", () => {
    const view = connectionView(null);
    expect(view.state).toBe("unknown");
    expect(view.label).toBe("Connecting");
    expect(view.tone).toBe("busy");
    expect(canQueryEngine(null)).toBe(false);
  });

  it("maps ready with the engine version and contract pair", () => {
    const view = connectionView(ready);
    expect(view.state).toBe("ready");
    expect(view.tone).toBe("ok");
    expect(view.banner).toBe(false);
    expect(view.detail).toContain("engine 0.1.0");
    expect(canQueryEngine(ready)).toBe(true);
    expect(contractPair(ready)).toBe("shell v1 · engine v1");
    expect(engineVersionLabel(ready)).toBe("0.1.0");
  });

  it("flags a degraded engine as warn, not ok", () => {
    const degraded: EngineStatus = {
      ...ready,
      health: ready.health === null ? null : { ...ready.health, engineState: "degraded" },
    };
    const view = connectionView(degraded);
    expect(view.tone).toBe("warn");
    expect(view.banner).toBe(true);
    expect(view.label).toContain("degraded");
  });

  it("shows the retry countdown while restarting", () => {
    const restarting: EngineStatus = {
      ...ready,
      state: "restarting",
      health: null,
      attempt: 2,
      nextRetryInMs: 4000,
      lastError: { code: "engine_unavailable", message: "connection refused", retryable: true },
    };
    const view = connectionView(restarting);
    expect(view.state).toBe("restarting");
    expect(view.tone).toBe("warn");
    expect(view.detail).toContain("4.0 s");
    expect(view.detail).toContain("attempt 2");
  });

  it("shows a deferred restart as its own reason", () => {
    const restarting: EngineStatus = {
      ...ready,
      state: "restarting",
      health: null,
      restartDeferredReason: "engine restart deferred while work is active",
    };
    expect(connectionView(restarting).detail).toContain("deferred");
  });

  it("fails loudly with the error code", () => {
    const failed: EngineStatus = {
      ...ready,
      state: "failed",
      health: null,
      lastError: {
        code: "engine_contract_mismatch",
        message: "engine contract v2 does not match this shell's v1",
        retryable: false,
      },
      diagnostics: {
        dataDir: "/data",
        recordPath: "/data/engine.json",
        logPath: "/data/engine.log",
        stderrTail: ["line one", "line two"],
        engineBinary: "/bin/codedond",
        failures: 5,
      },
    };
    const view = connectionView(failed);
    expect(view.tone).toBe("error");
    expect(view.banner).toBe(true);
    expect(view.detail).toContain("engine_contract_mismatch");
    const summary = failureSummary(failed);
    expect(summary).not.toBeNull();
    if (summary === null) {
      return;
    }
    expect(summary.failures).toBe(5);
    expect(summary.stderrTail).toHaveLength(2);
    const text = diagnosticsText(summary);
    expect(text).toContain("engine_contract_mismatch");
    expect(text).toContain("line two");
  });

  it("has no failure summary unless the engine failed", () => {
    expect(failureSummary(ready)).toBeNull();
    expect(failureSummary(null)).toBeNull();
  });
});

describe("formatDuration", () => {
  it("formats milliseconds, seconds and minutes", () => {
    expect(formatDuration(250)).toBe("250 ms");
    expect(formatDuration(1200)).toBe("1.2 s");
    expect(formatDuration(60_000)).toBe("1 m 0 s");
    expect(formatDuration(95_000)).toBe("1 m 35 s");
    expect(formatDuration(null)).toBe("unknown");
    expect(formatDuration(Number.NaN)).toBe("unknown");
  });
});
