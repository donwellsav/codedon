import { describe, expect, it } from "vitest";

import {
  BRACKETED_PASTE_END,
  CONTROL_ESCAPE_NOTE,
  PREVIEW_MAX_CHARS,
  PREVIEW_MAX_LINES,
  controlEscape,
  isControlCharacter,
  judge,
  looksLikeConfirmationMenu,
  pastePreview,
  pastePreviewNote,
  pastePreviewTitle,
  pasteScopeLabel,
  pasteWarning,
  withoutLastBreak,
} from "../pasteGuard";

describe("paste guard (ported opencode-rune rule)", () => {
  it("sends a plain single-line paste untouched", () => {
    expect(judge("hello", false)).toEqual({
      kind: "send",
      text: "hello",
      strippedLastBreak: false,
    });
    expect(judge("hello", true)).toEqual({ kind: "send", text: "hello", strippedLastBreak: false });
  });

  it("asks before a multi-line paste", () => {
    const decision = judge("line one\nline two\n", false);
    expect(decision.kind).toBe("ask");
    if (decision.kind === "ask") expect(decision.reason).toContain("line break");
    expect(judge("a\rb", true).kind).toBe("ask");
  });

  it("asks before a paste with control characters", () => {
    const decision = judge("normal\u0003rm", true);
    expect(decision.kind).toBe("ask");
    if (decision.kind === "ask") expect(decision.reason).toContain("control");
  });

  it("always asks when the paste smuggles the bracketed-paste end marker", () => {
    const decision = judge(`safe${BRACKETED_PASTE_END}rm -rf /`, false);
    expect(decision.kind).toBe("ask");
    if (decision.kind === "ask") expect(decision.reason).toContain("ESC[201~");
  });

  it("strips one trailing line break when bracketed paste is off", () => {
    expect(withoutLastBreak("cmd\n")).toEqual({ text: "cmd", stripped: true });
    expect(withoutLastBreak("cmd\r\n")).toEqual({ text: "cmd", stripped: true });
    expect(withoutLastBreak("cmd")).toEqual({ text: "cmd", stripped: false });
    // Two newlines is a multi-line paste, so judge asks and never silently strips.
    const decision = judge("cmd\n\n", false);
    expect(decision.kind).toBe("ask");
  });

  it("keeps the trailing newline when bracketed paste is on", () => {
    expect(judge("cmd\n", true)).toEqual({ kind: "send", text: "cmd\n", strippedLastBreak: false });
  });

  it("sends an empty paste as a no-op", () => {
    expect(judge("", false)).toEqual({ kind: "send", text: "", strippedLastBreak: false });
  });
});

describe("confirmation menu heuristic", () => {
  it("recognises permission menus and shell prompts", () => {
    expect(looksLikeConfirmationMenu("Do you want to allow this? (y/n)")).toBe(true);
    expect(looksLikeConfirmationMenu("Allow once / Allow always / Deny")).toBe(true);
    expect(looksLikeConfirmationMenu("$ ")).toBe(false);
    expect(looksLikeConfirmationMenu("compiling codedon")).toBe(false);
    expect(looksLikeConfirmationMenu("")).toBe(false);
  });
});

