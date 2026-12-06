import { describe, expect, it } from "vitest";

import {
  MATRIX_ROWS,
  categoryFromToolKind,
  policyRoute,
  policyReason,
  previewPending,
} from "../policyPreview";
import type { AgentPermissionView } from "../wire";

function permission(overrides: Partial<AgentPermissionView> = {}): AgentPermissionView {
  return {
    request_id: "perm-1",
    category: "write",
    inside_cwd: true,
    tool_title: "Write README.md",
    locations: ["README.md"],
    options: [],
    at: "2026-12-06T00:00:00.000Z",
    ...overrides,
  };
}

describe("policy dry-run", () => {
  it("mirrors the engine's 18-cell route table", () => {
    expect(MATRIX_ROWS).toHaveLength(6);
    const matrix = (["read-only", "workspace-write", "full"] as const).flatMap((policy) =>
      MATRIX_ROWS.map((row) => policyRoute(policy, row.category, row.inside ?? false)),
    );
    expect(matrix).toHaveLength(18);
    expect(matrix.filter((route) => route === "allow")).toHaveLength(9);
    expect(matrix.filter((route) => route === "prompt")).toHaveLength(4);
    expect(matrix.filter((route) => route === "deny")).toHaveLength(5);
    expect(policyRoute("read-only", "read", false)).toBe("allow");
    expect(policyRoute("workspace-write", "write", true)).toBe("allow");
    expect(policyRoute("workspace-write", "write", false)).toBe("prompt");
    expect(policyRoute("full", "exec", false)).toBe("allow");
  });

  it("maps tool kinds fail-closed and keeps the engine's reason sentences", () => {
    expect(categoryFromToolKind("search")).toBe("read");
    expect(categoryFromToolKind("DELETE")).toBe("write");
    expect(categoryFromToolKind("execute")).toBe("exec");
    expect(categoryFromToolKind("fetch")).toBe("network");
    expect(categoryFromToolKind("mystery")).toBe("other");
    expect(categoryFromToolKind(undefined)).toBe("other");
    expect(policyReason("workspace-write", "write", false, "prompt")).toContain("outside");
  });

  it("previews pending requests and marks only the changed routes", () => {
    const rows = previewPending(
      [permission(), permission({ request_id: "perm-2", category: "read" })],
      "workspace-write",
      "read-only",
    );
    expect(rows[0]).toMatchObject({ current: "allow", proposed: "deny", changed: true });
    expect(rows[1]).toMatchObject({ current: "allow", proposed: "allow", changed: false });
  });
});
