import { describe, expect, it } from "vitest";

import {
  applySelection,
  diffRow,
  diffRows,
  diffTotals,
  probeRowLabel,
  probeSummary,
  probeVerdict,
  stageStatus,
  stageSummary,
  tierBadge,
} from "../changes";
import type { FileDiff } from "../api/generated/FileDiff";
import type { StageProbeRow } from "../api/generated/StageProbeRow";
import type { StageView } from "../api/generated/StageView";

function file(overrides: Partial<FileDiff> = {}): FileDiff {
  return {
    old_path: "src/lib.rs",
    new_path: "src/lib.rs",
    old_digest: "a".repeat(64),
    hunks: [
      {
        old_start: 1,
        old_lines: 3,
        new_start: 1,
        new_lines: 4,
        lines: [
          { kind: "context", text: "fn value() {" },
          { kind: "removed", text: "    1" },
          { kind: "added", text: "    2" },
          { kind: "added", text: "    3" },
        ],
      },
    ],
    ...overrides,
  };
}

function stage(overrides: Partial<StageView> = {}): StageView {
  return {
    id: "stage-1",
    root: "workspace:test",
    kind: "git-worktree",
    status: "ready",
    files: 12,
    bytes: 4096,
    changed: 2,
    created_at: "2026-12-02T11:41:42.123Z",
    tier: "t2",
    backend: "staged+job",
    limitations: ["network access is OPEN at this tier"],
    ...overrides,
  };
}

function probe(overrides: Partial<StageProbeRow> = {}): StageProbeRow {
  return {
    id: "process_limit",
    expected: "record",
    observed: "record",
    pass: true,
    detail: "not applied",
    ...overrides,
  };
}

describe("the changes view-model", () => {
  it("classifies a diff by its sides and counts lines", () => {
    const row = diffRow(file());
    expect(row).toMatchObject({ path: "src/lib.rs", change: "modified", added: 2, removed: 1 });
    expect(diffRow(file({ old_path: null })).change).toBe("added");
    expect(diffRow(file({ new_path: null })).change).toBe("deleted");
  });

  it("totals files and lines without a percentage", () => {
    const totals = diffTotals(diffRows([file(), file({ old_path: null, new_path: "new.rs" })]));
    expect(totals.files).toBe(2);
    expect(totals.added).toBe(4);
    expect(totals.addedFiles).toBe(1);
  });

  it("sends accept paths and skip decisions the engine's apply understands", () => {
    const rows = diffRows([file(), file({ old_path: null, new_path: "new.rs" })]);
    const selection = applySelection(rows, new Set(["src/lib.rs", "new.rs"]), new Set(["new.rs"]));
    expect(selection.paths).toEqual(["src/lib.rs"]);
    expect(selection.decisions).toEqual([{ path: "new.rs", decision: "skip" }]);
  });

  it("shows the measured tier, backend and caveats as the view carries them", () => {
    const badge = tierBadge(stage());
    expect(badge.tier).toBe("T2");
    expect(badge.backend).toBe("staged+job");
    expect(badge.caveats[0]).toContain("network access is OPEN");
    expect(stageSummary(stage())).toContain("12 file(s)");
    expect(stageStatus("ready")).toEqual({ label: "Ready", tone: "ok" });
    expect(stageStatus("stale")).toEqual({ label: "Stale", tone: "fail" });
    expect(stageStatus("deleted")).toEqual({ label: "Deleted", tone: "fail" });
  });

  it("labels the probe rows and never upgrades a record to a denial", () => {
    expect(probeRowLabel(probe())).toBe("Process limits");
    expect(probeVerdict(probe())).toBe("recorded");
    expect(probeVerdict(probe({ observed: "deny" }))).toBe("denied");
    expect(probeVerdict(probe({ observed: "allow" }))).toBe("allowed");
    expect(
      probeSummary([probe({ id: "stage_write", observed: "allow" }), probe()], "t2"),
    ).toContain("recorded, not claimed");
  });
});
