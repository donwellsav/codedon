/**
 * The CodeMirror 6 half of the LSP integration (phase B8.5).
 *
 * Three pieces, each a small CM extension:
 *  - **hover**: `hoverTooltip` calls the engine's `lsp_request {method:"hover"}` and renders the
 *    server's text in a tooltip (the engine already translated positions to UTF-16);
 *  - **completion**: `autocompletion` calls `method:"completion"` and offers the server's items;
 *  - **diagnostics**: `applyDiagnostics` maps the shell's applied `lsp.diagnostics` rows to
 *    `@codemirror/lint` diagnostics, so the lint gutter paints the server's ranges.
 *
 * Position conversion: CodeMirror document offsets are UTF-16 code units, which is exactly the wire's
 * position encoding, so the conversion is a line-offset sum — no byte mapping and no encoding guess.
 */
import {
  autocompletion,
  type CompletionContext,
  type CompletionResult,
} from "@codemirror/autocomplete";
import { setDiagnostics, type Diagnostic as CmDiagnostic } from "@codemirror/lint";
import type { EditorState } from "@codemirror/state";
import { hoverTooltip, type EditorView } from "@codemirror/view";

import type { LintRow } from "../../lib/lsp/model";

/** A UTF-16 position on the engine's wire. */
export interface LspPositionLike {
  line: number;
  character: number;
}

/** The provider the editor registers with the engine (async; a refusal yields null/[]). */
export interface LspEditorProviders {
  hover(position: LspPositionLike): Promise<string | null>;
  complete(
    position: LspPositionLike,
  ): Promise<Array<{ label: string; detail: string | null; insertText: string }>>;
}

/** Offset → 0-based UTF-16 line/character (the engine's vocabulary). */
export function positionAt(state: EditorState, offset: number): LspPositionLike {
  const clamped = Math.max(0, Math.min(offset, state.doc.length));
  const line = state.doc.lineAt(clamped);
  return { line: line.number - 1, character: clamped - line.from };
}

/** 0-based UTF-16 line/character → document offset (clamped to the line's end). */
export function offsetAt(state: EditorState, position: LspPositionLike): number {
  const lineNumber = Math.min(Math.max(position.line, 0), state.doc.lines - 1) + 1;
  const line = state.doc.line(lineNumber);
  return Math.min(line.from + Math.max(position.character, 0), line.to);
}

/** The hover tooltip extension. */
export function lspHoverExtension(provider: LspEditorProviders): ReturnType<typeof hoverTooltip> {
  return hoverTooltip(async (view, position) => {
    const text = await provider.hover(positionAt(view.state, position));
    if (text === null || text.trim().length === 0) {
      return null;
    }
    return {
      pos: position,
      create() {
        const dom = document.createElement("div");
        dom.className = "cd-hover";
        dom.textContent = text;
        return { dom };
      },
    };
  });
}

/** The completion source the extension installs. */
function completionSource(provider: LspEditorProviders) {
  return async (context: CompletionContext): Promise<CompletionResult | null> => {
    // Only ask the server for an explicit request or after a word character (never on every space).
    const word = context.matchBefore(/[\w$]+$/u);
    if (!context.explicit && (word === null || word.from === word.to)) {
      return null;
    }
    const items = await provider.complete(positionAt(context.state, context.pos));
    if (items.length === 0) {
      return null;
    }
    return {
      from: word?.from ?? context.pos,
      options: items.map((item) => ({
        label: item.label,
        ...(item.detail === null ? {} : { detail: item.detail }),
        apply: item.insertText,
      })),
    };
  };
}

/** The completion extension (heavy compartment: T1 only). */
export function lspCompletionExtension(provider: LspEditorProviders) {
  return autocompletion({ override: [completionSource(provider)] });
}

/** Apply the current document's lint rows to the view (called on every diagnostics state change). */
export function applyDiagnostics(view: EditorView, rows: readonly LintRow[]): void {
  const diagnostics: CmDiagnostic[] = rows.map((row) => ({
    from: Math.min(row.from, view.state.doc.length),
    to: Math.min(Math.max(row.to, row.from), view.state.doc.length),
    severity: row.severity === "hint" ? "info" : row.severity,
    message: row.message,
    source: row.source,
  }));
  view.dispatch(setDiagnostics(view.state, diagnostics));
}
