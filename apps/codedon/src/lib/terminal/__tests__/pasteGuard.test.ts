import { describe, expect, it } from "vitest";

import {
  BRACKETED_PASTE_END,
  judge,
  looksLikeConfirmationMenu,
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
