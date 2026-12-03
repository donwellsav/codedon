import { describe, expect, it } from "vitest";

import {
  appendBounded,
  lastLines,
  makeDecoder,
  searchSummary,
  searchText,
  stripAnsi,
} from "../text";

describe("the terminal text mirror", () => {
  it("strips CSI/OSC/DCS escapes and keeps the printable text", () => {
    expect(stripAnsi("\u001b[31mred\u001b[0m plain")).toBe("red plain");
    expect(stripAnsi("\u001b]0;title\u0007after")).toBe("after");
    expect(stripAnsi("a\u001b[2Kb")).toBe("ab");
    expect(stripAnsi("plain text")).toBe("plain text");
  });

  it("keeps the newest characters and never starts on a lone low surrogate", () => {
    expect(appendBounded("abc", "def", 5)).toBe("bcdef");
    // A 2-character budget cannot hold the emoji (a surrogate pair) plus the new character: the
    // lone-low-surrogate rule drops the broken pair rather than painting one replacement glyph.
    expect(appendBounded("😀", "x", 2)).toBe("x");
    // cutting a 3-char mirror to 1 char would land on the low surrogate of 😀; it moves one over.
    expect(appendBounded("a😀", "", 2)).toBe("a😀");
    expect(appendBounded("aa", "😀", 2)).toBe("😀");
  });

  it("decodes a UTF-8 codepoint split across two channel chunks", () => {
    const bytes = new TextEncoder().encode("héllo");
    const decode = makeDecoder();
    const first = decode(bytes.slice(0, 2));
    const second = decode(bytes.slice(2));
    expect(`${first}${second}`).toBe("héllo");
  });

  it("searches the captured output with line numbers and previews", () => {
    const text = "first line\nERROR: boom\nthird ERROR line\n";
    const hits = searchText(text, "error");
    expect(hits).toHaveLength(2);
    expect(hits[0]?.line).toBe(2);
    expect(hits[1]?.line).toBe(3);
    expect(hits[0]?.preview).toContain("boom");
    expect(searchText(text, "")).toEqual([]);
    expect(searchSummary(hits, 2)).toBe("2 of 2");
    expect(searchSummary(hits, 99)).toBe("2 of 2");
    expect(searchSummary([], 1)).toBe("no matches");
  });

  it("returns the last lines without a trailing empty entry", () => {
    expect(lastLines("a\nb\nc\n", 2)).toEqual(["b", "c"]);
    expect(lastLines("one", 3)).toEqual(["one"]);
  });
});
