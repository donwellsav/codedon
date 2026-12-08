/**
 * The CodeMirror 6 extension stack, composed explicitly (research §4.1: no `basicSetup`).
 *
 * The two load-bearing properties of this file:
 *
 * 1. **Every heavy extension sits in a `Compartment`** so the T2 degradation is a `reconfigure`,
 *    not a rebuild: the viewport, selection and undo history survive (research §4.8 rule 3).
 * 2. **The editor is read-only through both facets plus a change filter** —
 *    `EditorState.readOnly` alone does not stop programmatic edits and `EditorView.editable` alone
 *    does not stop transactions (research E67). A user-event change to a read-only buffer is filtered
 *    out; programmatic effects (diagnostics, merges) still pass.
 *
 * The save shortcut (`Mod-s`) runs `onSave` and returns `true` from the keymap, so the browser's
 * Save dialog never appears. Accessibility (`announce`, labelled attributes, per-line direction,
 * Tab-focus mode) is configured here because it is editor-level, not app-level.
 */

import { autocompletion, completionKeymap } from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import {
  bracketMatching,
  codeFolding,
  foldGutter,
  foldKeymap,
  indentOnInput,
} from "@codemirror/language";
import { lintGutter } from "@codemirror/lint";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { Compartment, EditorState, type Extension } from "@codemirror/state";
import {
  EditorView,
  crosshairCursor,
  drawSelection,
  dropCursor,
  highlightActiveLine,
  highlightActiveLineGutter,
  highlightSpecialChars,
  keymap,
  lineNumbers,
  rectangularSelection,
} from "@codemirror/view";

import { codedonTheme } from "./theme";
import { dapGutterExtension } from "./dapGutter";
import { minimapPlugin } from "./minimap";
import { perfProbe } from "./perf";
import type { CodeLensRow } from "../lsp/model";
import {
  codeLensExtension,
  inlayHintExtension,
  lspCompletionExtension,
  lspHoverExtension,
  lspSignatureHelpExtension,
  semanticTokenExtension,
  type LspEditorProviders,
} from "../../components/editor/lspExtensions";

/** The editor's large-file tier (`DocumentMeta.tier`). */
export type EditorTier = "t1" | "t2" | "t3";

/** Everything `createEditorState` needs; the component supplies the callbacks. */
/** One selection from the editor (offsets are CodeMirror document offsets). */
export interface EditorSelection {
  /** 1-based line of the cursor head. */
  line: number;
  /** 0-based UTF-16 column of the cursor head. */
  column: number;
  /** Selection start offset. */
  from: number;
  /** Selection end offset. */
  to: number;
  /** 1-based line of the selection start. */
  fromLine: number;
  /** 1-based line of the selection end. */
  toLine: number;
  /** Selected text (empty when collapsed). */
  text: string;
  /** True when the cursor is collapsed. */
  empty: boolean;
}

export interface EditorConfig {
  /** The workspace-relative path (used for the language choice and the accessible name). */
  path: string;
  /** The initial decoded text (terminators already normalized to `\n`). */
  text: string;
  /** The CM6 `lineSeparator` value from the document's EOL map (null = CM6's default). */
  lineSeparator: string | null;
  /** True for a lossy buffer or the read-only viewer tier. */
  readOnly: boolean;
  /** The document tier; T2 drops language/fold/lint/completion. */
  tier: EditorTier;
  /** The shell's CSP nonce for CM6's runtime stylesheet. */
  cspNonce: string;
  /** The accessible name of the editable region (path + dirty state). */
  ariaLabel: string;
  /** The id of the status note the editor describes itself with. */
  describedBy?: string;
  /** The language extension, if one was loaded (omitted/null = plain text). */
  language?: Extension | null;
  /** Called on every document change with the full slice (`sliceDoc`). */
  onTextChanged?: (text: string) => void;
  /**
   * Called when the selection moves. `line`/`column` are the status-bar position; `from`/`to` and
   * `text` are the selected range (empty when the cursor is collapsed). Never called for a document
   * change alone.
   */
  onSelection?: (selection: EditorSelection) => void;
  /** Called by `Mod-s`. */
  onSave?: () => void;
  /** Phase B8.5: the language-server providers (hover/completion); omitted = no LSP integration. */
  lsp?: LspEditorProviders;
  /**
   * Schema revision 26: the server's `signatureHelpProvider.triggerCharacters`, read lazily because
   * the capability probe resolves after the view is created.
   */
  signatureTriggers?: () => readonly string[] | null;
  /** Schema revision 23: the code-lens activation callback (the Editor owns confirmation). */
  onCodeLens?: (row: CodeLensRow) => void;
  /**
   * The `editor.minimap` setting. True paints the first-party minimap for T1 documents (it never
   * appears for T2/T3, which do not use the editable tier); the `minimapCompartment` reconfigures
   * it live, so the Settings toggle does not rebuild the view/undo history.
   */
  minimap?: boolean;
}

