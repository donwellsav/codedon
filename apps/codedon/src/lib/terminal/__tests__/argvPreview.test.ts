import { describe, expect, it } from "vitest";

import { argvToCommand, launchCommand, parseArgvLine } from "../argv";
import { pastePreview, pastePreviewNote, pastePreviewTitle } from "../pasteGuard";

describe("the launcher argv line", () => {
  it("parses quoted values and never runs a shell", () => {
    expect(parseArgvLine("C:\\Program Files\\Claude\\claude.exe --model sonnet")).toEqual({
      ok: true,
      values: ["C:\\Program", "Files\\Claude\\claude.exe", "--model", "sonnet"],
    });
    expect(parseArgvLine('"C:\\Program Files\\Claude\\claude.exe" --model "sonnet 4"')).toEqual({
      ok: true,
      values: ["C:\\Program Files\\Claude\\claude.exe", "--model", "sonnet 4"],
    });
    // `;` is an ordinary character inside a value, never a command separator.
    expect(parseArgvLine("; rm -rf /")).toEqual({ ok: true, values: [";", "rm", "-rf", "/"] });
    expect(parseArgvLine("")).toEqual({ ok: true, values: [] });
  });

  it("refuses an unclosed quote instead of guessing", () => {
    const parsed = parseArgvLine('"unclosed --flag');
    expect(parsed.ok).toBe(false);
    if (!parsed.ok) expect(parsed.message).toContain("unclosed");
  });

  it("renders a command line, quoting only values that need it", () => {
    expect(argvToCommand(["lazygit"])).toBe("lazygit");
    expect(argvToCommand(["C:\\Program Files\\Claude\\claude.exe", "--model", "sonnet"])).toBe(
      '"C:\\Program Files\\Claude\\claude.exe" --model sonnet',
    );
    expect(argvToCommand([])).toBe("");
    expect(launchCommand([])).toBeNull();
  });
});

describe("the paste-guard dialog preview", () => {
  it("shows 8 lines of 120 characters, counts the true lines and hidden ones", () => {
    const text = Array.from({ length: 12 }, (_unused, index) => `line ${index + 1}`).join("\n");
    const preview = pastePreview(text);
    expect(preview.lines).toHaveLength(8);
    expect(preview.totalLines).toBe(12);
    expect(preview.hiddenLines).toBe(4);
    expect(preview.lines[0]?.text).toBe("line 1");
    expect(pastePreviewTitle(preview)).toBe("Run these 12 pasted lines?");
    expect(pastePreviewTitle(pastePreview("one"))).toBe("Run these 1 pasted line?");
  });

  it("escapes control characters and marks a cut row", () => {
    const preview = pastePreview("\u001b[31mred\u0003");
    expect(preview.lines[0]?.text).toContain("^[");
    expect(preview.lines[0]?.text).toContain("^C");
    expect(preview.controls).toBe(2);
    const long = pastePreview("x".repeat(200));
    expect(long.lines[0]?.cut).toBe(true);
    expect(long.lines[0]?.text).toHaveLength(120);
    expect(long.cut).toBe(true);
  });

  it("explains the line-break rule for both paste modes", () => {
    const preview = pastePreview("a\nb");
    expect(pastePreviewNote(preview, false)).toContain("each line break is an Enter");
    expect(pastePreviewNote(preview, true)).toContain("bracketed paste");
    // The trailing break is not content: two lines are two, not three.
    expect(pastePreview("a\nb\n").totalLines).toBe(2);
  });
});
