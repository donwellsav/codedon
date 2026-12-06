import { describe, expect, it } from "vitest";

import { emptyTabs, openTab } from "../tabs";

describe("preview tabs", () => {
  it("reuses one preview slot and pins on a normal open", () => {
    const first = openTab(emptyTabs, "ws-1", "README.md", true);
    expect(first.tabs[0]?.pinned).toBe(false);
    const second = openTab(first, "ws-1", "src/main.rs", true);
    expect(second.tabs).toHaveLength(1);
    expect(second.tabs[0]?.path).toBe("src/main.rs");
    const pinned = openTab(second, "ws-1", "src/lib.rs", false);
    expect(pinned.tabs).toHaveLength(2);
    expect(pinned.tabs.find((tab) => tab.path === "src/main.rs")?.pinned).toBe(false);
    expect(pinned.tabs.find((tab) => tab.path === "src/lib.rs")?.pinned).toBe(true);
  });

  it("pins an existing preview when it is opened normally", () => {
    const preview = openTab(emptyTabs, "ws-1", "README.md", true);
    const pinned = openTab(preview, "ws-1", "README.md", false);
    expect(pinned.tabs[0]?.pinned).toBe(true);
    expect(pinned.activeId).toBe(preview.activeId);
  });
});
