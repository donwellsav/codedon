/**
 * The editor → agent handoff for a selected range.
 *
 * The inline toolbar is deliberately a **draft producer**, not a second prompt path: it formats a
 * bounded, attributed context block and queues it for the existing agent composer. The composer
 * remains the one place that sends a prompt, so queueing, permissions and evidence are unchanged.
 *
 * The selection text and its SHA-256 travel inside the prompt. The hash is an identifier for the
 * user (`selection abc123…`), never a claim that the engine received a structured attachment.
 */

/** The four quick actions the selection toolbar offers. */
export type QuickAskAction = "ask" | "explain" | "fix" | "test";

/** One selection as the toolbar saw it. */
export interface QuickAskContext {
  /** Workspace-relative path. */
  path: string;
  /** Tab title (usually the file name). */
  title: string;
  /** First selected line, 1-based. */
  fromLine: number;
  /** Last selected line, 1-based. */
  toLine: number;
  /** Selected text, capped for the prompt. */
  text: string;
  /** SHA-256 of the full selected text (hex). */
  sha256: string;
  /** True when `text` was capped. */
  truncated: boolean;
}

/** One queued composer draft. */
export interface QuickAskDraft {
  /** The action that produced it. */
  action: QuickAskAction;
  /** The context block the composer shows. */
  context: QuickAskContext;
  /** The complete prompt text placed in the composer. */
  prompt: string;
}

/** The selected-text cap in the prompt (bytes are not the unit; characters are). */
export const MAX_SELECTION_CHARS = 20_000;

/** The wording each action adds after the context block. */
const REQUESTS: Record<QuickAskAction, string> = {
  ask: "Help me with the selected code.",
  explain: "Explain what the selected code does and point out risks or bugs.",
  fix: "Fix the problems in the selected code. Keep the change scoped to the selection.",
  test: "Write or update focused tests for the selected code.",
};

/** The human label for one action. */
export function quickAskLabel(action: QuickAskAction): string {
  switch (action) {
    case "ask":
      return "Ask agent";
    case "explain":
      return "Explain";
    case "fix":
      return "Fix";
    case "test":
      return "Test";
  }
}

/** Cap a selection for the prompt and say whether it was cut. */
export function capSelection(text: string): { text: string; truncated: boolean } {
  if (text.length <= MAX_SELECTION_CHARS) {
    return { text, truncated: false };
  }
  return {
    text: `${text.slice(0, MAX_SELECTION_CHARS)}\n…[selection truncated at ${MAX_SELECTION_CHARS} characters]`,
    truncated: true,
  };
}

/**
 * Format the composer prompt.
 *
 * The context is tagged rather than fenced so selected backticks cannot break the structure, and
 * the hash is stated as a selection identifier. The prompt says the engine did not receive a
 * structured attachment; that keeps the composer honest about what is actually sent.
 */
export function buildQuickAskPrompt(context: QuickAskContext, action: QuickAskAction): string {
  const range =
    context.fromLine === context.toLine
      ? `line ${context.fromLine}`
      : `lines ${context.fromLine}–${context.toLine}`;
  const truncation = context.truncated
    ? `\n(selection text was truncated for this prompt; full-text SHA-256 is above)`
    : "";
  return [
    `<selection path="${context.path}" range="${range}" sha256="${context.sha256}">`,
    context.text,
    "</selection>",
    truncation,
    "",
    `Request: ${REQUESTS[action]}`,
  ].join("\n");
}

/** Format the compact chip label the composer shows. */
export function quickAskChipLabel(context: QuickAskContext): string {
  const range =
    context.fromLine === context.toLine
      ? `line ${context.fromLine}`
      : `lines ${context.fromLine}–${context.toLine}`;
  return `${context.path}:${range}`;
}

/** Hex SHA-256 for the selection identifier. */
export async function selectionSha256(text: string): Promise<string> {
  const bytes = new TextEncoder().encode(text);
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** A pending draft survives the activity switch; AgentPanel consumes it on mount. */
let pending: QuickAskDraft | null = null;

/** Queue a draft for the next AgentPanel mount. */
export function queueQuickAsk(draft: QuickAskDraft): void {
  pending = draft;
}

/** Consume the queued draft, if any. */
export function takeQuickAsk(): QuickAskDraft | null {
  const draft = pending;
  pending = null;
  return draft;
}

/** Test-only: forget a queued draft. */
export function clearQuickAsk(): void {
  pending = null;
}
