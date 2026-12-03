/**
 * The minimap's pure projection helpers (node/jsdom): no canvas, no view.
 *
 * The browser-mode suite (`minimap.browser.test.ts`) covers the drawing, viewport and pointer
 * behaviour; these cases pin the two boundary shapes the pixel painting depends on — one line per
 * row, and a document that ends with a newline (whose trailing empty line must not widen the
 * overview) — plus the tab-stop indentation and the two typed disable thresholds.
 */
import { describe, expect, it } from "vitest";

import {
  lineShape,
  MINIMAP_MAX_CHARS,
  MINIMAP_MAX_LINES,
  minimapDisabledReason,
  projectLineBuckets,
} from "../minimap";

describe("lineShape", () => {
  it("counts spaces as columns and trims the trailing whitespace", () => {
    const shape = lineShape("    let value = 1;   ", 2);
    expect(shape.indent).toBe(4);
    expect(shape.end).toBe("    let value = 1;".length);
  });

  it("expands tabs to the next tab stop", () => {
    expect(lineShape("\tfn main() {}", 2).indent).toBe(2);
    expect(lineShape("\tfn main() {}", 4).indent).toBe(4);
    expect(lineShape(" \tfn main() {}", 4).indent).toBe(4);
    expect(lineShape("\t\tfn main() {}", 4).indent).toBe(8);
  });

  it("projects a blank line to zero width", () => {
    expect(lineShape("", 2)).toMatchObject({ indent: 0, end: 0, runs: [] });
    const whitespace = lineShape("   \t  ", 2);
    // The indent still advances over the whitespace, but there is no ink to paint (`end === indent`).
    expect(whitespace.indent).toBe(6);
    expect(whitespace.end).toBe(whitespace.indent);
    expect(whitespace.runs).toEqual([]);
  });

  it("measures tabs as columns inside the line, not as character offsets", () => {
    // `\t` at column 1 advances to column 4; the run after it starts at column 4, not index 2.
    expect(lineShape("a\tb", 4)).toMatchObject({
      indent: 0,
      end: 5,
      runs: [
        [0, 1],
        [4, 5],
      ],
    });
    expect(lineShape("\tfoo bar", 4)).toMatchObject({
      indent: 4,
      end: 11,
      runs: [
        [4, 7],
        [8, 11],
      ],
    });
  });

  it("splits the non-whitespace into token-ish runs at their own columns", () => {
    const shape = lineShape("  fn main() {}", 2);
    expect(shape.runs).toEqual([
      [2, 4],
      [5, 11],
      [12, 14],
    ]);
  });

  it("caps the run count for a minified line without dropping the tail", () => {
    const shape = lineShape("a ".repeat(80), 2);
    expect(shape.runs.length).toBeLessThanOrEqual(33);
    expect(shape.runs.at(-1)?.[1]).toBe(159);
  });
});

describe("projectLineBuckets", () => {
  it("gives every line its own row when the rows outnumber the lines", () => {
    const buckets = projectLineBuckets(
      [
        { indent: 0, end: 3 },
        { indent: 2, end: 8 },
        { indent: 0, end: 0 },
        { indent: 4, end: 12 },
      ],
      4,
    );
    expect(buckets).toEqual([
      { min: 0, max: 3 },
      { min: 2, max: 8 },
      { min: 0, max: 0 },
      { min: 4, max: 12 },
    ]);
  });

  it("aggregates a bucket's lines into one indent→extent block", () => {
    // 5 lines over 2 rows: row 0 owns lines 0-2, row 1 owns lines 3-4.
    const buckets = projectLineBuckets(
      [
        { indent: 4, end: 10 },
        { indent: 2, end: 6 },
        { indent: 6, end: 12 },
        { indent: 0, end: 4 },
        { indent: 8, end: 14 },
      ],
      2,
    );
    expect(buckets).toEqual([
      { min: 2, max: 12 },
      { min: 0, max: 14 },
    ]);
  });

  it("projects a single-line document to one block", () => {
    expect(projectLineBuckets([{ indent: 2, end: 9 }], 1)).toEqual([{ min: 2, max: 9 }]);
  });

  it("ignores the trailing empty line a newline-terminated document has", () => {
    const buckets = projectLineBuckets(
      [
        { indent: 0, end: 5 },
        { indent: 0, end: 0 },
      ],
      2,
    );
    expect(buckets[0]).toEqual({ min: 0, max: 5 });
    expect(buckets[1]).toEqual({ min: 0, max: 0 });
  });

  it("returns only blank rows for an empty projection", () => {
    expect(projectLineBuckets([], 3)).toEqual([
      { min: 0, max: 0 },
      { min: 0, max: 0 },
      { min: 0, max: 0 },
    ]);
  });

  it("never produces NaN or a negative extent for blank lines", () => {
    for (const bucket of projectLineBuckets([{ indent: 0, end: 0 }], 1)) {
      expect(Number.isFinite(bucket.min)).toBe(true);
      expect(Number.isFinite(bucket.max)).toBe(true);
      expect(bucket.max).toBeGreaterThanOrEqual(bucket.min);
    }
  });
});

describe("minimapDisabledReason", () => {
  it("is enabled at the 2 MB / 150k-line boundary inclusive", () => {
    expect(minimapDisabledReason({ length: MINIMAP_MAX_CHARS, lines: 50_000 })).toBeNull();
    expect(minimapDisabledReason({ length: 1_700_000, lines: MINIMAP_MAX_LINES })).toBeNull();
  });

  it("reports document_too_large above 2 MB and too_many_lines for the line cap", () => {
    expect(minimapDisabledReason({ length: MINIMAP_MAX_CHARS + 1, lines: 50_000 })).toBe(
      "document_too_large",
    );
    expect(minimapDisabledReason({ length: 200_000, lines: MINIMAP_MAX_LINES + 1 })).toBe(
      "too_many_lines",
    );
  });
});
