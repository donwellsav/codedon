/**
 * The bracketed-paste guard — a pure rule, ported from the previous implementation's desktop tests
 * (the opencode-rune `judge`/`without_last_break` rules, MIT © Anomaly; see THIRD_PARTY-WEB.md).
 *
 * The rule did not change with the renderer: a multi-line or control-character paste asks the user
 * before it is sent; a paste's **final** line break is stripped when the program did not request
 * bracketed paste (otherwise a pasted command would execute immediately); a paste containing the
 * bracketed-paste end marker `ESC[201~` always asks, because it could close the mode early.
 *
 * This module has no DOM and no xterm dependency: the terminal component is the only caller and the
 * Vitest suite pins the rule.
 */

/** What the caller should do with a paste. */
export type PasteDecision =
  /** Send the (possibly stripped) text without asking. */
  | { kind: "send"; text: string; strippedLastBreak: boolean }
  /** Ask the user first. `reason` is shown in the confirmation. */
  | { kind: "ask"; text: string; reason: string };

/** The bracketed-paste end marker a hostile paste can smuggle in. */
export const BRACKETED_PASTE_END = "\x1b[201~";

/** Control characters (other than tab) that make a paste risky. */
// eslint-disable-next-line no-control-regex
const CONTROL_CHARS = /[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/;

/**
 * Judge a paste.
 *
 * @param text the pasted text exactly as the clipboard delivered it
 * @param bracketedPaste whether the program enabled bracketed paste (xterm's `bracketedPasteMode`)
 */
export function judge(text: string, bracketedPaste: boolean): PasteDecision {
  if (text.length === 0) {
    return { kind: "send", text, strippedLastBreak: false };
  }
  if (text.includes(BRACKETED_PASTE_END)) {
    return {
      kind: "ask",
      text,
      reason: "the paste contains the bracketed-paste end marker (ESC[201~)",
    };
  }
  if (CONTROL_CHARS.test(text)) {
    return { kind: "ask", text, reason: "the paste contains control characters" };
  }
  // The paste's own final line break is not a second command line: without bracketed paste it is
  // stripped (and sent), with bracketed paste it is safe as-is. Everything before it counts.
  const stripped = withoutLastBreak(text);
  const body = stripped.text;
  const lineBreaks = (body.match(/\n/g) ?? []).length + (/\r(?!\n)/.test(body) ? 1 : 0);
  if (lineBreaks > 0) {
    return {
      kind: "ask",
      text,
      reason: `the paste contains ${lineBreaks} line break(s)`,
    };
  }
  if (!bracketedPaste && stripped.stripped) {
    return { kind: "send", text: body, strippedLastBreak: true };
  }
  return { kind: "send", text, strippedLastBreak: false };
}

/**
 * Remove one trailing line break (`\r\n` or `\n`) from the end of a paste. Callers strip only when
 * `judge` says the program is not in bracketed paste mode.
 */
export function withoutLastBreak(text: string): { text: string; stripped: boolean } {
  if (text.endsWith("\r\n")) {
    return { text: text.slice(0, -2), stripped: true };
  }
  if (text.endsWith("\n")) {
    return { text: text.slice(0, -1), stripped: true };
  }
  return { text, stripped: false };
}

/**
 * Whether a screen line looks like a permission/confirmation menu the *agent tool* must not type
 * into. Ported from the desktop rule: the human answers these, not a supervising agent.
 */
export function looksLikeConfirmationMenu(line: string): boolean {
  const lower = line.trim().toLowerCase();
  if (lower.length === 0) return false;
  return (
    lower.includes("[y/n]") ||
    lower.includes("(y/n)") ||
    lower.includes("yes/no") ||
    lower.includes("allow") ||
    lower.includes("approve") ||
    lower.includes("permission") ||
    lower.includes("confirm") ||
    lower.includes("deny")
  );
}

/** The preview cap the dialog shows: 8 lines of 120 characters each. */
export const PREVIEW_MAX_LINES = 8;
export const PREVIEW_MAX_CHARS = 120;

/** One preview row: the shown text (control characters as pictures) and whether it was cut. */
export interface PreviewLine {
  /** 1-based line number as the paste will run it. */
  line: number;
  text: string;
  /** True when this row was cut at the 120-character cap. */
  cut: boolean;
}

/** The dialog's preview of a paste. */
export interface PastePreview {
  lines: PreviewLine[];
  /** The true number of lines the paste contains (not the number shown). */
  totalLines: number;
  /** `totalLines - lines.length` when positive: the "N more line(s) not shown" count. */
  hiddenLines: number;
  /** True when any shown row was cut at the character cap. */
  cut: boolean;
}

/** Control characters as their Unicode picture (a tab is one space, per the old dialog's rule). */
export function controlPicture(character: string): string {
  const code = character.codePointAt(0) ?? 0;
  if (character === "\t") return " ";
  switch (code) {
    case 0x1b:
      return "␛";
    case 0x03:
      return "␃";
    case 0x7f:
      return "␡";
    case 0x00:
      return "␀";
    case 0x0a:
      return "␊";
    case 0x0d:
      return "␍";
    default:
      return `␀`;
  }
}

/**
 * Build the paste-guard dialog preview: up to 8 lines × 120 characters, control characters as
 * pictures, the true line count and the hidden-line count. The final line break is not a content
 * line (the paste's trailing break is stripped before sending).
 */
export function pastePreview(text: string): PastePreview {
  const withoutFinalBreak = text.endsWith("\r\n")
    ? text.slice(0, -2)
    : text.endsWith("\n")
      ? text.slice(0, -1)
      : text;
  const rawLines = withoutFinalBreak.split(/\r\n|\r|\n/);
  const totalLines = rawLines.length;
  const shown = rawLines.slice(0, PREVIEW_MAX_LINES).map((raw, index) => {
    const pictures = Array.from(raw)
      .map((character) => (character.charCodeAt(0) < 0x20 ? controlPicture(character) : character))
      .join("");
    const cut = pictures.length > PREVIEW_MAX_CHARS;
    return {
      line: index + 1,
      text: cut ? pictures.slice(0, PREVIEW_MAX_CHARS) : pictures,
      cut,
    };
  });
  return {
    lines: shown,
    totalLines,
    hiddenLines: Math.max(0, totalLines - shown.length),
    cut: shown.some((line) => line.cut),
  };
}

/** The dialog's title: "Run these N pasted lines?" (or `1 pasted line`). */
export function pastePreviewTitle(preview: PastePreview): string {
  const count = preview.totalLines;
  return `Run these ${count} pasted line${count === 1 ? "" : "s"}?`;
}

/** The dialog's explanation, including the rule that each line break is an Enter. */
export function pastePreviewNote(_preview: PastePreview, bracketedPaste: boolean): string {
  if (bracketedPaste) {
    return "The program accepts bracketed paste: the last line break is sent as part of the paste.";
  }
  return "The program did not enable bracketed paste, so each line break is an Enter: the pasted text runs line by line. Send strips the final line break so the last line waits for you.";
}
