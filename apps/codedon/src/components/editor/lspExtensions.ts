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
import {
  StateEffect,
  StateField,
  type EditorState,
  type Extension,
  type Range,
} from "@codemirror/state";
import {
  Decoration,
  type DecorationSet,
  EditorView,
  hoverTooltip,
  WidgetType,
} from "@codemirror/view";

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

// ── phase B8.5 follow-up: inlay hints and semantic tokens ──────────────────────────────────
//
// Both are *decorations driven by engine results*, not providers: the Editor fetches the server
// result after the debounced `did_change` and dispatches one of these effects. Keeping the render
// layer pure (a state field + a decoration builder) is what makes the CM6 view testable in browser
// mode without a server, and it keeps an LSP hiccup from disturbing the document state.

/** One inlay hint, already in UTF-16 positions. */
export interface LspInlayHintLike {
  line: number;
  character: number;
  label: string;
  kind: string;
  tooltip?: string | null;
  paddingLeft?: boolean;
  paddingRight?: boolean;
}

/** One decoded semantic token, already in UTF-16 positions. */
export interface LspSemanticTokenLike {
  line: number;
  character: number;
  length: number;
  tokenType: string;
  modifiers?: readonly string[];
}

/** Replace the view's inlay hints. */
export const setInlayHintsEffect = StateEffect.define<readonly LspInlayHintLike[]>();
/** Replace the view's semantic-token overlay. */
export const setSemanticTokensEffect = StateEffect.define<readonly LspSemanticTokenLike[]>();

class InlayHintWidget extends WidgetType {
  constructor(
    readonly label: string,
    readonly kind: string,
    readonly tooltip: string | null,
  ) {
    super();
  }

  override eq(other: InlayHintWidget): boolean {
    return other.label === this.label && other.kind === this.kind && other.tooltip === this.tooltip;
  }

  override toDOM(): HTMLElement {
    const span = document.createElement("span");
    span.className = `cd-inlay-hint cd-inlay-hint-${this.kind || "none"}`;
    span.textContent = this.label;
    // The hint is supplementary: the source text is the accessible content, the widget is not.
    span.setAttribute("aria-hidden", "true");
    if (this.tooltip !== null) {
      span.title = this.tooltip;
    }
    return span;
  }

  override ignoreEvent(): boolean {
    return true;
  }
}

/** Build the inlay-hint decoration set for a document state (exported for browser tests). */
export function buildInlayHintDecorations(
  state: EditorState,
  hints: readonly LspInlayHintLike[],
): DecorationSet {
  const ranges = hints
    .map((hint) => {
      const offset = offsetAt(state, { line: hint.line, character: hint.character });
      return Decoration.widget({
        widget: new InlayHintWidget(hint.label, hint.kind, hint.tooltip ?? null),
        side: 1,
      }).range(offset);
    })
    .sort((left, right) => left.from - right.from);
  return Decoration.set(ranges, true);
}

/** The CSS class suffix for a semantic token type (`function` → `cd-sem-tok-function`). */
export function semanticTokenClass(tokenType: string): string {
  const safe = tokenType.toLowerCase().replace(/[^a-z0-9_-]/g, "-");
  return `cd-sem-tok cd-sem-tok-${safe}`;
}

/** Build the semantic-token mark decoration set (exported for browser tests). */
export function buildSemanticTokenDecorations(
  state: EditorState,
  tokens: readonly LspSemanticTokenLike[],
): DecorationSet {
  const ranges = tokens
    .map((token) => {
      const from = offsetAt(state, { line: token.line, character: token.character });
      const to = offsetAt(state, {
        line: token.line,
        character: token.character + Math.max(0, token.length),
      });
      if (to <= from) {
        return null;
      }
      return Decoration.mark({ class: semanticTokenClass(token.tokenType) }).range(from, to);
    })
    .filter((range): range is Range<Decoration> => range !== null)
    .sort((left, right) => left.from - right.from || left.to - right.to);
  return Decoration.set(ranges, true);
}

const inlayHintField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(value, transaction) {
    for (const effect of transaction.effects) {
      if (effect.is(setInlayHintsEffect)) {
        return buildInlayHintDecorations(transaction.state, effect.value);
      }
    }
    return value.map(transaction.changes);
  },
  provide: (field) => EditorView.decorations.from(field),
});

const semanticTokenField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(value, transaction) {
    for (const effect of transaction.effects) {
      if (effect.is(setSemanticTokensEffect)) {
        return buildSemanticTokenDecorations(transaction.state, effect.value);
      }
    }
    return value.map(transaction.changes);
  },
  provide: (field) => EditorView.decorations.from(field),
});

/** The inlay-hint extension (heavy compartment: T1 only). */
export function inlayHintExtension(): Extension {
  return inlayHintField;
}

/** The semantic-token overlay extension (heavy compartment: T1 only). */
export function semanticTokenExtension(): Extension {
  return semanticTokenField;
}

/** Apply (or clear) the view's inlay hints. */
export function applyInlayHints(view: EditorView, hints: readonly LspInlayHintLike[]): void {
  view.dispatch({ effects: setInlayHintsEffect.of(hints) });
}

/** Apply (or clear) the view's semantic-token overlay. */
export function applySemanticTokens(
  view: EditorView,
  tokens: readonly LspSemanticTokenLike[],
): void {
  view.dispatch({ effects: setSemanticTokensEffect.of(tokens) });
}
