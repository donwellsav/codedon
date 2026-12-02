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

  it("clears the preview when its tab closes", () => {
    const opened = reducer(withRoot(), {
      type: "tabs/open",
      workspace: "ws-1",
      path: "src/main.rs",
    });
    const loaded = reducer(opened, {
      type: "preview/loaded",
      tabId: "ws-1:src/main.rs",
      content: "fn main() {}",
      truncated: false,
    });
    expect(loaded.preview.content).toBe("fn main() {}");
    const closed = reducer(loaded, { type: "tabs/close", id: "ws-1:src/main.rs" });
    expect(closed.preview.status).toBe("idle");
    expect(closed.preview.tabId).toBeNull();
  });

  it("handles the shared UiAction vocabulary", () => {
    const palette = reducer(initialState, { type: "ui", action: { kind: "openCommandPalette" } });
    expect(palette.paletteOpen).toBe(true);
    const hidden = reducer(palette, { type: "ui", action: { kind: "toggleSidebar" } });
    expect(hidden.sidebarVisible).toBe(false);
    const about = reducer(hidden, { type: "ui", action: { kind: "showAbout" } });
    expect(about.aboutOpen).toBe(true);
    // Side-effect-only intents leave the render state alone.
    expect(reducer(about, { type: "ui", action: { kind: "restartEngine" } })).toEqual(about);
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