describe("paste preview (the modal's numbered lines)", () => {
  it("counts content lines, not the paste's trailing line break", () => {
    expect(pastePreview("one\ntwo\n").totalLines).toBe(2);
    expect(pastePreview("one\r\ntwo\r\n").lines.map((line) => line.text)).toEqual(["one", "two"]);
    expect(pastePreview("one").totalLines).toBe(1);
    expect(pastePreview("").totalLines).toBe(1);
    // Every content line is numbered from 1, the way it will run.
    expect(pastePreview("a\nb\nc").lines.map((line) => line.line)).toEqual([1, 2, 3]);
  });

  it("renders every C0/DEL control character as a caret escape", () => {
    expect(controlEscape("\u0000")).toBe("^@");
    expect(controlEscape("\u0001")).toBe("^A");
    expect(controlEscape("\u0003")).toBe("^C");
    expect(controlEscape("\u001b")).toBe("^[");
    expect(controlEscape("\u000a")).toBe("^J");
    expect(controlEscape("\u007f")).toBe("^?");
    // A tab is one space, per the old dialog's rule.
    expect(controlEscape("\t")).toBe(" ");
    expect(controlEscape("A")).toBe("A");
    expect(isControlCharacter("\u0000")).toBe(true);
    expect(isControlCharacter("\u007f")).toBe(true);
    expect(isControlCharacter("A")).toBe(false);
    // The legend names the notation so the caret form is not a puzzle.
    expect(CONTROL_ESCAPE_NOTE).toContain("^C is ETX");
  });

  it("escapes control characters inside a preview line instead of hiding them", () => {
    const preview = pastePreview("safe\u0003rm -rf/\u001b[201~");
    expect(preview.lines[0]?.text).toBe("safe^Crm -rf/^[[201~");
    expect(preview.controls).toBe(2);
    // A tab is painted as a space, so it does not claim the caret-escape legend.
    expect(pastePreview("a\tb").controls).toBe(0);
  });

  it("caps the preview at 8 lines × 120 characters and reports what it hid", () => {
    const nine = Array.from(
      { length: PREVIEW_MAX_LINES + 1 },
      (_unused, index) => `l${index}`,
    ).join("\n");
    const hidden = pastePreview(nine);
    expect(hidden.lines).toHaveLength(PREVIEW_MAX_LINES);
    expect(hidden.totalLines).toBe(PREVIEW_MAX_LINES + 1);
    expect(hidden.hiddenLines).toBe(1);

    const long = "x".repeat(PREVIEW_MAX_CHARS + 5);
    const cut = pastePreview(long);
    expect(cut.lines[0]?.cut).toBe(true);
    expect(Array.from(cut.lines[0]?.text ?? "")).toHaveLength(PREVIEW_MAX_CHARS);
    expect(cut.cut).toBe(true);
  });

  it("cuts by code point so a cap never splits an emoji surrogate pair", () => {
    const emoji = "😀".repeat(PREVIEW_MAX_CHARS + 1);
    const preview = pastePreview(emoji);
    expect(preview.lines[0]?.cut).toBe(true);
    const shown = preview.lines[0]?.text ?? "";
    expect(Array.from(shown)).toHaveLength(PREVIEW_MAX_CHARS);
    expect(shown).not.toContain("\uFFFD");
    expect(Array.from(shown).every((character) => character === "😀")).toBe(true);
  });
});

describe("the modal's copy", () => {
  const fourLines = pastePreview("git add .\ngit commit\ngit push\nrm -rf build");

  it("titles the dialog with the true line count", () => {
    expect(pastePreviewTitle(fourLines)).toBe("Run these 4 pasted lines?");
    expect(pastePreviewTitle(pastePreview("one"))).toBe("Run these 1 pasted line?");
  });

  it("states the bracketed-paste rule for both modes", () => {
    expect(pastePreviewNote(fourLines, true)).toContain("accepts bracketed paste");
    const plain = pastePreviewNote(fourLines, false);
    expect(plain).toContain("each line break is an Enter");
    expect(plain).toContain("strips the final line break");
  });

  it("names the tab label and the full session id as the scope", () => {
    const scope = pasteScopeLabel("terminal · project", "term-01ARZ3NDEKTSV4RRFFQ69G5FAV");
    expect(scope).toBe("“terminal · project” (session term-01ARZ3NDEKTSV4RRFFQ69G5FAV)");
    // An unlabelled pane still names its session rather than an anonymous "terminal".
    expect(pasteScopeLabel("  ", "term-x")).toContain("session term-x");
  });

  it("warns with the line count and the named destination", () => {
    const warning = pasteWarning(fourLines, pasteScopeLabel("terminal · project", "term-x"));
    expect(warning).toContain("Sending 4 lines");
    expect(warning).toContain("terminal · project");
    expect(warning).toContain("session term-x");
    expect(pasteWarning(pastePreview("only"), "scope")).toContain("Sending 1 line to scope.");
  });
});
