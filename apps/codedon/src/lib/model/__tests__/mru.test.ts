/**
 * The MRU tab switcher's pure model (phase B8.11): use order, the frozen switcher session, the
 * persisted record codec and the reducer integration (open/activate/close keep the order live).
 */
import { describe, expect, it } from "vitest";

import {
  MRU_RECORD_VERSION,
  emptyMru,
  fromMruRecord,
  pruneMru,
  stepSwitcher,
  switcherOrder,
  switcherTarget,
  toMruRecord,
  touchMru,
} from "../mru";
import { initialState, reducer } from "../shellReducer";

describe("MRU model", () => {
  it("moves an id to the front, deduplicates and caps", () => {
    expect(touchMru([], "a")).toEqual(["a"]);
    expect(touchMru(["b", "a"], "a")).toEqual(["a", "b"]);
    expect(touchMru(["b", "a"], "c")).toEqual(["c", "b", "a"]);
    expect(
      touchMru(
        Array.from({ length: 60 }, (_, index) => `t${index}`),
        "new",
        5,
      ),
    ).toEqual(["new", "t0", "t1", "t2", "t3"]);
  });

  it("prunes closed tabs and appends tabs the record did not know", () => {
    expect(pruneMru(["a", "b", "c"], ["c", "d", "a"])).toEqual(["a", "c", "d"]);
    expect(pruneMru([], ["a"])).toEqual(["a"]);
  });

  it("freezes the switcher order with the active tab first and no duplicates", () => {
    expect(switcherOrder(["b", "a", "c"], ["a", "b", "c", "d"], "b")).toEqual(["b", "a", "c", "d"]);
    expect(switcherOrder(["x", "a"], ["a", "b"], "a")).toEqual(["a", "b"]);
    expect(switcherOrder(["x"], ["a", "b"], null)).toEqual(["a", "b"]);
  });

  it("steps and wraps in both directions", () => {
    expect(stepSwitcher(0, 3, 1)).toBe(1);
    expect(stepSwitcher(2, 3, 1)).toBe(0);
    expect(stepSwitcher(0, 3, -1)).toBe(2);
    expect(stepSwitcher(0, 0, 1)).toBe(0);
    expect(switcherTarget({ open: true, order: ["a", "b"], index: 1 })).toBe("b");
    expect(switcherTarget({ open: true, order: [], index: 0 })).toBeNull();
  });

  it("round-trips the versioned record and refuses malformed or stale data", () => {
    const record = toMruRecord(["a", "a", "b", ""]);
    expect(record).toEqual({ version: MRU_RECORD_VERSION, order: ["a", "b"] });
    expect(fromMruRecord(JSON.stringify(record))).toEqual(["a", "b"]);
    expect(fromMruRecord("not json")).toBeNull();
    expect(fromMruRecord(JSON.stringify({ version: 99, order: ["a"] }))).toBeNull();
    expect(fromMruRecord(JSON.stringify({ version: 1, order: "a" }))).toBeNull();
    expect(fromMruRecord(JSON.stringify({ version: 1, order: ["a", 7, "b", "a"] }))).toEqual([
      "a",
      "b",
    ]);
    expect(fromMruRecord(null)).toBeNull();
  });
});

const tab = (name: string): { workspace: string; path: string } => ({
  workspace: "ws",
  path: name,
});

describe("MRU reducer integration", () => {
  it("touches on open/activate, prunes on close and keeps the switcher valid", () => {
    let state = initialState;
    state = reducer(state, { type: "tabs/open", ...tab("a.ts") });
    state = reducer(state, { type: "tabs/open", ...tab("b.ts") });
    expect(state.mru.order).toEqual(["ws:b.ts", "ws:a.ts"]);
    state = reducer(state, { type: "tabs/activate", id: "ws:a.ts" });
    expect(state.mru.order).toEqual(["ws:a.ts", "ws:b.ts"]);
    state = reducer(state, {
      type: "mru/switcher",
      switcher: { open: true, order: ["ws:a.ts", "ws:b.ts"], index: 1 },
    });
    expect(state.mru.switcher?.index).toBe(1);
    state = reducer(state, { type: "tabs/close", id: "ws:b.ts" });
    expect(state.mru.order).toEqual(["ws:a.ts"]);
    expect(state.mru.switcher?.order).toEqual(["ws:a.ts"]);
    expect(state.mru.switcher?.index).toBe(0);
    state = reducer(state, { type: "mru/switcher", switcher: null });
    expect(state.mru.switcher).toBeNull();
  });

  it("restores a persisted order pruned to the open tabs", () => {
    let state = initialState;
    state = reducer(state, { type: "tabs/open", ...tab("a.ts") });
    state = reducer(state, { type: "tabs/open", ...tab("b.ts") });
    state = reducer(state, {
      type: "mru/restore",
      order: ["ws:a.ts", "ws:closed.ts", "ws:b.ts"],
    });
    expect(state.mru.order).toEqual(["ws:a.ts", "ws:b.ts"]);
    expect(state.mru.switcher).toBeNull();
    expect(emptyMru.order).toEqual([]);
  });
});
