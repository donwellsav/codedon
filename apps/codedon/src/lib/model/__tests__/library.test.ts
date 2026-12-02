/**
 * The library view-model tests (vitest, no DOM).
 *
 * These pin the contract-shaped projections that the UI renders: the pager derived from the
 * observed page (never the requested limit), the six compare fields, the server-term
 * highlighting, the compare cap and the honest build label.
 */
import { describe, expect, it } from "vitest";

import type { LibraryEntryRow, LibraryRecordResponse, LibrarySearchResponse } from "../library";
import {
  COMPARE_FIELDS,
  buildHonestyLabel,
  compareRow,
  derivePager,
  formatBytes,
  highlightSegments,
  identityRows,
  nextSort,
  provenanceRows,
  toggleCompare,
} from "../library";

function row(overrides: Partial<LibraryEntryRow> = {}): LibraryEntryRow {
  return {
    id: "craft-aaf",
    kind: "crate",
    category: "parsers",
    title: "AAF and OMF interchange",
    summary: "Clean-room AAF/OMF readers.",
    tags: ["aaf"],
    highlight: true,
    language: "Rust",
    license: "MIT OR Apache-2.0",
    build: "pass",
    build_checked_at: "2026-11-25T07:18:09+00:00",
    closure_size: 6,
    file_count: 20,
    lines: 5879,
    score: 13.2,
    matched: ["aaf"],
    ...overrides,
  };
}

function page(overrides: Partial<LibrarySearchResponse> = {}): LibrarySearchResponse {
  return {
    query: "",
    total: 322,
    returned: 100,
    offset: 0,
    limit: 100,
    has_more: true,
    sort: "relevance",
    counts: { kind: {}, category: {}, build: {} },
    facets: { kinds: [], categories: [], builds: [] },
    entries: [row()],
    ...overrides,
  };
}

function record(): LibraryRecordResponse {
  return {
    entry: {
      id: "craft-aaf",
      kind: "crate",
      category: "parsers",
      title: "AAF and OMF interchange",
      summary: "Clean-room AAF/OMF readers.",
      tags: ["aaf"],
      highlight: true,
      language: "Rust",
      entry_file: "src/lib.rs",
      closure: [],
      deps: ["thiserror"],
      license: "MIT OR Apache-2.0",
      source: { repo: "craft-libs", commit: "2c81ed850319ef3504ce56d82379b346522af18e", paths: [] },
      notes: "demo",
      lines: 5879,
      tests: 44,
      file_count: 20,
      bytes: 276321,
      scrap_path: "scraps/crate/craft-aaf",
      build: { status: "pass", checked_at: "2026-11-25T07:18:09+00:00", rc: 0 },
    },
    scrap_md: "# craft-aaf\n",
    scrap_md_available: true,
    scrap_md_truncated: false,
    closure: [],
    license: "MIT OR Apache-2.0",
    build: { status: "pass", checked_at: "2026-11-25T07:18:09+00:00", rc: 0 },
    source: { repo: "craft-libs", commit: "2c81ed850319ef3504ce56d82379b346522af18e", paths: [] },
    source_url: "https://example.invalid",
    risk: undefined,
    limitations: { format: "", total: 0, items: [] },
    frictions: [],
    payload: { files: 20, bytes: 276321 },
  };
}

describe("the library pager", () => {
  it("derives pages from the observed rows, not the requested limit", () => {
    // The old bug: asking for 200 while the engine clamps to 100 made 101–200 unreachable.
    const state = derivePager(page({ offset: 100, returned: 100, total: 322, has_more: true }));
    expect(state.page).toBe(2);
    expect(state.pages).toBe(4);
    expect(state.first).toBe(101);
    expect(state.last).toBe(200);
    expect(state.canPrevious).toBe(true);
    expect(state.canNext).toBe(true);
  });

  it("handles an empty result without dividing by zero", () => {
    const state = derivePager(page({ total: 0, returned: 0, has_more: false }));
    expect(state.page).toBe(1);
    expect(state.pages).toBe(1);
    expect(state.first).toBe(0);
    expect(state.last).toBe(0);
    expect(state.canNext).toBe(false);
  });
});

describe("the compare tray", () => {
  it("uses the six documented fields in order", () => {
    expect(COMPARE_FIELDS.map((field) => field.label)).toEqual([
      "Licence",
      "Build",
      "Size",
      "Closure",
      "Evidence",
      "Category",
    ]);
  });

  it("projects a row truthfully", () => {
    const projected = compareRow(row());
    expect(projected.license).toBe("MIT OR Apache-2.0");
    expect(projected.build).toBe("pass · 2026-11-25");
    expect(projected.closure).toBe("6 crate(s)");
    expect(projected.evidence).toBe("curated highlight");
    expect(projected.best_for).toBe("parsers");
  });

  it("caps the selection at three, keeping the newest", () => {
    let selection: string[] = [];
    for (const id of ["a", "b", "c", "d"]) {
      selection = toggleCompare(selection, id);
    }
    expect(selection).toEqual(["b", "c", "d"]);
    expect(toggleCompare(selection, "c")).toEqual(["b", "d"]);
  });
});

describe("highlighting", () => {
  it("uses the server's matched terms only", () => {
    const segments = highlightSegments("PDF toolkit and pdfcraft", ["pdf"]);
    expect(segments.filter((segment) => segment.match).map((segment) => segment.text)).toEqual([
      "PDF",
      "pdf",
    ]);
  });

  it("returns the whole text when nothing matched", () => {
    expect(highlightSegments("plain", [])).toEqual([{ text: "plain", match: false }]);
    expect(highlightSegments("plain", ["zzz"])).toEqual([{ text: "plain", match: false }]);
  });

  it("merges overlapping matches", () => {
    const segments = highlightSegments("abcd", ["ab", "bc"]);
    expect(segments).toEqual([
      { text: "abc", match: true },
      { text: "d", match: false },
    ]);
  });
});

describe("the record projections", () => {
  it("orders the identity table like the old capture", () => {
    const labels = identityRows(record()).map((row) => row.label);
    expect(labels.slice(0, 3)).toEqual(["Id", "Kind", "Category"]);
    expect(labels).toContain("Licence");
    expect(labels).toContain("Build");
    expect(labels).toContain("Source");
  });

  it("labels the build as recorded, never as verified by codedon", () => {
    expect(buildHonestyLabel("pass")).toContain("recorded pass");
    expect(buildHonestyLabel("pass")).toContain("not re-run here");
    expect(buildHonestyLabel("n/a")).toBe("not applicable");
  });

  it("shows the payload manifest digest and the honest verify label", () => {
    const provenance = provenanceRows({
      ...record(),
      payload: { files: 20, bytes: 276321, hash: "abc123" },
    });
    expect(provenance.find((row) => row.label === "Payload manifest SHA-256")?.value).toBe(
      "abc123",
    );
    expect(provenance.find((row) => row.label === "Verified")?.value).toContain(
      "not re-checked by this app",
    );
  });
});

describe("misc", () => {
  it("cycles the documented sort keys", () => {
    expect(nextSort("relevance")).toBe("title");
    expect(nextSort("status")).toBe("relevance");
  });

  it("formats sizes the way the old rows did", () => {
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(2048)).toBe("2.0 KB");
    expect(formatBytes(5 * 1024 * 1024)).toBe("5.0 MB");
    expect(formatBytes(20 * 1024 * 1024)).toBe("20 MB");
  });
});
