/**
 * Small pure text helpers for the terminal surface (phase B8.2).
 *
 * The pane keeps a bounded **text mirror** of the bytes it has received so the shell can (a) give
 * screen readers a stable log, (b) search the captured output, (c) save a transcript and (d) persist
 * a raw tail. The mirror is explicitly *not* the VT grid: it is the escape-stripped byte stream, so
 * a full-screen program reads as fragments. That limitation is stated in the UI, not hidden.
 */

/** The maximum characters the in-memory mirror keeps (the tail is what a human reads). */
export const MIRROR_LIMIT_CHARS = 64 * 1024;

// CSI, OSC, DCS, and the two-character escapes. This is deliberately a bounded subset: it is for a
// human/assistive mirror, not a VT implementation (`xterm.js` is the renderer).
const ANSI =
  // eslint-disable-next-line no-control-regex -- the escape-sequence grammar is the point
  /\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07]*(?:\x07|\x1b\\)|\x1b[@-Z\\-_]|\x1b[PX^_].*?\x1b\\/gsu;

/** Strip terminal escape sequences from a chunk (lossy by design; see the module comment). */
export function stripAnsi(text: string): string {
  return text.replace(ANSI, "");
}

/**
 * Append a chunk to a bounded mirror, keeping the newest `limit` characters and never starting on a
 * lone low surrogate (a cut mid-pair would paint one replacement glyph).
 */
export function appendBounded(current: string, chunk: string, limit = MIRROR_LIMIT_CHARS): string {
  if (chunk.length === 0) return current;
  const combined = current + chunk;
  if (combined.length <= limit) return combined;
  let start = combined.length - limit;
  const code = combined.charCodeAt(start);
  if (code >= 0xdc00 && code <= 0xdfff) start += 1;
  return combined.slice(start);
}

/** Decode one raw byte chunk with a streaming UTF-8 decoder (a chunk may split a codepoint). */
export function makeDecoder(): (bytes: Uint8Array) => string {
  const decoder = new TextDecoder("utf-8", { fatal: false });
  return (bytes: Uint8Array) => decoder.decode(bytes, { stream: true });
}

/** The last `count` lines of a text (for a search preview / a transcript header excerpt). */
export function lastLines(text: string, count: number): string[] {
  const lines = text.split(/\r?\n/);
  if (lines.length > 0 && lines[lines.length - 1] === "") lines.pop();
  return lines.slice(Math.max(0, lines.length - count));
}

/** One search hit in the captured output. */
export interface TextHit {
  index: number;
  line: number;
  preview: string;
}

/** Case-insensitive substring search over the mirror (wraps are the caller's concern). */
export function searchText(text: string, query: string): TextHit[] {
  if (query.length === 0) return [];
  const haystack = text.toLowerCase();
  const needle = query.toLowerCase();
  const hits: TextHit[] = [];
  let index = haystack.indexOf(needle);
  while (index !== -1) {
    const before = text.slice(0, index);
    const line = (before.match(/\n/g) ?? []).length + 1;
    const lineStart = before.lastIndexOf("\n") + 1;
    let lineEnd = text.indexOf("\n", index);
    if (lineEnd === -1) lineEnd = text.length;
    hits.push({ index, line, preview: text.slice(lineStart, lineEnd).slice(0, 200) });
    index = haystack.indexOf(needle, index + needle.length);
    if (hits.length >= 500) break;
  }
  return hits;
}

/** The accessible one-line summary of a search (`2 of 7`) or the empty state wording. */
export function searchSummary(hits: readonly TextHit[], current: number): string {
  if (hits.length === 0) return "no matches";
  const position = Math.min(Math.max(current, 1), hits.length);
  return `${position} of ${hits.length}`;
}
