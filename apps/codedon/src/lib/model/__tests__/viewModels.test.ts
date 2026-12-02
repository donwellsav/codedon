import { describe, expect, it } from "vitest";

import { PALETTE_ITEMS, isMacPlatform, rankPalette } from "../palette";
import { activateTab, closeTab, cycleTab, openTab, tabTitle, emptyTabs } from "../tabs";
import {
  childNodes,
  defaultExpanded,
  ensureRoot,
  withListing,
  visibleRows,
  emptyTree,
} from "../tree";
import { eventEffect } from "../../api/events";

describe("palette ranking", () => {
  it("returns the full list, in declaration order, for an empty query", () => {
    expect(rankPalette("")).toEqual(PALETTE_ITEMS);
    expect(rankPalette("   ")).toEqual(PALETTE_ITEMS);
  });

  it("ranks a label prefix above a keyword match", () => {
    const ranked = rankPalette("open");
    expect(ranked[0]?.label).toContain("Open Workspace");
    const restart = rankPalette("recon");
    expect(restart.map((item) => item.kind)).toContain("restartEngine");
  });

  it("is case-insensitive and deterministic", () => {
    expect(rankPalette("COMMAND")).toEqual(rankPalette("command"));
    expect(rankPalette("about")).toEqual(rankPalette("about"));
  });

  it("returns nothing for a query that matches nothing", () => {
    expect(rankPalette("zzzz")).toEqual([]);
  });

  it("has a stable, documented action set", () => {
    const kinds = PALETTE_ITEMS.map((item) => item.kind);
    expect(new Set(kinds).size).toBe(kinds.length);
    expect(kinds).toContain("openWorkspaceDialog");
    expect(kinds).toContain("showAbout");
  });

  it("detects macOS for shortcut labels", () => {
    expect(isMacPlatform("Mozilla/5.0 (Macintosh; Intel Mac OS X 15_0)")).toBe(true);
    expect(isMacPlatform("Mozilla/5.0 (Windows NT 10.0; Win64; x64)")).toBe(false);
  });
});

describe("tabs", () => {
  it("titles a tab from the last path segment", () => {
    expect(tabTitle("src/main.rs")).toBe("main.rs");
    expect(tabTitle("a/b/c.txt")).toBe("c.txt");
    expect(tabTitle("")).toBe("(root)");
  });

  it("opening the same file twice focuses the existing tab", () => {
    const first = openTab(emptyTabs, "ws", "a.ts");
    const second = openTab(first, "ws", "a.ts");
    expect(second.tabs).toHaveLength(1);
    expect(second.activeId).toBe("ws:a.ts");
  });

  it("closing the active tab activates the neighbour", () => {
    const first = openTab(emptyTabs, "ws", "a.ts");
    const second = openTab(first, "ws", "b.ts");
    const third = openTab(second, "ws", "c.ts");
    const closed = closeTab(third, "ws:b.ts");
    expect(closed.tabs.map((tab) => tab.title)).toEqual(["a.ts", "c.ts"]);
  });

  it("closing an inactive tab keeps the active one", () => {
    const first = openTab(emptyTabs, "ws", "a.ts");
    const second = openTab(first, "ws", "b.ts");
    const closed = closeTab(second, "ws:a.ts");
    expect(closed.activeId).toBe("ws:b.ts");
  });

  it("activating an unknown tab is a no-op", () => {
    const state = openTab(emptyTabs, "ws", "a.ts");
    expect(activateTab(state, "ws:nope.ts")).toBe(state);
  });

  it("cycles tabs with wrap-around", () => {
    const first = openTab(emptyTabs, "ws", "a.ts");
    const second = openTab(first, "ws", "b.ts");
    expect(cycleTab(second, 1).activeId).toBe("ws:a.ts");
    expect(cycleTab(second, -1).activeId).toBe("ws:a.ts");
  });
});

describe("tree", () => {
  const entries = [
    { path: "b.txt", kind: "file" as const, meta: { size: 1 } },
    { path: "a", kind: "directory" as const, meta: { size: 0 } },
    { path: "a.txt", kind: "file" as const, meta: { size: 2 } },
  ];

  it("orders directories first, then names naturally", () => {
    const nodes = childNodes("ws", entries);
    expect(nodes.map((node) => node.name)).toEqual(["a", "a.txt", "b.txt"]);
  });

  it("lists a directory's children and marks truncation", () => {
    const state = withListing(ensureRoot(emptyTree, "ws", "project"), "ws", "", entries, true);
    const root = state.roots.find((node) => node.workspace === "ws");
    expect(root?.truncated).toBe(true);
    expect(root?.children).toHaveLength(3);
  });

  it("flattens only expanded rows", () => {
    const ensured = ensureRoot(emptyTree, "ws", "project");
    const state = withListing(
      ensured,
      "ws",
      "",
      [{ path: "src", kind: "directory", meta: { size: 0 } }],
      false,
    );
    const collapsed = visibleRows(state, "ws", new Set());
    expect(collapsed).toHaveLength(1);
    expect(collapsed[0]?.expandable).toBe(true);
  });

  it("defaults to the workspace root expanded", () => {
    const state = ensureRoot(emptyTree, "ws", "project");
    expect(defaultExpanded(state)).toEqual(new Set(["ws:"]));
  });
});

describe("the SSE frame effect rule", () => {
  it("a gap always means refresh, never silence", () => {
    expect(
      eventEffect({ kind: "gap", gap: { id: "evt_1", reason: "dropped", dropped: 3 } }),
    ).toEqual({ kind: "refresh-workspaces", reason: "gap:dropped" });
  });

  it("workspace events refresh workspaces", () => {
    const effect = eventEffect({
      kind: "event",
      event: {
        id: "evt_2",
        seq: 1,
        type: "workspace.opened",
        workspace: null,
        ts: "2026-12-02T11:41:42.123Z",
        payload: {},
      },
    });
    expect(effect.kind).toBe("refresh-workspaces");
  });

  it("file events refresh the affected workspace", () => {
    const effect = eventEffect({
      kind: "event",
      event: {
        id: "evt_3",
        seq: 2,
        type: "file.changed",
        workspace: "ws-1",
        ts: "2026-12-02T11:41:42.123Z",
        payload: {},
      },
    });
    expect(effect).toEqual({ kind: "refresh-files", workspace: "ws-1", reason: "file.changed" });
  });

  it("unknown event families are ignored deliberately", () => {
    const effect = eventEffect({
      kind: "event",
      event: {
        id: "evt_4",
        seq: 3,
        type: "agent.updated",
        workspace: null,
        ts: "2026-12-02T11:41:42.123Z",
        payload: {},
      },
    });
    expect(effect.kind).toBe("ignore");
  });
});
