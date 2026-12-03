import { describe, expect, it } from "vitest";

import { COMMAND_IDS, COMMANDS } from "../commands";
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

describe("the command vocabulary", () => {
  it("has a unique, complete id set and a label for every command", () => {
    expect(new Set(COMMAND_IDS).size).toBe(COMMAND_IDS.length);
    for (const id of COMMAND_IDS) {
      expect(COMMANDS[id].label.length).toBeGreaterThan(0);
      expect(COMMANDS[id].category.length).toBeGreaterThan(0);
      expect(COMMANDS[id].keywords.length).toBeGreaterThan(0);
    }
    expect(COMMAND_IDS).toContain("command.palette");
    expect(COMMAND_IDS).toContain("quick.open");
    expect(COMMAND_IDS).toContain("settings.open");
    expect(COMMAND_IDS).toContain("keymap.open");
  });

  it("keeps chords out of the spec (they come from the keymap snapshot)", () => {
    for (const id of COMMAND_IDS) {
      expect("chord" in COMMANDS[id]).toBe(false);
    }
  });

  it("declares a closed availability reason for every command", () => {
    const allowed = new Set([
      "always",
      "whenTab",
      "whenWorkspace",
      "whenWorkspaceTrusted",
      "whenEngineReady",
    ]);
    for (const id of COMMAND_IDS) {
      expect(allowed.has(COMMANDS[id].when)).toBe(true);
    }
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
