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
  Facet,
  Prec,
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
  keymap,
  showTooltip,
  WidgetType,
} from "@codemirror/view";

import {
  DEFAULT_SIGNATURE_TRIGGERS,
  clientLensCommand,
  codeLensAction,
  type CodeLensRow,
  type LintRow,
  type SignatureHelpView,
} from "../../lib/lsp/model";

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
  /** Schema revision 23: `textDocument/signatureHelp`; omitted = no signature popup. */
  signature?(position: LspPositionLike): Promise<SignatureHelpView | null>;
  /** Schema revision 23: run/refuse one code-lens command (the Editor owns confirmation). */
  codeLens?(row: CodeLensRow): void;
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

/**
 * The last fetched inlay hints per document key (schema revision 26).
 *
 * The widgets themselves are display-only; the "accept hint" command needs to know which hint the
 * cursor is on so it can ask the engine to preview that hint's `textEdits`. The cache is a module
 * map because the Editor owns fetching and the LSP bar owns the command.
 */
const latestInlayHints = new Map<string, readonly LspInlayHintLike[]>();

/** Remember the hints last painted for one document. */
export function rememberInlayHints(key: string, hints: readonly LspInlayHintLike[]): void {
  latestInlayHints.set(key, hints);
}

/** Forget one document's hints (tab close). */
export function forgetInlayHints(key: string): void {
  latestInlayHints.delete(key);
}

/**
 * The hint at (or nearest to) a position on `line`: an exact position wins, otherwise the first
 * hint on the same line within `maxDistance` characters. `null` when the line has no hint.
 */
export function inlayHintAt(
  key: string,
  line: number,
  character: number,
  maxDistance = 240,
): LspInlayHintLike | null {
  const hints = latestInlayHints.get(key) ?? [];
  const onLine = hints.filter((hint) => hint.line === line);
  const exact = onLine.find((hint) => hint.character === character);
  if (exact !== undefined) {
    return exact;
  }
  const nearest = onLine
    .filter((hint) => Math.abs(hint.character - character) <= maxDistance)
    .sort(
      (left, right) => Math.abs(left.character - character) - Math.abs(right.character - character),
    )[0];
  return nearest ?? null;
}

/**
 * The server-advertised signature triggers per document key (schema revision 26).
 *
 * `null`/absent means "no server answer yet": the extension falls back to `(`/`,`. The map is read
 * on every keystroke, so a capability probe that resolves after the view was created still takes
 * effect without rebuilding the editor state.
 */
const signatureTriggers = new Map<string, readonly string[]>();

/** Store one document's server trigger characters. */
export function setSignatureTriggers(key: string, triggers: readonly string[]): void {
  signatureTriggers.set(key, triggers);
}

/** The server's trigger characters for one document, when they are known. */
export function signatureTriggersFor(key: string): readonly string[] | null {
  return signatureTriggers.get(key) ?? null;
}

/** Apply (or clear) the view's semantic-token overlay. */
export function applySemanticTokens(
  view: EditorView,
  tokens: readonly LspSemanticTokenLike[],
): void {
  view.dispatch({ effects: setSemanticTokensEffect.of(tokens) });
}

// ── schema revision 23: code lenses and signature help ──────────────────────────────────────

/** Replace the view's code lenses. */
export const setCodeLensesEffect = StateEffect.define<readonly CodeLensRow[]>();
/** Replace (or clear) the view's signature-help popup. */
export const setSignatureHelpEffect = StateEffect.define<SignatureHelpView | null>();

class CodeLensWidget extends WidgetType {
  constructor(
    readonly row: CodeLensRow,
    readonly activate: (row: CodeLensRow) => void,
  ) {
    super();
  }

  override eq(other: CodeLensWidget): boolean {
    return (
      other.row.title === this.row.title &&
      other.row.commandId === this.row.commandId &&
      other.row.executable === this.row.executable &&
      other.row.refused === this.row.refused
    );
  }

