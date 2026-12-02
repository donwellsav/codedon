import { describe, expect, it } from "vitest";

import {
  DEFAULT_GEOMETRY,
  clampRatio,
  geometry,
  isTermSessionId,
  layout,
  newTermSessionId,
  removeLeaf,
  sessions,
  singlePaneTab,
  splitGeometry,
  splitLeaf,
} from "../panes";

describe("durable terminal ids", () => {
  it("mints term-<ULID> ids that sort by creation time", () => {
    const early = newTermSessionId(1_700_000_000_000, () => 0);
    const later = newTermSessionId(1_700_000_000_001, () => 0);
    expect(early).toMatch(/^term-[0-9A-HJKMNP-TV-Z]{26}$/);
    expect(early.length).toBe(31);
    expect(isTermSessionId(early)).toBe(true);
    expect(early < later).toBe(true);
  });

  it("mints unique ids from the random source", () => {
    let counter = 0;
    const random = () => {
      counter += 1;
      return (counter % 32) / 32;
    };
    const first = newTermSessionId(1_700_000_000_000, random);
    const second = newTermSessionId(1_700_000_000_000, random);
    expect(first).not.toBe(second);
  });

  it("rejects the wrong prefix, length, alphabet and timestamp overflow", () => {
    expect(isTermSessionId("sess-01ARZ3NDEKTSV4RRFFQ69G5FAV")).toBe(false);
    expect(isTermSessionId("term-01ARZ3NDEKTSV4RRFFQ69G5FA")).toBe(false);
    expect(isTermSessionId("term-81ARZ3NDEKTSV4RRFFQ69G5FAV")).toBe(false);
    expect(isTermSessionId("term-01ARZ3NDEKTSV4RRFFQ69G5FAI")).toBe(false);
    expect(isTermSessionId("term-01arz3ndektsv4rrffq69g5fav")).toBe(true);
  });
});

describe("geometry and split math", () => {
  it("validates and refuses zero or oversized panes", () => {
    expect(geometry(80, 24)).toEqual({ cols: 80, rows: 24 });
    expect(() => geometry(0, 24)).toThrow();
    expect(() => geometry(80, 0)).toThrow();
    expect(() => geometry(1001, 24)).toThrow();
    expect(() => geometry(Number.NaN, 24)).toThrow();
  });

  it("clamps the split ratio and never produces a zero side", () => {
    expect(clampRatio(-1)).toBe(0.1);
    expect(clampRatio(2)).toBe(0.9);
    expect(clampRatio(Number.NaN)).toBe(0.5);
    const parent = geometry(200, 60);
    for (const ratio of [-1, 0, 0.05, 0.5, 0.95, 1, 2, Number.NaN]) {
      const [first, second] = splitGeometry(parent, "horizontal", ratio);
      expect(first.cols + second.cols).toBe(200);
      expect(second.cols).toBeGreaterThanOrEqual(1);
      expect(first.rows).toBe(60);
    }
    const [top, bottom] = splitGeometry(parent, "vertical", 0.5);
    expect(top.rows + bottom.rows).toBe(60);
  });
});

describe("pane tree", () => {
  it("splits a leaf and reports sessions left to right", () => {
    const a = newTermSessionId(1, () => 0);
    const b = newTermSessionId(2, () => 0.5);
    const tree = singlePaneTab("tab-1", a);
    expect(sessions(tree)).toEqual([a]);
    expect(splitLeaf(tree, a, "horizontal", 0.5, b)).toBe(true);
    expect(sessions(tree)).toEqual([a, b]);
    expect(
      splitLeaf(
        tree,
        newTermSessionId(3, () => 0),
        "vertical",
        0.5,
        b,
      ),
    ).toBe(false);
  });

  it("removes a leaf and collapses the split", () => {
    const a = newTermSessionId(1, () => 0);
    const b = newTermSessionId(2, () => 0.5);
    const tree = singlePaneTab("tab-1", a);
    splitLeaf(tree, a, "vertical", 0.5, b);
    expect(removeLeaf(tree, b)).toBe(true);
    expect(sessions(tree)).toEqual([a]);
    expect(tree.root.kind).toBe("leaf");
    expect(removeLeaf(tree, b)).toBe(false);
  });

  it("lays the tree out from a root box", () => {
    const a = newTermSessionId(1, () => 0);
    const b = newTermSessionId(2, () => 0.5);
    const tree = singlePaneTab("tab-1", a, DEFAULT_GEOMETRY);
    splitLeaf(tree, a, "horizontal", 0.5, b);
    layout(tree, geometry(200, 60));
    expect(tree.root.kind).toBe("split");
    if (tree.root.kind === "split") {
      expect(tree.root.first.geometry.cols + tree.root.second.geometry.cols).toBe(200);
    }
  });
});
