/**
 * Gap phase reposcrap watch/index view-model tests: the pure labels the Scrapbooks surface paints
 * for the persisted index state, the update flag and the clone watcher's honesty. No DOM.
 */
import { describe, expect, it } from "vitest";

import type { ReposcrapBookView, ReposcrapIndexView, ReposcrapWatcherView } from "../reposcrap";
import { indexStateLabel, updateAvailableLabel, watcherLabel } from "../reposcrap";

function index(overrides: Partial<ReposcrapIndexView> = {}): ReposcrapIndexView {
  return {
    state: "ready",
    commit: "0123456789abcdef0123456789abcdef01234567",
    rows: 4_210,
    files: 12,
    candidates: 3,
    indexed_at: "2026-12-03T11:30:05.000Z",
    db_bytes: 2_097_152,
    truncated: false,
    ...overrides,
  };
}

function book(overrides: Partial<ReposcrapBookView> = {}): ReposcrapBookView {
  return {
    name: "ripgrep",
    url: "https://github.com/BurntSushi/ripgrep",
    commit: "0123456789abcdef0123456789abcdef01234567",
    branch: "main",
    commit_date: "2026-12-02T18:00:00.000Z",
    clone_date: "2026-12-03T09:00:00.000Z",
    depth: 1,
    status: "extracted",
    policy: "permissive",
    candidates: 3,
    files: 41,
    bytes: 327_680,
    index_only: false,
    refresh_count: 1,
    index: index(),
    update_available: false,
    auto_refresh: false,
    ...overrides,
  };
}

describe("reposcrap index/watch labels", () => {
  it("names every index state including the missing and corrupt recovery states", () => {
    expect(indexStateLabel(index())).toBe("index ready · 4,210 lines");
    expect(indexStateLabel(index({ state: "stale" }))).toContain("stale");
    expect(indexStateLabel(index({ state: "corrupt" }))).toBe("index corrupt (rebuild needed)");
    expect(indexStateLabel(index({ state: "rebuilding" }))).toContain("rebuilding");
    expect(indexStateLabel(index({ state: "missing" }))).toContain("index missing");
  });

  it("never claims an update when the clone has not moved and claims one when it has", () => {
    expect(updateAvailableLabel(book())).toBe("up to date with the recorded pin");
    expect(updateAvailableLabel(book({ update_available: true }))).toContain("update available");
  });

  it("reports an unavailable watcher instead of faking a watch", () => {
    const watcher: ReposcrapWatcherView = { available: true, watched: 2, debounce_ms: 750 };
    expect(watcherLabel(watcher)).toBe("watching 2 clone(s), 750 ms debounce");
    expect(watcherLabel(undefined)).toBe("clone watcher unavailable — use Check now");
    expect(watcherLabel({ ...watcher, available: false })).toContain("unavailable");
  });
});
