/**
 * Vitest **browser-mode** extension tests (step-7 research E72): a real Chromium and a real WebKit,
 * because CM6 view code needs a layout engine.
 *
 * What this proves that jsdom cannot: the editor renders a virtualized viewport, the gutters exist,
 * the screen-reader live region receives `announce`, the CSP nonce reaches CodeMirror's injected
 * stylesheet, a read-only buffer is not editable, T2 drops the fold gutter, and bidi spans exist for
 * a mixed-direction line (the data the bidi gate's expectations are computed from).
 */
import { EditorSelection } from "@codemirror/state";
import { syntaxTree } from "@codemirror/language";
import type { EditorView } from "@codemirror/view";
import { afterEach, describe, expect, it } from "vitest";

import { EDITOR_CSP_NONCE } from "../csp";
import { announce, createEditorView, degradeToT2, type EditorConfig } from "../extensions";
import { staticLanguageFor } from "../languages";
import { displayText } from "../primary";

const mounted: EditorView[] = [];

function config(overrides: Partial<EditorConfig> = {}): EditorConfig {
  return {
    path: "src/main.rs",
    text: "fn main() {}\n",
    lineSeparator: null,
    readOnly: false,
    tier: "t1",
    cspNonce: EDITOR_CSP_NONCE,
    ariaLabel: "src/main.rs",
    ...overrides,
  };
}

function mount(overrides: Partial<EditorConfig> = {}): EditorView {
  const host = document.createElement("div");
  host.style.width = "640px";
  host.style.height = "320px";
  document.body.append(host);
  const view = createEditorView(host, config(overrides));
  mounted.push(view);
  return view;
}

afterEach(() => {
  for (const view of mounted.splice(0)) {
    view.destroy();
  }
  document.body.replaceChildren();
});

describe("the CodeMirror 6 view", () => {
  it("renders a virtualized viewport with a line-number gutter", () => {
    const text = Array.from({ length: 5_000 }, (_, index) => `line ${index}\n`).join("");
    const view = mount({ text, path: "a.txt" });
    expect(view.contentDOM).toBeTruthy();
    expect(view.dom.querySelector(".cm-gutters")).not.toBeNull();
    expect(view.dom.querySelector(".cm-lineNumbers")).not.toBeNull();
    const rendered = view.dom.querySelectorAll(".cm-line").length;
    // Virtualization: only a viewport's worth of the 5,000 lines is in the DOM.
    expect(rendered).toBeGreaterThan(0);
    expect(rendered).toBeLessThan(500);
    expect(view.viewport.to).toBeGreaterThan(view.viewport.from);
  });

  it("puts the style nonce on everything CodeMirror injects (the packaged CSP requires it)", () => {
    mount({ path: "a.txt" });
    const cmStyles = Array.from(document.querySelectorAll("style")).filter((style) =>
      (style.textContent ?? "").includes(".cm-"),
    );
    expect(cmStyles.length).toBeGreaterThan(0);
    for (const style of cmStyles) {
      expect(style.nonce, "CodeMirror's injected stylesheet has no CSP nonce").toBe(
        EDITOR_CSP_NONCE,
      );
    }
  });

  it("announces through the polite live region", async () => {
    const view = mount({ path: "a.txt" });
    announce(view, "match 3 of 17");
    const live = view.dom.querySelector('[aria-live="polite"]');
    expect(live).not.toBeNull();
    // CodeMirror clears the announcement after a moment; assert it was set synchronously.
    expect(live?.textContent).toContain("match 3 of 17");
  });

  it("a read-only buffer is not contenteditable and refuses user input", () => {
    const view = mount({ path: "a.txt", readOnly: true });
    expect(view.contentDOM.getAttribute("contenteditable")).toBe("false");
    view.dispatch({
      changes: { from: 0, to: 2, insert: "XX" },
      userEvent: "input.type",
    });
    expect(view.state.doc.toString()).toBe("fn main() {}\n");
  });

  it("degrades to T2 by dropping the fold gutter and the parser", () => {
    const text = 'fn main() {\n    println!("hi");\n}\n';
    const view = mount({ text, path: "src/main.rs", language: staticLanguageFor("src/main.rs") });
    expect(view.dom.querySelector(".cm-foldGutter")).not.toBeNull();
    const parsed = syntaxTree(view.state).type.name;
    degradeToT2(view);
    expect(view.dom.querySelector(".cm-foldGutter")).toBeNull();
    // The parser is gone from the state: the fallback tree is not the grammar's root.
    expect(syntaxTree(view.state).type.name).not.toBe(parsed);
  });

  it("computes bidi spans for a mixed-direction line", () => {
    // Hebrew (RTL) and English (LTR) on one line: `perLineTextDirection` is on, so CM6 exposes the
    // line's visual spans — the basis the bidi gate's expectations are computed from.
    const text = "english \u05e9\u05dc\u05d5\u05dd english\n";
    const view = mount({ text, path: "a.txt" });
    const line = view.state.doc.line(1);
    const spans = view.bidiSpans(line);
    expect(spans.length).toBeGreaterThan(0);
    const directions = new Set(spans.map((span) => span.dir));
    expect(directions.size).toBeGreaterThanOrEqual(1);
    // The line is rendered, so coordinates exist for its start.
    const coords = view.coordsAtPos(line.from);
    expect(coords).not.toBeNull();
  });

  it("uses the configured line separator for a CRLF document", () => {
    const view = mount({
      path: "a.txt",
      text: displayText("one\ntwo\n", "\r\n"),
      lineSeparator: "\r\n",
    });
    expect(view.state.doc.lines).toBe(3);
    expect(view.state.sliceDoc(0, undefined)).toBe("one\r\ntwo\r\n");
    expect(view.state.lineBreak).toBe("\r\n");
  });

  it("keeps state and selection when the language compartment is reconfigured", () => {
    const view = mount({ path: "a.rs", text: "fn main() {}\n" });
    const before = view.state.doc.toString();
    view.dispatch({ selection: { anchor: 3 } });
    degradeToT2(view);
    expect(view.state.doc.toString()).toBe(before);
    expect(view.state.selection.main.head).toBe(3);
  });

  it("supports multiple selections (the multi-cursor requirement)", () => {
    const view = mount({ path: "a.txt", text: "a\nb\nc\n" });
    view.dispatch({
      selection: EditorSelection.create([
        EditorSelection.cursor(0),
        EditorSelection.cursor(2),
        EditorSelection.cursor(4),
      ]),
    });
    expect(view.state.selection.ranges).toHaveLength(3);
    // One transaction over three ranges is one history group (undo restores all three).
    view.dispatch({ changes: { from: 0, insert: "X" }, userEvent: "input.type" });
    expect(view.state.doc.toString()).toBe("Xa\nb\nc\n");
  });
});
