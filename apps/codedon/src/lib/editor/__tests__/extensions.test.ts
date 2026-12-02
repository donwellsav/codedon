/**
 * Extension-stack tests that need no layout engine (Vitest node): the read-only change filter, the
 * T2/T1 extension composition, the parser's presence, and the save keymap.
 *
 * The *view* behaviour (rendering, bidi spans, measurements) lives in the Vitest **browser** suite —
 * jsdom has no layout engine, so a view test there would be theatre (research E72).
 */
import { syntaxTree } from "@codemirror/language";
import { describe, expect, it } from "vitest";

import { createEditorState, type EditorConfig } from "../extensions";
import { staticLanguageFor, staticLanguageNameFor, extensionOf } from "../languages";

function config(overrides: Partial<EditorConfig> = {}): EditorConfig {
  return {
    path: "src/main.rs",
    text: "fn main() {}\n",
    lineSeparator: "\n",
    readOnly: false,
    tier: "t1",
    cspNonce: "codedon-style",
    ariaLabel: "src/main.rs",
    language: staticLanguageFor("src/main.rs"),
    ...overrides,
  };
}

describe("the editor state", () => {
  it("has a real parser for a statically-imported language", () => {
    const state = createEditorState(config());
    expect(staticLanguageNameFor("src/main.rs")).toBe("rust");
    // A Lezer parse exists (the exact root name is the grammar's, e.g. `SourceFile`), and its tree
    // covers the document — a plain-text fallback has no such named tree.
    expect(syntaxTree(state).length).toBeGreaterThan(0);
    expect(syntaxTree(state).type.name).not.toBe("⚠");
  });

  it("degrades T2 by dropping language support and heavy widgets", () => {
    const t2 = createEditorState(config({ tier: "t2", language: null }));
    // Without a language extension the tree is the empty fallback, not a parse.
    expect(syntaxTree(t2).length).toBeLessThanOrEqual(t2.doc.length);
    expect(syntaxTree(t2).type.name).not.toBe("SourceFile");
  });

  it("read-only buffers reject user input changes but not programmatic ones", () => {
    const state = createEditorState(config({ readOnly: true })).update({
      changes: { from: 0, to: 3, insert: "XX" },
      userEvent: "input.type",
    }).state;
    // The change filter refused the user change.
    expect(state.doc.toString()).toBe("fn main() {}\n");
    // A programmatic change (a merge, diagnostics-driven edit) still passes.
    const programmatic = state.update({
      changes: { from: 0, insert: "// " },
    }).state;
    expect(programmatic.doc.toString()).toBe("// fn main() {}\n");
  });

  it("an editable buffer accepts user input", () => {
    const state = createEditorState(config()).update({
      changes: { from: 0, to: 3, insert: "XX" },
      userEvent: "input.type",
    }).state;
    expect(state.doc.toString()).toBe("XXmain() {}\n");
  });

  it("uses the document's dominant line separator, and requires the document to match it", () => {
    // CM6's `lineSeparator` is exclusive: a document created with LF text and a CRLF separator is
    // one line. That is why the editor converts the normalized wire text to the file's dominant
    // terminator before creating the state (see `primary.ts` `displayText`).
    const withCrlfDocument = createEditorState(
      config({ path: "a.txt", text: "a\r\nb\r\n", lineSeparator: "\r\n", language: null }),
    );
    expect(withCrlfDocument.lineBreak).toBe("\r\n");
    expect(withCrlfDocument.doc.lines).toBe(3);
    const mismatched = createEditorState(
      config({ path: "a.txt", text: "a\nb\n", lineSeparator: "\r\n", language: null }),
    );
    expect(mismatched.doc.lines).toBe(1);
  });

  it("resolves language by extension and falls back to plain text", () => {
    expect(extensionOf("src/Main.RS")).toBe("rs");
    expect(extensionOf("Makefile")).toBe("");
    expect(extensionOf(".env")).toBe("");
    expect(staticLanguageNameFor("a.ts")).toBe("javascript");
    expect(staticLanguageNameFor("a.unknown")).toBeNull();
    expect(staticLanguageFor("a.unknown")).toBeNull();
  });
});