  override toDOM(): HTMLElement {
    const host = document.createElement("div");
    host.className = "cd-code-lens";
    // A lens whose command the server does not advertise can still be actionable when it is one of
    // the closed set of client-side editor commands the app maps to in-app navigation (schema
    // revision 26). Everything else stays read-only text with its refusal reason.
    const clientCommand =
      this.row.executable || this.row.refused !== "client_command"
        ? null
        : clientLensCommand(this.row);
    if (this.row.executable || clientCommand !== null) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "cd-code-lens-button";
      button.textContent = this.row.title;
      // The visible label is the server's title; the tooltip names the action class so a Debug lens,
      // a Run lens and a snapshot update are never mistaken for one another.
      const action = codeLensAction(this.row);
      const note =
        action === "navigate"
          ? " (editor command; navigates in the app)"
          : action === "debug"
            ? " (builds the target, then starts a debug session; confirmation required)"
            : action === "update-test"
              ? " (rewrites test snapshots; confirmation required)"
              : this.row.executable && this.row.mutating
                ? " (runs project code; confirmation required)"
                : "";
      button.setAttribute("aria-label", `${this.row.title}${note}`);
      button.title = `${this.row.title} — ${this.row.commandId ?? "no command"}${note}`;
      button.dataset.command = this.row.commandId ?? "";
      button.dataset.action = action;
      button.dataset.mutating = this.row.mutating ? "true" : "false";
      if (clientCommand !== null) {
        button.dataset.clientCommand = "true";
      }
      button.addEventListener("click", (event) => {
        event.preventDefault();
        this.activate(this.row);
      });
      host.appendChild(button);
    } else {
      // A lens whose command the server does not advertise is read-only text, never a dead
      // control: the refusal reason is the honest tooltip.
      const span = document.createElement("span");
      span.className = "cd-code-lens-readonly";
      span.textContent = this.row.title;
      span.setAttribute("aria-disabled", "true");
      const reason = this.row.refused ?? "no command";
      span.title =
        this.row.commandId === null
          ? `Read-only code lens (${reason})`
          : `Read-only code lens (${reason}): ${this.row.commandId}`;
      host.appendChild(span);
    }
    return host;
  }
}

/** Build the code-lens decoration set for a document state (exported for browser tests). */
export function buildCodeLensDecorations(
  state: EditorState,
  rows: readonly CodeLensRow[],
  activate: (row: CodeLensRow) => void,
): DecorationSet {
  const decorations = rows
    .map((row) => {
      const line = Math.min(Math.max(row.line, 0), state.doc.lines - 1) + 1;
      const offset = state.doc.line(line).from;
      return Decoration.widget({
        widget: new CodeLensWidget(row, activate),
        side: -1,
        block: true,
      }).range(offset);
    })
    .sort((left, right) => left.from - right.from);
  return Decoration.set(decorations, true);
}

const codeLensField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(value, transaction) {
    for (const effect of transaction.effects) {
      if (effect.is(setCodeLensesEffect)) {
        const activate = transaction.state.facet(codeLensActivation);
        return buildCodeLensDecorations(transaction.state, effect.value, activate);
      }
    }
    return value.map(transaction.changes);
  },
  provide: (field) => EditorView.decorations.from(field),
});

const codeLensActivation = Facet.define<(row: CodeLensRow) => void, (row: CodeLensRow) => void>({
  combine: (values) => values[values.length - 1] ?? ((): void => undefined),
});

/** The code-lens extension (heavy compartment: T1 only). */
export function codeLensExtension(activate: (row: CodeLensRow) => void): Extension {
  return [codeLensActivation.of(activate), codeLensField];
}

/** Apply (or clear) the view's code lenses. */
export function applyCodeLenses(view: EditorView, rows: readonly CodeLensRow[]): void {
  view.dispatch({ effects: setCodeLensesEffect.of(rows) });
}

/** Text for one parameter (already resolved to a string by the engine's decoder). */
function parameterText(parameter: { label: string }): string {
  return parameter.label;
}

/**
 * Build the signature-help panel (exported for browser tests).
 *
 * The active overload is shown in full with every parameter; the active parameter is marked with
 * `aria-current="true"` and bold text. Additional overloads are listed compactly, so "show
 * overloads" is real content rather than a count.
 */
export function buildSignaturePanel(help: SignatureHelpView): HTMLElement {
  const host = document.createElement("div");
  host.className = "cd-signature-help";
  host.setAttribute("role", "status");
  host.setAttribute("aria-live", "polite");
  host.setAttribute("aria-label", "Signature help");
  const active = help.signatures[help.activeSignature] ?? help.signatures[0];
  if (active === undefined) {
    return host;
  }
  if (help.signatures.length > 1) {
    const position = document.createElement("div");
    position.className = "cd-signature-count";
    position.textContent = `Signature ${help.activeSignature + 1} of ${help.signatures.length}`;
    host.appendChild(position);
    // Every overload's label is real content: "show overloads" is not a count-only promise.
    const overloads = document.createElement("ul");
    overloads.className = "cd-signature-overloads";
    overloads.setAttribute("aria-label", "Overloads");
    help.signatures.forEach((signature, index) => {
      const item = document.createElement("li");
      item.textContent = signature.label;
      if (index === help.activeSignature) {
        item.setAttribute("aria-current", "true");
      }
      overloads.appendChild(item);
    });
    host.appendChild(overloads);
  }
  const label = document.createElement("div");
  label.className = "cd-signature-label";
  label.textContent = active.label;
  host.appendChild(label);
  if (active.parameters.length > 0) {
    const parameters = document.createElement("ul");
    parameters.className = "cd-signature-parameters";
    active.parameters.forEach((parameter, index) => {
      const item = document.createElement("li");
      const isActive = help.activeParameter === index;
      item.textContent = parameterText(parameter);
      if (isActive) {
        item.classList.add("cd-signature-parameter-active");
        item.setAttribute("aria-current", "true");
        item.setAttribute("data-active-parameter", "true");
      }
      if (parameter.documentation !== null) {
        item.title = parameter.documentation;
      }
      parameters.appendChild(item);
    });
    host.appendChild(parameters);
  }
  if (active.documentation !== null) {
    const documentation = document.createElement("p");
    documentation.className = "cd-signature-documentation";
    documentation.textContent = active.documentation;
    host.appendChild(documentation);
  }
  return host;
}