/** The compartments, exported so a reconfiguration is a tested operation. */
export const languageCompartment = new Compartment();
export const foldCompartment = new Compartment();
export const heavyCompartment = new Compartment();
export const minimapCompartment = new Compartment();

/** The `announce` effect: a visually hidden `aria-live="polite"` element. */
export function announce(view: EditorView, text: string): void {
  view.dispatch({ effects: EditorView.announce.of(text) });
}

/** The extensions that apply to every tier. */
function baseExtensions(config: EditorConfig): Extension[] {
  const readOnly = config.readOnly;
  return [
    lineNumbers(),
    highlightActiveLineGutter(),
    highlightActiveLine(),
    highlightSpecialChars(),
    history({ minDepth: 100 }),
    drawSelection(),
    dropCursor(),
    rectangularSelection(),
    crosshairCursor(),
    bracketMatching(),
    indentOnInput(),
    EditorState.allowMultipleSelections.of(true),
    EditorState.tabSize.of(2),
    config.lineSeparator === null ? [] : EditorState.lineSeparator.of(config.lineSeparator),
    EditorState.readOnly.of(readOnly),
    EditorView.editable.of(!readOnly),
    // Research E67: the two facets are not the same thing, and neither stops a user-event change on
    // its own — the filter is the third leg. Programmatic transactions still pass.
    EditorState.changeFilter.of((transaction) => {
      if (!readOnly || !transaction.docChanged) {
        return true;
      }
      return !transaction.isUserEvent("input") && !transaction.isUserEvent("delete");
    }),
    EditorView.perLineTextDirection.of(true),
    EditorView.cspNonce.of(config.cspNonce),
    EditorView.contentAttributes.of({
      "aria-label": config.ariaLabel,
      "aria-multiline": "true",
      "aria-describedby": config.describedBy ?? "cd-editor-status-note",
      spellcheck: "false",
      autocapitalize: "off",
      autocomplete: "off",
    }),
    EditorView.editorAttributes.of({
      class: "cd-codemirror",
      "data-tier": config.tier,
    }),
    keymap.of([
      {
        key: "Mod-s",
        preventDefault: true,
        run: () => {
          config.onSave?.();
          return true;
        },
      },
      {
        // Research §4.7: make Tab move focus out of the editor with one documented keystroke.
        key: "Escape",
        run: (view) => {
          view.setTabFocusMode(true);
          announce(
            view,
            "Tab moves focus out of the editor; press Shift+Tab to go back to typing.",
          );
          return true;
        },
      },
      {
        key: "Shift-Tab",
        run: (view) => {
          view.setTabFocusMode(false);
          return true;
        },
      },
      ...defaultKeymap,
      ...historyKeymap,
      ...searchKeymap,
      ...foldKeymap,
      ...completionKeymap,
    ]),
    search({ top: true }),
    highlightSelectionMatches(),
    // The keystroke→paint probe: a no-op unless the perf harness set `window.__CODEDON_PERF__`
    // (research §7.4 / E71: the rAF measurement, not the Event Timing API).
    perfProbe,
    ...codedonTheme(),
    EditorView.updateListener.of((update) => {
      if (update.docChanged) {
        config.onTextChanged?.(update.state.sliceDoc(0, undefined));
      }
      if (update.selectionSet) {
        const range = update.state.selection.main;
        const head = range.head;
        const line = update.state.doc.lineAt(head);
        const fromLine = update.state.doc.lineAt(range.from);
        const toLine = update.state.doc.lineAt(range.to);
        config.onSelection?.({
          line: line.number,
          column: head - line.from,
          from: range.from,
          to: range.to,
          fromLine: fromLine.number,
          toLine: toLine.number,
          text: update.state.sliceDoc(range.from, range.to),
          empty: range.empty,
        });
      }
    }),
  ];
}

