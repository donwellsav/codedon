/**
 * The CodeMirror 6 theme, derived from the step-6 design tokens (research §4.1: "the theme is a CM6
 * theme derived from codedon's token roles").
 *
 * Nothing here is a colour decision made by CodeMirror: every value is a `var(--…)` token reference,
 * so the editor and the rest of the shell cannot drift, and forced-colours/high-contrast keeps
 * working because the tokens switch under `@media (forced-colors: active)`.
 *
 * The theme also carries the two layout rules research §4.8 makes a requirement:
 *  - **a bounded height** (the editor is a flex child with `min-height: 0`, never content-height —
 *    the "gigantic text file" pathology);
 *  - a monospace font stack from the type tokens, with a real line-height so the viewport measure
 *    is stable.
 */

import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import type { Extension } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { tags as t } from "@lezer/highlight";

/** The editor chrome + syntax palette, expressed only in design tokens. */
export const codedonEditorTheme = EditorView.theme(
  {
    "&": {
      color: "var(--text-primary)",
      backgroundColor: "var(--surface-1)",
      height: "100%",
      fontFamily: "var(--font-mono)",
      fontSize: "var(--text-md)",
    },
    "&.cm-focused": {
      outline: "none",
    },
    ".cm-scroller": {
      fontFamily: "var(--font-mono)",
      lineHeight: "1.55",
      overflow: "auto",
    },
    ".cm-content": {
      caretColor: "var(--accent-strong)",
      padding: "var(--space-2) 0",
    },
    ".cm-line": {
      padding: "0 var(--space-3)",
    },
    ".cm-gutters": {
      backgroundColor: "var(--surface-1)",
      color: "var(--text-muted)",
      border: "none",
      borderRight: "1px solid var(--border-subtle)",
    },
    ".cm-lineNumbers .cm-gutterElement": {
      padding: "0 var(--space-2) 0 var(--space-3)",
      minWidth: "2.5em",
    },
    ".cm-activeLineGutter": {
      backgroundColor: "var(--surface-2)",
      color: "var(--text-secondary)",
    },
    ".cm-activeLine": {
      backgroundColor: "color-mix(in srgb, var(--surface-2) 55%, transparent)",
    },
    "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection": {
      backgroundColor: "color-mix(in srgb, var(--accent) 30%, transparent)",
    },
    ".cm-cursor, .cm-dropCursor": {
      borderLeftColor: "var(--accent-strong)",
      borderLeftWidth: "2px",
    },
    ".cm-searchMatch": {
      backgroundColor: "color-mix(in srgb, var(--warning) 30%, transparent)",
      outline: "1px solid var(--warning)",
    },
    ".cm-searchMatch.cm-searchMatch-selected": {
      backgroundColor: "color-mix(in srgb, var(--warning) 50%, transparent)",
    },
    ".cm-selectionMatch": {
      backgroundColor: "color-mix(in srgb, var(--accent) 18%, transparent)",
    },
    ".cm-panels": {
      backgroundColor: "var(--surface-2)",
      color: "var(--text-primary)",
      borderTop: "1px solid var(--border-strong)",
    },
    ".cm-panel input, .cm-panel button": {
      backgroundColor: "var(--surface-1)",
      color: "var(--text-primary)",
      border: "1px solid var(--border-strong)",
      borderRadius: "var(--radius-sm)",
      padding: "2px var(--space-2)",
      fontFamily: "var(--font-ui)",
    },
    ".cm-tooltip": {
      backgroundColor: "var(--surface-3)",
      color: "var(--text-primary)",
      border: "1px solid var(--border-strong)",
      borderRadius: "var(--radius-sm)",
    },
    ".cm-tooltip-autocomplete > ul > li[aria-selected]": {
      backgroundColor: "var(--surface-active)",
      color: "var(--text-primary)",
    },
    ".cm-diagnostic": {
      fontFamily: "var(--font-ui)",
      fontSize: "var(--text-sm)",
    },
    ".cm-diagnostic-error": { borderLeft: "3px solid var(--danger)" },
    ".cm-diagnostic-warning": { borderLeft: "3px solid var(--warning)" },
    ".cm-diagnostic-info": { borderLeft: "3px solid var(--info)" },
    ".cm-foldPlaceholder": {
      backgroundColor: "var(--surface-3)",
      color: "var(--text-secondary)",
      border: "1px solid var(--border-strong)",
      borderRadius: "var(--radius-sm)",
    },
    ".cm-readonly-badge": {
      color: "var(--warning)",
    },
    // The first-party minimap (`lib/editor/minimap.ts`): a decoration canvas on the pane's right
    // edge. The plugin reserves the same column with an inline scroller margin (CodeMirror owns the
    // editor root's class attribute); every colour here is a token, so the canvas ink/accent follow
    // the theme and forced-colours.
    ".cm-minimap": {
      position: "absolute",
      insetBlockStart: "0",
      insetBlockEnd: "0",
      insetInlineEnd: "0",
      // A canvas is a replaced element: without an explicit height the absolutely-positioned
      // top/bottom pair resolves its intrinsic (backing-store) height instead of the pane's.
      height: "100%",
      width: "72px",
      color: "var(--text-muted)",
      backgroundColor: "var(--surface-1)",
      borderInlineStart: "1px solid var(--border-subtle)",
      cursor: "pointer",
      touchAction: "none",
      zIndex: "4",
      "--cd-minimap-accent": "var(--accent)",
    },
  },
  { dark: true },
);

/** The syntax palette, mapped onto token roles. */
export const codedonHighlightStyle = HighlightStyle.define([
  { tag: t.keyword, color: "var(--accent-strong)" },
  {
    tag: [t.name, t.deleted, t.character, t.propertyName, t.macroName],
    color: "var(--text-primary)",
  },
  { tag: [t.function(t.variableName), t.labelName], color: "var(--accent)" },
  { tag: [t.color, t.constant(t.name), t.standard(t.name)], color: "var(--warning)" },
  { tag: [t.definition(t.name), t.separator], color: "var(--text-primary)" },
  {
    tag: [
      t.typeName,
      t.className,
      t.number,
      t.changed,
      t.annotation,
      t.modifier,
      t.self,
      t.namespace,
    ],
    color: "var(--info)",
  },
  {
    tag: [t.operator, t.operatorKeyword, t.url, t.escape, t.regexp, t.link, t.special(t.string)],
    color: "var(--success)",
  },
  { tag: [t.meta, t.comment], color: "var(--text-muted)", fontStyle: "italic" },
  { tag: t.strong, fontWeight: "bold" },
  { tag: t.emphasis, fontStyle: "italic" },
  { tag: t.strikethrough, textDecoration: "line-through" },
  { tag: t.link, color: "var(--info)", textDecoration: "underline" },
  { tag: t.heading, fontWeight: "bold", color: "var(--accent)" },
  { tag: [t.atom, t.bool, t.special(t.variableName)], color: "var(--warning)" },
  { tag: t.invalid, color: "var(--danger)" },
]);

/** Everything the editor needs to look like codedon (one extension). */
export function codedonTheme(): Extension[] {
  return [codedonEditorTheme, syntaxHighlighting(codedonHighlightStyle)];
}