const signatureHelpField = StateField.define<SignatureHelpView | null>({
  create: () => null,
  update(value, transaction) {
    for (const effect of transaction.effects) {
      if (effect.is(setSignatureHelpEffect)) {
        return effect.value;
      }
    }
    return transaction.docChanged ? null : value;
  },
});

const signatureTooltip = showTooltip.computeN([signatureHelpField], (state) => {
  const help = state.field(signatureHelpField);
  if (help === null) {
    return [];
  }
  return [
    {
      pos: state.selection.main.head,
      above: false,
      strictSide: false,
      create: () => ({ dom: buildSignaturePanel(help) }),
    },
  ];
});

/** Cycle the active overload with the keyboard (`Alt-ArrowUp/Down`, Escape closes). */
const signatureHelpKeymap = keymap.of([
  {
    key: "Escape",
    run: (view) => {
      if (view.state.field(signatureHelpField) === null) {
        return false;
      }
      view.dispatch({ effects: setSignatureHelpEffect.of(null) });
      return true;
    },
  },
  {
    key: "Alt-ArrowDown",
    run: (view) => cycleSignature(view, 1),
  },
  {
    key: "Alt-ArrowUp",
    run: (view) => cycleSignature(view, -1),
  },
]);

function cycleSignature(view: EditorView, delta: number): boolean {
  const help = view.state.field(signatureHelpField);
  if (help === null || help.signatures.length < 2) {
    return false;
  }
  const count = help.signatures.length;
  const next = (help.activeSignature + delta + count) % count;
  view.dispatch({
    effects: setSignatureHelpEffect.of({ ...help, activeSignature: next }),
  });
  return true;
}

/** Debounced signature request per view (a keystroke burst makes one hop). */
const signatureTimers = new WeakMap<EditorView, ReturnType<typeof setTimeout>>();

function requestSignature(
  view: EditorView,
  provider: LspEditorProviders,
  position: LspPositionLike,
): void {
  const existing = signatureTimers.get(view);
  if (existing !== undefined) {
    clearTimeout(existing);
  }
  const timer = setTimeout(() => {
    signatureTimers.delete(view);
    void provider
      .signature?.(position)
      .then((help) => {
        if (!view.dom.isConnected) {
          return;
        }
        view.dispatch({ effects: setSignatureHelpEffect.of(help) });
      })
      .catch(() => {
        // A server refusal is no popup, not an editor error.
      });
  }, 120);
  signatureTimers.set(view, timer);
}

/**
 * The signature-help extension: triggers after the server's own `triggerCharacters` (or `(`/`,`
 * until its capability is known), on any typing while the popup is open, plus `Ctrl-Shift-Space`
 * for an explicit request. The popup shows every overload and marks the server's active parameter;
 * `Alt-ArrowUp/Down` cycles overloads and `Escape` closes it.
 */
export function lspSignatureHelpExtension(
  provider: LspEditorProviders,
  getTriggerCharacters?: () => readonly string[] | null,
): Extension {
  if (provider.signature === undefined) {
    return [];
  }
  return [
    signatureHelpField,
    signatureTooltip,
    Prec.high(signatureHelpKeymap),
    keymap.of([
      {
        key: "Ctrl-Shift-Space",
        run: (view) => {
          requestSignature(view, provider, positionAt(view.state, view.state.selection.main.head));
          return true;
        },
      },
    ]),
    EditorView.updateListener.of((update) => {
      if (!update.docChanged) {
        return;
      }
      const head = update.state.selection.main.head;
      const before = update.state.sliceDoc(Math.max(0, head - 1), head);
      const open = update.state.field(signatureHelpField) !== null;
      const triggers = getTriggerCharacters?.() ?? DEFAULT_SIGNATURE_TRIGGERS;
      if (!open && !triggers.includes(before)) {
        return;
      }
      requestSignature(update.view, provider, positionAt(update.state, head));
    }),
  ];
}
