/**
 * Vitest **browser-mode** extension tests (step-7 research E72): a real Chromium and a real WebKit,
 * because CM6 view code needs a layout engine.
 *
 * What this proves that jsdom cannot: the editor renders a virtualized viewport, the gutters exist,
 * the screen-reader live region receives `announce`, the CSP nonce reaches CodeMirror's injected
 * stylesheet, a read-only buffer is not editable, T2 drops the fold gutter, and bidi spans exist for
 * a mixed-direction line (the data the bidi gate's expectations are computed from).
 */
import { EditorSelection, EditorState } from "@codemirror/state";
import { syntaxTree } from "@codemirror/language";
import { EditorView } from "@codemirror/view";
import { afterEach, describe, expect, it } from "vitest";

import {
  applyCodeLenses,
  applyInlayHints,
  applySemanticTokens,
  buildSignaturePanel,
  codeLensExtension,
  inlayHintExtension,
  lspSignatureHelpExtension,
  semanticTokenExtension,
  setSignatureHelpEffect,
} from "../../../components/editor/lspExtensions";
import type { CodeLensRow, SignatureHelpView } from "../../lsp/model";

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

describe("phase B8.5 follow-up overlays (inlay hints and semantic tokens)", () => {
  function overlayView(text: string): EditorView {
    const host = document.createElement("div");
    host.style.width = "640px";
    host.style.height = "240px";
    document.body.append(host);
    const view = new EditorView({
      state: EditorState.create({
        doc: text,
        extensions: [inlayHintExtension(), semanticTokenExtension()],
      }),
      parent: host,
    });
    mounted.push(view);
    return view;
  }

  it("renders server inlay hints as non-editable decorative widgets", () => {
    const view = overlayView("fn main(name: String) {}\n");
    applyInlayHints(view, [
      { line: 0, character: 8, label: ": usize", kind: "type", tooltip: "fake inlay hint" },
    ]);
    const hints = view.dom.querySelectorAll(".cd-inlay-hint");
    expect(hints).toHaveLength(1);
    expect(hints[0]?.textContent).toBe(": usize");
    expect(hints[0]?.getAttribute("aria-hidden")).toBe("true");
    expect(hints[0]?.classList.contains("cd-inlay-hint-type")).toBe(true);
    expect((hints[0] as HTMLElement).title).toBe("fake inlay hint");
    // The widget is a decoration, not a document change.
    expect(view.state.doc.toString()).toBe("fn main(name: String) {}\n");
    applyInlayHints(view, []);
    expect(view.dom.querySelectorAll(".cd-inlay-hint")).toHaveLength(0);
  });

  it("paints semantic-token marks over the exact UTF-16 ranges", () => {
    const view = overlayView("fn main() {}\n");
    applySemanticTokens(view, [
      { line: 0, character: 0, length: 2, tokenType: "keyword" },
      { line: 0, character: 3, length: 4, tokenType: "function", modifiers: ["declaration"] },
      { line: 0, character: 8, length: 0, tokenType: "variable" },
    ]);
    const keyword = view.dom.querySelector(".cd-sem-tok-keyword");
    expect(keyword?.textContent).toBe("fn");
    const functionMark = view.dom.querySelector(".cd-sem-tok-function");
    expect(functionMark?.textContent).toBe("main");
    // A zero-length token is never painted (it would be an empty span).
    expect(view.dom.querySelector(".cd-sem-tok-variable")).toBeNull();
    // Replacing the token set clears the old marks.
    applySemanticTokens(view, [{ line: 0, character: 0, length: 2, tokenType: "type" }]);
    expect(view.dom.querySelector(".cd-sem-tok-keyword")).toBeNull();
    expect(view.dom.querySelector(".cd-sem-tok-type")?.textContent).toBe("fn");
  });
});

