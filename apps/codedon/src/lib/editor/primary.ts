/**
 * UTF-16 ↔ line/column helpers (research E63/E57).
 *
 * CodeMirror's offsets are UTF-16 code units with a line break counting as **one** unit; the engine
 * speaks the same units at the boundary (LSP's default encoding) and converts to bytes itself. These
 * helpers exist so the UI never converts to bytes and never counts UTF-8, and so the "lone
 * surrogate" refusal has a tested implementation on the webview side too.
 *
 * The Rust crate owns the authoritative mapping (`codedon-document::LineIndex`); this file mirrors
 * the small part the webview needs, and `fixtures/editor/positions.json` is shared by both test
 * suites so the two implementations cannot drift silently.
 */

import type { EditorState } from "@codemirror/state";

/** A 1-based line, 0-based UTF-16 column position (LSP's shape). */
export interface LineColumn {
  line: number;
  column: number;
}

/** True when the string is a valid UTF-16 sequence (no lone surrogate). */
export function isWellFormedUtf16(text: string): boolean {
  for (let index = 0; index < text.length; index += 1) {
    const unit = text.charCodeAt(index);
    if (unit >= 0xd800 && unit <= 0xdbff) {
      const next = text.charCodeAt(index + 1);
      if (!(next >= 0xdc00 && next <= 0xdfff)) {
        return false;
      }
      index += 1;
    } else if (unit >= 0xdc00 && unit <= 0xdfff) {
      return false;
    }
  }
  return true;
}

/** The offset of the first lone surrogate, or `-1` when the text is well-formed. */
export function invalidUtf16Offset(text: string): number {
  for (let index = 0; index < text.length; index += 1) {
    const unit = text.charCodeAt(index);
    if (unit >= 0xd800 && unit <= 0xdbff) {
      const next = text.charCodeAt(index + 1);
      if (!(next >= 0xdc00 && next <= 0xdfff)) {
        return index;
      }
      index += 1;
    } else if (unit >= 0xdc00 && unit <= 0xdfff) {
      return index;
    }
  }
  return -1;
}

/** The UTF-16 length of a string (JS strings are already UTF-16 sequences). */
export function utf16Length(text: string): number {
  return text.length;
}

/** The text between two CM6 offsets, using the configured line separator (the save payload). */
export function sliceDocument(state: EditorState): string {
  return state.sliceDoc(0, undefined);
}

/**
 * The display form of a document's normalized text.
 *
 * CodeMirror's `lineSeparator` facet is **exclusive**: when it is set, only that precise separator
 * splits lines, so a state created from `\n`-joined text with `lineSeparator: "\r\n"` is **one
 * line**. The engine's wire text is always normalized (`\n`) and the file's terminators live in the
 * EOL map, so the editor converts on the way in and out:
 *
 * - `displayText(normalized, separator)` — normalize → the editor's document;
 * - `protocolText(editorText, separator)` — the editor's document → the normalized wire text.
 *
 * A file with no terminators has no dominant separator; `null` means CM6's default `\n`.
 */
export function displayText(normalized: string, separator: string | null): string {
  if (separator === null || separator === "\n") {
    return normalized;
  }
  return normalized.split("\n").join(separator);
}

/** The reverse of [`displayText`]: the editor's document → the normalized wire text. */
export function protocolText(editorText: string, separator: string | null): string {
  if (separator === null || separator === "\n") {
    return editorText;
  }
  return editorText.split(separator).join("\n");
}

/** A CM6 offset → `{line, column}` (1-based line, 0-based UTF-16 column). */
export function offsetToLineColumn(state: EditorState, offset: number): LineColumn {
  const line = state.doc.lineAt(offset);
  return { line: line.number, column: offset - line.from };
}

/** `{line, column}` → a CM6 offset, or `null` when the position does not exist. */
export function lineColumnToOffset(state: EditorState, position: LineColumn): number | null {
  if (position.line < 1 || position.line > state.doc.lines) {
    return null;
  }
  const line = state.doc.line(position.line);
  if (position.column < 0 || position.column > line.length) {
    return null;
  }
  return line.from + position.column;
}

/**
 * Parse the engine's RLE EOL map (`"412:crlf,1:lf"`) and return the dominant terminator's CM6
 * `lineSeparator` value, or `null` when the file has no terminators.
 *
 * The map — not this value — is the authority on save; the facet only makes `<Enter>` insert the
 * terminator the file already uses (research E57).
 */
export function dominantLineSeparator(eolMap: string): string | null {
  if (eolMap.length === 0) {
    return null;
  }
  let bestLength = 0;
  let best: string | null = null;
  for (const run of eolMap.split(",")) {
    const [lengthText, kind] = run.split(":");
    const length = Number.parseInt(lengthText ?? "", 10);
    if (!Number.isFinite(length) || length <= 0) {
      continue;
    }
    if (length > bestLength) {
      bestLength = length;
      best = kind === "crlf" ? "\r\n" : kind === "cr" ? "\r" : "\n";
    }
  }
  return best;
}

/** The number of logical lines in a normalized text. */
export function lineCountOf(text: string): number {
  let count = 1;
  for (let index = 0; index < text.length; index += 1) {
    if (text.charCodeAt(index) === 10) {
      count += 1;
    }
  }
  return count;
}