/** The T1-only "nice to have" widgets, all inside the heavy compartment. */
function heavyExtensions(config: EditorConfig): Extension[] {
  if (config.tier !== "t1" || config.readOnly) {
    return [];
  }
  const lsp = config.lsp;
  if (lsp === undefined) {
    return [lintGutter(), autocompletion()];
  }
  // Phase B8.5: the server's completion replaces the default word list, and hover answers from the
  // engine's UTF-16 projection. The B8.5 follow-up adds the two server-result overlays (inlay hints
  // and semantic tokens); both are driven by effects from the Editor after a debounced sync.
  return [
    lintGutter(),
    lspCompletionExtension(lsp),
    lspHoverExtension(lsp),
    lspSignatureHelpExtension(lsp, config.signatureTriggers),
    ...(config.onCodeLens === undefined ? [] : [codeLensExtension(config.onCodeLens)]),
    inlayHintExtension(),
    semanticTokenExtension(),
  ];
}

/** The folding widgets (dropped for T2; they need a parser to be useful). */
function foldExtensions(config: EditorConfig): Extension[] {
  if (config.tier !== "t1") {
    return [];
  }
  return [codeFolding(), foldGutter()];
}

/** Build the editor state for one document. */
export function createEditorState(config: EditorConfig): EditorState {
  return EditorState.create({
    doc: config.text,
    extensions: [
      ...baseExtensions(config),
      languageCompartment.of(config.language ?? []),
      foldCompartment.of(foldExtensions(config)),
      heavyCompartment.of(heavyExtensions(config)),
      // Phase B4: the breakpoint gutter + stopped-line decoration (the dock publishes the state).
      dapGutterExtension(config.path),
      minimapCompartment.of(config.minimap === true && config.tier === "t1" ? minimapPlugin : []),
    ],
  });
}

/** Build a complete editor (state + view) into `parent`. */
export function createEditorView(parent: HTMLElement, config: EditorConfig): EditorView {
  return new EditorView({ state: createEditorState(config), parent });
}

/**
 * Swap the language extension at runtime (a language chunk finishing loading, or a reconfiguration).
 * `Compartment.reconfigure` keeps the document, selection and history (research §4.8 rule 3).
 */
export function reconfigureLanguage(view: EditorView, language: Extension | null): void {
  view.dispatch({
    effects: languageCompartment.reconfigure(language === null ? [] : language),
  });
}

/** Apply the T2 degradation to an existing view: drop language, folding and heavy widgets. */
export function degradeToT2(view: EditorView): void {
  view.dispatch({
    effects: [
      languageCompartment.reconfigure([]),
      foldCompartment.reconfigure([]),
      heavyCompartment.reconfigure([]),
      minimapCompartment.reconfigure([]),
    ],
  });
}

/**
 * Toggle the minimap on a live view (the Settings switch and its command). Reconfiguring the
 * compartment destroys/creates only the minimap plugin: the document, selection, undo history and
 * every other extension survive (research §4.8 rule 3).
 */
export function setMinimap(view: EditorView, enabled: boolean): void {
  view.dispatch({
    effects: minimapCompartment.reconfigure(enabled ? minimapPlugin : []),
  });
}
