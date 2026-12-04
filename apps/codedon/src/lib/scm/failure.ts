/**
 * The one place an engine/Tauri rejection is turned into text and a code for the SCM surfaces.
 *
 * `ShellError` reaches the webview as `{ok:false, code, message, retryable, details?}`; a bridge
 * fixture may reject with a plain `Error`. Both shapes are read here, once, so the panels never
 * re-derive them (and never invent a code).
 */

export function failureMessage(failure: unknown): string {
  if (typeof failure === "object" && failure !== null) {
    const candidate = failure as { message?: unknown };
    if (typeof candidate.message === "string") {
      return candidate.message;
    }
  }
  if (failure instanceof Error) {
    return failure.message;
  }
  return String(failure);
}

export function failureCode(failure: unknown): string {
  if (typeof failure === "object" && failure !== null) {
    const candidate = failure as { code?: unknown; error?: { code?: unknown } };
    if (typeof candidate.code === "string") {
      return candidate.code;
    }
    if (typeof candidate.error?.code === "string") {
      return candidate.error.code;
    }
  }
  return "unknown";
}
