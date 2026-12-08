import { describe, expect, it } from "vitest";

import {
  MAX_SELECTION_CHARS,
  buildQuickAskPrompt,
  capSelection,
  clearQuickAsk,
  queueQuickAsk,
  quickAskChipLabel,
  quickAskLabel,
  selectionSha256,
  takeQuickAsk,
  type QuickAskContext,
} from "../quickAsk";

function context(overrides: Partial<QuickAskContext> = {}): QuickAskContext {
  return {
    path: "src/lib.rs",
    title: "lib.rs",
    fromLine: 3,
    toLine: 5,
    text: "fn answer() -> u32 {\n    41\n}",
    sha256: "a".repeat(64),
    truncated: false,
    ...overrides,
  };
}

describe("the editor selection draft", () => {
  it("caps a long selection and says it was cut", () => {
    const capped = capSelection("x".repeat(MAX_SELECTION_CHARS + 5));
    expect(capped.truncated).toBe(true);
    expect(capped.text.length).toBeLessThan(MAX_SELECTION_CHARS + 120);
    expect(capped.text).toContain("selection truncated");
  });

  it("formats the path, range, hash and request without a markdown fence", () => {
    const prompt = buildQuickAskPrompt(context(), "explain");
    expect(prompt).toContain('<selection path="src/lib.rs" range="lines 3–5"');
    expect(prompt).toContain(`sha256="${"a".repeat(64)}"`);
    expect(prompt).toContain("fn answer() -> u32 {");
    expect(prompt).toContain("Request: Explain what the selected code does");
    expect(prompt).not.toContain("```");
  });

  it("states truncation instead of pretending the full text was sent", () => {
    const prompt = buildQuickAskPrompt(context({ truncated: true }), "fix");
    expect(prompt).toContain("selection text was truncated for this prompt");
  });

  it("keeps the chip compact and the labels stable", () => {
    expect(quickAskChipLabel(context())).toBe("src/lib.rs:lines 3–5");
    expect(quickAskChipLabel(context({ fromLine: 9, toLine: 9 }))).toBe("src/lib.rs:line 9");
    expect(quickAskLabel("ask")).toBe("Ask agent");
    expect(quickAskLabel("explain")).toBe("Explain");
    expect(quickAskLabel("fix")).toBe("Fix");
    expect(quickAskLabel("test")).toBe("Test");
  });

  it("hands exactly one draft across the activity switch", () => {
    clearQuickAsk();
    const draft = { action: "ask" as const, context: context(), prompt: "prompt" };
    queueQuickAsk(draft);
    expect(takeQuickAsk()).toEqual(draft);
    expect(takeQuickAsk()).toBeNull();
  });

  it("hashes the full selection (abc is the known SHA-256 vector)", async () => {
    await expect(selectionSha256("abc")).resolves.toBe(
      "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    );
  });
});