describe("schema revision 23 (code lenses and signature help)", () => {
  function lensView(onActivate: (row: CodeLensRow) => void): EditorView {
    const host = document.createElement("div");
    host.style.width = "640px";
    host.style.height = "240px";
    document.body.append(host);
    const view = new EditorView({
      state: EditorState.create({
        doc: "fn main() {}\n",
        extensions: [codeLensExtension(onActivate)],
      }),
      parent: host,
    });
    mounted.push(view);
    return view;
  }

  function row(overrides: Partial<CodeLensRow>): CodeLensRow {
    return {
      line: 0,
      character: 0,
      endLine: 0,
      endCharacter: 4,
      title: "2 references",
      commandId: "rust-analyzer.showReferences",
      arguments: [],
      mutating: false,
      executable: true,
      refused: null,
      ...overrides,
    };
  }

  it("renders executable code lenses as real, keyboard-focusable buttons", () => {
    let activated: CodeLensRow | null = null;
    const view = lensView((clicked) => {
      activated = clicked;
    });
    applyCodeLenses(view, [row({})]);
    const button = view.dom.querySelector<HTMLButtonElement>(".cd-code-lens-button");
    expect(button).not.toBeNull();
    expect(button?.textContent).toBe("2 references");
    expect(button?.getAttribute("aria-label")).toBe("2 references");
    expect(button?.tagName).toBe("BUTTON");
    expect(button?.tabIndex).toBeGreaterThanOrEqual(0);
    // The tooltip names the command id, so a lens is never an unexplained button.
    expect(button?.title).toContain("rust-analyzer.showReferences");
    button?.click();
    expect(activated?.commandId).toBe("rust-analyzer.showReferences");
    // The widget never edits the document.
    expect(view.state.doc.toString()).toBe("fn main() {}\n");
  });

  it("marks a run lens as project code with a confirmation tooltip", () => {
    const view = lensView(() => undefined);
    applyCodeLenses(view, [
      row({
        title: "▶︎ Run Test",
        commandId: "rust-analyzer.runSingle",
        executable: true,
        mutating: true,
      }),
    ]);
    const button = view.dom.querySelector<HTMLButtonElement>(".cd-code-lens-button");
    expect(button?.getAttribute("aria-label")).toBe(
      "▶︎ Run Test (runs project code; confirmation required)",
    );
    expect(button?.title).toContain("rust-analyzer.runSingle");
    expect(button?.title).toContain("confirmation required");
    expect(button?.dataset.mutating).toBe("true");
  });

  it("marks a debug lens and an update lens with their own confirmation tooltips", () => {
    const runnable = {
      label: "test reads_markdown",
      kind: "cargo",
      args: {
        cargoArgs: ["test", "--package", "fixture", "--lib"],
        executableArgs: ["reads_markdown", "--exact"],
        environment: { RUSTC_TOOLCHAIN: "C:/rust" },
      },
    };
    const update = {
      ...runnable,
      label: "test reads_markdown + ↺\u{fe0e} Update Tests (Expect)",
      args: { ...runnable.args, environment: { UPDATE_EXPECT: "1" } },
    };
    const view = lensView(() => undefined);
    applyCodeLenses(view, [
      row({
        title: "⚙\u{fe0e} Debug",
        commandId: "rust-analyzer.debugSingle",
        executable: true,
        mutating: true,
        arguments: [runnable],
      }),
      row({
        title: "↺\u{fe0e} Update Tests (Expect)",
        commandId: "rust-analyzer.runSingle",
        executable: true,
        mutating: true,
        arguments: [update],
      }),
    ]);
    const buttons = view.dom.querySelectorAll<HTMLButtonElement>(".cd-code-lens-button");
    expect(buttons.length).toBe(2);
    expect(buttons[0]?.dataset.action).toBe("debug");
    expect(buttons[0]?.getAttribute("aria-label")).toContain("starts a debug session");
    expect(buttons[0]?.title).toContain("rust-analyzer.debugSingle");
    expect(buttons[0]?.tabIndex).toBeGreaterThanOrEqual(0);
    expect(buttons[1]?.dataset.action).toBe("update-test");
    expect(buttons[1]?.getAttribute("aria-label")).toContain("rewrites test snapshots");
    expect(buttons[1]?.title).toContain("rust-analyzer.runSingle");
  });

  it("renders a non-executable lens as read-only text with its refusal reason", () => {
    const view = lensView(() => undefined);
    applyCodeLenses(view, [
      row({
        title: "Run tests",
        commandId: "rust-analyzer.run",
        executable: false,
        mutating: true,
        refused: "client_command",
      }),
    ]);
    expect(view.dom.querySelector(".cd-code-lens-button")).toBeNull();
    const readonly = view.dom.querySelector(".cd-code-lens-readonly");
    expect(readonly?.textContent).toBe("Run tests");
    expect(readonly?.getAttribute("aria-disabled")).toBe("true");
    expect((readonly as HTMLElement).title).toContain("client_command");
    applyCodeLenses(view, []);
    expect(view.dom.querySelectorAll(".cd-code-lens").length).toBe(0);
  });

  it("builds the signature panel with the active parameter marked", () => {
    const help: SignatureHelpView = {
      signatures: [
        {
          label: "insert(item: u8, count: usize) -> bool",
          documentation: "Insert one item.",
          parameters: [
            { label: "item: u8", documentation: null },
            { label: "count: usize", documentation: null },
          ],
        },
        { label: "insert(item: u8) -> bool", documentation: null, parameters: [] },
      ],
      activeSignature: 0,
      activeParameter: 1,
    };
    const panel = buildSignaturePanel(help);
    expect(panel.getAttribute("role")).toBe("status");
    expect(panel.getAttribute("aria-label")).toBe("Signature help");
    expect(panel.querySelector(".cd-signature-count")?.textContent).toBe("Signature 1 of 2");
    const active = panel.querySelector('[data-active-parameter="true"]');
    expect(active?.textContent).toBe("count: usize");
    expect(active?.getAttribute("aria-current")).toBe("true");
    expect(panel.querySelectorAll(".cd-signature-parameters li").length).toBe(2);
    expect(panel.querySelector(".cd-signature-documentation")?.textContent).toBe(
      "Insert one item.",
    );
  });

  it("shows the signature tooltip from state and clears it on Escape", async () => {
    const host = document.createElement("div");
    host.style.width = "640px";
    host.style.height = "240px";
    document.body.append(host);
    const view = new EditorView({
      state: EditorState.create({
        doc: "call(\n",
        extensions: [
          lspSignatureHelpExtension({
            hover: async () => null,
            complete: async () => [],
            signature: async () => null,
          }),
        ],
      }),
      parent: host,
    });
    mounted.push(view);
    view.dispatch({
      effects: setSignatureHelpEffect.of({
        signatures: [
          {
            label: "insert(item: u8) -> bool",
            documentation: null,
            parameters: [{ label: "item: u8", documentation: null }],
          },
        ],
        activeSignature: 0,
        activeParameter: 0,
      }),
    });
    await new Promise((resolve) => setTimeout(resolve, 30));
    const panel = document.querySelector(".cd-signature-help");
    expect(panel).not.toBeNull();
    expect(panel?.querySelector(".cd-signature-parameter-active")?.textContent).toBe("item: u8");
    view.dispatch({ effects: setSignatureHelpEffect.of(null) });
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(document.querySelector(".cd-signature-help")).toBeNull();
  });

  it("renders a known client-side lens command as a navigable button", () => {
    // Schema revision 26: the engine refuses client commands read-only, but this closed set of
    // editor commands has an in-app navigation mapping and must be a real control.
    let activated: CodeLensRow | null = null;
    const view = lensView((clicked) => {
      activated = clicked;
    });
    applyCodeLenses(view, [
      row({
        title: "2 references",
        commandId: "editor.action.showReferences",
        executable: false,
        refused: "client_command",
        arguments: [
          "file:///work/src/lib.rs",
          { line: 0, character: 0 },
          [
            {
              uri: "file:///work/src/lib.rs",
              range: { start: { line: 0, character: 1 }, end: { line: 0, character: 2 } },
            },
          ],
        ],
      }),
    ]);
    const button = view.dom.querySelector<HTMLButtonElement>(".cd-code-lens-button");
    expect(button).not.toBeNull();
    expect(button?.dataset.clientCommand).toBe("true");
    expect(button?.getAttribute("aria-label")).toBe(
      "2 references (editor command; navigates in the app)",
    );
    button?.click();
    expect(activated?.commandId).toBe("editor.action.showReferences");
    // An unknown client command keeps the engine's typed refusal: text, not a dead control.
    applyCodeLenses(view, [
      row({
        title: "Mystery",
        commandId: "some.unknown.command",
        executable: false,
        refused: "client_command",
      }),
    ]);
    expect(view.dom.querySelector(".cd-code-lens-button")).toBeNull();
    const readonly = view.dom.querySelector(".cd-code-lens-readonly");
    expect(readonly?.textContent).toBe("Mystery");
    expect((readonly as HTMLElement).title).toContain("client_command");
  });

  it("triggers signature help on the server's own trigger characters", async () => {
    let calls = 0;
    const host = document.createElement("div");
    host.style.width = "640px";
    host.style.height = "240px";
    document.body.append(host);
    const view = new EditorView({
      state: EditorState.create({
        doc: "call\n",
        extensions: [
          lspSignatureHelpExtension(
            {
              hover: async () => null,
              complete: async () => [],
              signature: async () => {
                calls += 1;
                return null;
              },
            },
            () => [";"],
          ),
        ],
      }),
      parent: host,
    });
    mounted.push(view);
    const type = (text: string): void => {
      const at = view.state.doc.length;
      view.dispatch({
        changes: { from: at, insert: text },
        selection: { anchor: at + text.length },
      });
    };
    // `(` is the client fallback, not this server's trigger: no request.
    type("(");
    await new Promise((resolve) => setTimeout(resolve, 200));
    expect(calls).toBe(0);
    // `;` is the server's declared trigger: one debounced request.
    type(";");
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(calls).toBe(1);
  });
});
