import { describe, expect, it } from "vitest";

import { initialState, listingKey, reducer, type ShellState } from "../shellReducer";
import type { EngineStatus } from "../../api/generated/EngineStatus";

const readyStatus: EngineStatus = {
  state: "ready",
  source: "attached",
  attempt: 0,
  nextRetryInMs: null,
  lastError: null,
  health: null,
  restartDeferredReason: null,
  diagnostics: null,
  shellContractVersion: "v1",
  shellVersion: "0.1.0",
};

const entry = {
  path: "src/main.rs",
  kind: "file" as const,
  meta: { size: 1 },
};

function withRoot(): ShellState {
  return reducer(
    reducer(initialState, { type: "tree/ensure-root", workspace: "ws-1", name: "project" }),
    {
      type: "tree/listing",
      workspace: "ws-1",
      path: "",
      entries: [
        { path: "src", kind: "directory", meta: { size: 0 } },
        entry,
        { path: "dist", kind: "directory", meta: { size: 0 }, ignored: true },
      ],
      truncated: false,
    },
  );
}

describe("the shell reducer", () => {
  it("starts in an honest 'no data yet' state", () => {
    expect(initialState.engine.status).toBeNull();
    expect(initialState.workspaces.status).toBe("idle");
    expect(initialState.transportKind).toBe("unavailable");
    expect(initialState.paletteOpen).toBe(false);
  });

  it("applies engine status and clears a poll error", () => {
    const errored = reducer(initialState, { type: "engine/poll-error", message: "boom" });
    expect(errored.engine.pollError).toBe("boom");
    const healthy = reducer(errored, { type: "engine/status", status: readyStatus });
    expect(healthy.engine.pollError).toBeNull();
    expect(healthy.engine.status?.state).toBe("ready");
  });

  it("loads a listing into the tree and expands its parent", () => {
    const state = withRoot();
    const key = listingKey("ws-1", "");
    expect(state.listings[key]?.status).toBe("loaded");
    expect(state.listings[key]?.entries).toHaveLength(3);
    expect(state.tree.roots).toHaveLength(1);
    expect(state.tree.roots[0]?.children.map((node) => node.name)).toEqual([
      "dist",
      "src",
      "main.rs",
    ]);
    expect(state.expanded).toContain("ws-1:");
  });

  it("keeps ignored entries visible but flagged", () => {
    const state = withRoot();
    const ignored = state.tree.roots[0]?.children.find((node) => node.path === "dist");
    expect(ignored?.ignored).toBe(true);
  });

  it("toggles expansion purely", () => {
    const state = withRoot();
    const toggled = reducer(state, { type: "tree/toggle", id: "ws-1:src" });
    expect(toggled.expanded).toContain("ws-1:src");
    const again = reducer(toggled, { type: "tree/toggle", id: "ws-1:src" });
    expect(again.expanded).not.toContain("ws-1:src");
  });

  it("opens a tab, activates it, and closes back to the neighbour", () => {
    const opened = reducer(withRoot(), {
      type: "tabs/open",
      workspace: "ws-1",
      path: "src/main.rs",
    });
    expect(opened.tabs.tabs).toHaveLength(1);
    expect(opened.tabs.activeId).toBe("ws-1:src/main.rs");
    const second = reducer(opened, { type: "tabs/open", workspace: "ws-1", path: "src/lib.rs" });
    expect(second.tabs.tabs).toHaveLength(2);
    const closed = reducer(second, { type: "tabs/close", id: "ws-1:src/lib.rs" });
    expect(closed.tabs.tabs).toHaveLength(1);
    expect(closed.tabs.activeId).toBe("ws-1:src/main.rs");
  });

  it("tracks a document through open → edit → save and removes it when its tab closes", () => {
    const opened = reducer(withRoot(), {
      type: "tabs/open",
      workspace: "ws-1",
      path: "src/main.rs",
    });
    // The tab open seeds a loading document; the engine's answer fills it in.
    expect(opened.documents["ws-1:src/main.rs"]?.status).toBe("loading");
    const loaded = reducer(opened, {
      type: "document/opened",
      tabId: "ws-1:src/main.rs",
      response: {
        workspace: "ws-1",
        path: "src/main.rs",
        document_id: "buf_0192f3c4a5b67c8d9e0fa1b2c3d4e5fb",
        entry: { path: "src/main.rs", kind: "file", meta: { size: 12 } },
        meta: {
          encoding: "utf-8",
          eol: "lf",
          lossy: false,
          writable: true,
          tier: "t1",
          tier_reasons: [],
          line_count: 1,
          line_index_ready: true,
        },
        content: "fn main() {}\n",
        eol_map: "1:lf",
        line_separator: "\n",
        truncated: false,
        revision: 1,
      },
    });
    expect(loaded.documents["ws-1:src/main.rs"]?.text).toBe("fn main() {}\n");
    expect(loaded.documents["ws-1:src/main.rs"]?.dirty).toBe(false);
    const edited = reducer(loaded, {
      type: "document/changed",
      tabId: "ws-1:src/main.rs",
      text: "fn main() { todo!() }\n",
    });
    expect(edited.documents["ws-1:src/main.rs"]?.dirty).toBe(true);
    // Undo back to the saved text is clean again (the dirty flag compares to `savedText`, not a bit).
    const undone = reducer(edited, {
      type: "document/changed",
      tabId: "ws-1:src/main.rs",
      text: "fn main() {}\n",
    });
    expect(undone.documents["ws-1:src/main.rs"]?.dirty).toBe(false);
    const closed = reducer(loaded, { type: "tabs/close", id: "ws-1:src/main.rs" });
    expect(closed.documents["ws-1:src/main.rs"]).toBeUndefined();
  });

  it("opens the palette in a mode and records command history", () => {
    const palette = reducer(initialState, { type: "palette/open", mode: "quickopen" });
    expect(palette.paletteOpen).toBe(true);
    expect(palette.paletteMode).toBe("quickopen");
    const used = reducer(palette, { type: "commands/used", command: "quick.open" });
    expect(used.recentCommands).toEqual(["quick.open"]);
    const again = reducer(used, { type: "commands/used", command: "quick.open" });
    expect(again.recentCommands).toEqual(["quick.open"]);
    const two = reducer(again, { type: "commands/used", command: "command.palette" });
    expect(two.recentCommands).toEqual(["command.palette", "quick.open"]);
    expect(reducer(two, { type: "palette/close" }).paletteOpen).toBe(false);
  });

  it("keeps a pending multi-stroke prefix and clears it on close", () => {
    const pending = reducer(initialState, { type: "chord/pending", prefix: "Mod+K" });
    expect(pending.pendingChord).toBe("Mod+K");
    expect(reducer(pending, { type: "palette/close" }).pendingChord).toBeNull();
  });

  it("announces a gap and clears the flag after the resync", () => {
    const gapped = reducer(initialState, { type: "gap", reason: "dropped", dropped: 12 });
    expect(gapped.gap?.count).toBe(1);
    expect(gapped.gap?.refreshing).toBe(true);
    expect(gapped.announcement).toContain("Events were missed");
    const resynced = reducer(gapped, { type: "gap/refreshed" });
    expect(resynced.gap?.refreshing).toBe(false);
  });

  it("marks workspace load errors instead of pretending the list is empty", () => {
    const errored = reducer(initialState, {
      type: "workspaces/error",
      message: "engine_unavailable",
    });
    expect(errored.workspaces.status).toBe("error");
    expect(errored.workspaces.error).toBe("engine_unavailable");
    // An empty list is a distinct, successful state.
    const empty = reducer(initialState, { type: "workspaces/loaded", items: [] });
    expect(empty.workspaces.status).toBe("loaded");
    expect(empty.workspaces.error).toBeNull();
  });

  it("is a pure reducer: the previous state object is not mutated", () => {
    const before = JSON.parse(JSON.stringify(initialState)) as ShellState;
    reducer(initialState, { type: "workspaces/loading" });
    expect(initialState).toEqual(before);
  });
});
