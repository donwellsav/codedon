/**
 * The TypeScript half of the shared position fixtures (step-7 research §3.2 / G7-1).
 *
 * `fixtures/editor/positions.json` is read by `crates/document/tests/shared_fixtures.rs` and by this
 * test: the Rust `LineIndex` is authoritative, and these assertions prove the webview's UTF-16
 * helpers produce the same `(line, column) → offset` mapping and the same surrogate refusal.
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

import { EditorState } from "@codemirror/state";
import { describe, expect, it } from "vitest";

import {
  displayText,
  dominantLineSeparator,
  invalidUtf16Offset,
  isWellFormedUtf16,
  lineColumnToOffset,
  lineCountOf,
  offsetToLineColumn,
  protocolText,
  sliceDocument,
} from "../primary";

interface FixtureCase {
  name: string;
  text: string;
  positions: Array<{ line: number; utf16Col: number; byteOffset: number }>;
  surrogateSplits: Array<{ line: number; utf16Col: number }>;
}

interface EolCase {
  original: string;
  normalized: string;
  wire: string;
  dominant: string | null;
}

const fixtures = JSON.parse(
  readFileSync(
    resolve(
      import.meta.dirname,
      "..",
      "..",
      "..",
      "..",
      "..",
      "..",
      "fixtures",
      "editor",
      "positions.json",
    ),
    "utf8",
  ),
) as { cases: FixtureCase[]; eolMaps: EolCase[] };

describe("the shared position fixtures", () => {
  it("has cases and they are not empty", () => {
    expect(fixtures.cases.length).toBeGreaterThan(0);
  });

  for (const fixture of fixtures.cases) {
    it(`maps ${fixture.name} exactly and round-trips`, () => {
      const state = EditorState.create({ doc: fixture.text });
      for (const position of fixture.positions) {
        const offset = lineColumnToOffset(state, {
          line: position.line + 1,
          column: position.utf16Col,
        });
        // The shared fixture's `byteOffset` is a UTF-8 byte offset; CM6/JS speaks UTF-16 units. The
        // two differ for CJK and astral characters — this conversion is the boundary the engine
        // performs once (research E63), asserted here so the fixtures are meaningful for both sides.
        const expectedUnits = utf8ByteOffsetToUtf16(fixture.text, position.byteOffset);
        expect(offset, `${fixture.name} (${position.line}:${position.utf16Col})`).toBe(
          expectedUnits,
        );
        if (offset !== null) {
          expect(offsetToLineColumn(state, offset)).toEqual({
            line: position.line + 1,
            column: position.utf16Col,
          });
        }
      }
      for (const split of fixture.surrogateSplits) {
        // A UTF-16 column inside a surrogate pair is representable in JS (strings are UTF-16), which
        // is exactly why the save path validates the document: the Rust/engine boundary refuses the
        // split (G7-1), and the TS side only has to prove the *text* itself is well formed.
        const offset = lineColumnToOffset(state, {
          line: split.line + 1,
          column: split.utf16Col,
        });
        expect(offset).not.toBeNull();
        expect(isWellFormedUtf16(fixture.text)).toBe(true);
        expect(invalidUtf16Offset(fixture.text)).toBe(-1);
      }
    });
  }

  it("recognises a lone surrogate exactly where it is", () => {
    const text = `a${String.fromCharCode(0xd83d)}b`;
    expect(isWellFormedUtf16(text)).toBe(false);
    expect(invalidUtf16Offset(text)).toBe(1);
    const low = `${String.fromCharCode(0xde00)}x`;
    expect(invalidUtf16Offset(low)).toBe(0);
    const valid = "a\ud83d\ude00b";
    expect(isWellFormedUtf16(valid)).toBe(true);
    expect(invalidUtf16Offset(valid)).toBe(-1);
  });

  it("uses the same EOL maps the Rust scanner produces", () => {
    for (const fixture of fixtures.eolMaps) {
      expect(dominantLineSeparator(fixture.wire)).toBe(
        fixture.dominant === null
          ? null
          : fixture.dominant === "crlf"
            ? "\r\n"
            : fixture.dominant === "cr"
              ? "\r"
              : "\n",
      );
    }
    expect(dominantLineSeparator("")).toBeNull();
    expect(dominantLineSeparator("412:crlf,1:lf")).toBe("\r\n");
    expect(dominantLineSeparator("1:crlf,412:lf")).toBe("\n");
  });

  it("counts lines, converts for display, and normalizes before save", () => {
    expect(lineCountOf("a\nb\n")).toBe(3);
    expect(lineCountOf("")).toBe(1);
    // The editor shows CRLF for a CRLF file; the wire text stays normalized (the engine owns the
    // EOL map, and its save path expects `\n`).
    const display = displayText("a\nb\n", "\r\n");
    expect(display).toBe("a\r\nb\r\n");
    const state = EditorState.create({
      doc: display,
      extensions: [EditorState.lineSeparator.of("\r\n")],
    });
    expect(sliceDocument(state)).toBe("a\r\nb\r\n");
    expect(protocolText(sliceDocument(state), "\r\n")).toBe("a\nb\n");
    // A terminator-free file has no dominant separator: CM6's default applies.
    expect(displayText("one line", null)).toBe("one line");
    expect(protocolText("a\nb", "\n")).toBe("a\nb");
    expect(protocolText(displayText("mixed\nlines", "\r"), "\r")).toBe("mixed\nlines");
  });
});

/** Convert a UTF-8 byte offset in `text` to a UTF-16 unit offset. */
function utf8ByteOffsetToUtf16(text: string, byteOffset: number): number {
  const bytes = new TextEncoder().encode(text);
  const prefix = new TextDecoder().decode(bytes.slice(0, byteOffset));
  return prefix.length;
}
