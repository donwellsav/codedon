/**
 * The document view-model (framework-free; research §4.9 "step 7 view-models").
 *
 * One entry per open tab. It owns the facts the UI renders and the state machine the save protocol
 * needs — never the text layout (CodeMirror does that) and never a product rule that belongs in Rust
 * (encoding, EOL, conflict decisions are the engine's).
 *
 * The states:
 *
 * ```text
 * loading ──opened──▶ loaded ──changed──▶ loaded(dirty)
 *    │                  │  ▲                  │
 *    └──error──▶ error  │  └────saved─────────┘
 *                       │
 *                       ├──external(clean)──▶ auto reload (caller)
 *                       └──external(dirty)──▶ conflict prompt → merge/reload/overwrite
 * ```
 *
 * **No auto-overwrite, no silent reload of a dirty buffer, no silent re-encode of a lossy buffer** —
 * the three rules of architecture §4.1 E1.2 are enforced here as state transitions: the only path
 * that writes without a prompt is `overwrite` chosen by the user or a save whose base still matches.
 */

import type { DocumentMeta } from "../api/generated/DocumentMeta";
import type { DocumentMergeResponse } from "../api/generated/DocumentMergeResponse";
import type { DocumentOpenResponse } from "../api/generated/DocumentOpenResponse";
import type { DocumentSaveResponse } from "../api/generated/DocumentSaveResponse";
import type { MergeRegion } from "../api/generated/MergeRegion";

/** Load state of one buffer. */
export type DocumentStatus = "loading" | "loaded" | "error";

/** The closed conflict kinds the save protocol reports (`details.kind`). */
export type ConflictKind = "external" | "base" | "deleted";

/** The user's choice in the conflict dialog. */
export type ConflictChoice = "merge" | "reload" | "overwrite" | "cancel";

/** The conflict dialog's data (the engine's `details`). */
export interface ConflictPrompt {
  kind: ConflictKind;
  diskDigest: string | null;
  servedDigest: string | null;
}

/** The merge panel's data, once the engine has computed regions. */
export interface MergeView {
  conflicted: boolean;
  conflictCount: number;
  coarse: boolean;
  regions: MergeRegion[];
  mergedText: string | null;
  elapsedMs: number;
}

/** What one open buffer knows. */
export interface DocumentState {
  tabId: string;
  workspace: string;
  path: string;
  status: DocumentStatus;
  /** The engine's buffer id (null until opened; gone after close). */
  documentId: string | null;
  meta: DocumentMeta | null;
  /** The RLE EOL map sent back on save (the engine adapts it to the edited text). */
  eolMap: string | null;
  /** The CM6 `lineSeparator` value for this file (null = CM6 default). */
  lineSeparator: string | null;
  /** The digest of the file bytes this buffer is based on. */
  baseDigest: string | null;
  /** The buffer revision the base came from. */
  revision: number;
  /** The decoded normalized text the editor currently holds (the save/merge payload). */
  text: string;
  /** The text as last saved/opened: `dirty` is `text !== savedText`, so undo back to saved is clean. */
  savedText: string;
  /** Increments on every open/reload; the editor reseeds its state when it changes. */
  seed: number;
  dirty: boolean;
  /** True when the watcher/event stream reported the disk differs from `baseDigest`. */
  externallyChanged: boolean;
  /** True while a save is in flight (the save button is disabled; no second save is queued). */
  saving: boolean;
  conflict: ConflictPrompt | null;
  merge: MergeView | null;
  /** T3 viewer: the windows loaded so far (concatenated, line-aligned). */
  windowText: string;
  /** T3 viewer: the byte offset the next window starts at. */
  nextByte: number;
  /** T3 viewer: true once the last window reached EOF. */
  windowEof: boolean;
  error: string | null;
}

/** A buffer that has not been opened yet. */
export function loadingDocument(tabId: string, workspace: string, path: string): DocumentState {
  return {
    tabId,
    workspace,
    path,
    status: "loading",
    documentId: null,
    meta: null,
    eolMap: null,
    lineSeparator: null,
    baseDigest: null,
    revision: 0,
    text: "",
    savedText: "",
    seed: 0,
    dirty: false,
    externallyChanged: false,
    saving: false,
    conflict: null,
    merge: null,
    windowText: "",
    nextByte: 0,
    windowEof: false,
    error: null,
  };
}

/** The buffer after `document_open` succeeded. */
export function openedDocument(
  previous: DocumentState,
  response: DocumentOpenResponse,
): DocumentState {
  return {
    ...previous,
    status: "loaded",
    documentId: response.document_id,
    meta: response.meta,
    eolMap: response.eol_map,
    lineSeparator: response.line_separator ?? null,
    baseDigest: response.entry.meta.digest ?? null,
    revision: response.revision,
    text: response.content,
    savedText: response.content,
    seed: previous.seed + 1,
    dirty: false,
    externallyChanged: false,
    saving: false,
    conflict: null,
    merge: null,
    error: null,
  };
}

/** The buffer after a failed open. */
export function failedDocument(previous: DocumentState, message: string): DocumentState {
  return { ...previous, status: "error", documentId: null, error: message, saving: false };
}

/** Append one streamed viewer window (T3) to the read-only buffer. */
export function windowedDocument(
  previous: DocumentState,
  window: { text: string; nextByte: number; eof: boolean },
): DocumentState {
  return {
    ...previous,
    windowText: previous.windowText + window.text,
    nextByte: window.nextByte,
    windowEof: window.eof,
  };
}

/** The editor reported a user edit (the text is tracked for the save/merge payloads). */
export function editedDocument(previous: DocumentState, text: string): DocumentState {
  if (previous.text === text) {
    return previous;
  }
  return { ...previous, text, dirty: text !== previous.savedText };
}

/** A save started. */
export function savingDocument(previous: DocumentState): DocumentState {
  return { ...previous, saving: true };
}

/** A save was accepted; the buffer is based on the bytes just written. */
export function savedDocument(
  previous: DocumentState,
  response: DocumentSaveResponse,
): DocumentState {
  return {
    ...previous,
    status: "loaded",
    meta: response.meta,
    eolMap: response.eol_map,
    baseDigest: response.entry.meta.digest ?? previous.baseDigest,
    revision: response.revision,
    text: previous.text,
    savedText: previous.text,
    dirty: false,
    externallyChanged: false,
    saving: false,
    conflict: null,
    error: null,
  };
}

/** The engine answered `file_conflict`; nothing was written. */
export function conflictedDocument(
  previous: DocumentState,
  kind: ConflictKind,
  details: { diskDigest: string | null; servedDigest: string | null },
): DocumentState {
  return {
    ...previous,
    saving: false,
    conflict: { kind, diskDigest: details.diskDigest, servedDigest: details.servedDigest },
  };
}

/** The user dismissed the conflict dialog (no write, no reload). */
export function dismissedConflict(previous: DocumentState): DocumentState {
  return { ...previous, conflict: null };
}

/** The event stream says the disk changed under us: a badge, not a reload. */
export function externalChangeSeen(previous: DocumentState): DocumentState {
  if (previous.externallyChanged) {
    return previous;
  }
  return { ...previous, externallyChanged: true };
}

/** The merge route returned; the panel shows the regions. */
export function mergedDocument(
  previous: DocumentState,
  response: DocumentMergeResponse,
): DocumentState {
  return {
    ...previous,
    saving: false,
    conflict: null,
    merge: {
      conflicted: response.conflicted,
      conflictCount: response.conflict_count,
      coarse: response.coarse,
      regions: response.regions,
      mergedText: response.merged_text ?? null,
      elapsedMs: response.elapsed_ms,
    },
  };
}

/** Close the merge panel. */
export function dismissedMerge(previous: DocumentState): DocumentState {
  return { ...previous, merge: null };
}

/** True when the buffer may be saved (a lossy or viewer-tier document may not). */
export function canSave(state: DocumentState): boolean {
  return state.status === "loaded" && state.meta !== null && state.meta.writable && !state.saving;
}

/** A one-line status note: encoding/EOL/tier/lossy/conflict, in the product's words. */
export function documentStatusNote(state: DocumentState): string {
  if (state.status === "loading") {
    return "opening…";
  }
  if (state.status === "error") {
    return state.error ?? "the file could not be opened";
  }
  const meta = state.meta;
  if (meta === null) {
    return "";
  }
  const parts: string[] = [];
  if (meta.lossy) {
    parts.push("invalid bytes: read-only");
  }
  if (meta.encoding !== "utf-8") {
    parts.push(meta.encoding);
  }
  if (meta.bom !== undefined) {
    parts.push("BOM");
  }
  if (meta.eol !== "lf") {
    parts.push(`${meta.eol} endings`);
  }
  if (meta.tier !== "t1") {
    parts.push(`${meta.tier}: large file, syntax features limited`);
  }
  if (state.externallyChanged && state.dirty) {
    parts.push("changed on disk");
  }
  if (state.dirty) {
    parts.push("modified");
  }
  return parts.join(" · ");
}

/** The dialog title for a conflict kind (used by the accessible dialog name). */
export function conflictTitle(kind: ConflictKind): string {
  switch (kind) {
    case "external":
      return "The file changed on disk";
    case "base":
      return "This buffer is out of date";
    case "deleted":
      return "The file was deleted on disk";
  }
}

/** What each conflict kind offers, in order. `overwrite` is never the default and is labelled. */
export function conflictActions(kind: ConflictKind): ConflictChoice[] {
  switch (kind) {
    case "external":
      return ["merge", "reload", "overwrite", "cancel"];
    case "base":
      return ["reload", "cancel"];
    case "deleted":
      return ["overwrite", "cancel"];
  }
}

/** A merge region's user-facing label ("Your change", "Their change", …). */
export function mergeRegionLabel(region: MergeRegion): string {
  switch (region.resolution) {
    case "ours":
      return "Your change";
    case "theirs":
      return "Their change";
    case "both":
      return "Same change";
    case "conflict":
      return region.coarse ? "Whole file (coarse)" : "Conflict";
    default:
      return "Unchanged";
  }
}

/**
 * Apply a merge: `keep` per region is the resolution the user chose. A conflict left unresolved
 * refuses the apply (the caller keeps the panel open).
 */
export function applyMergeChoices(
  merge: MergeView,
  keep: ReadonlyMap<number, "ours" | "theirs">,
): { ok: true; text: string } | { ok: false; unresolved: number } {
  const parts: string[] = [];
  let unresolved = 0;
  merge.regions.forEach((region, index) => {
    if (region.resolution === "conflict") {
      const choice = keep.get(index);
      if (choice === undefined) {
        unresolved += 1;
        return;
      }
      parts.push(choice === "ours" ? region.ours_text : region.theirs_text);
      return;
    }
    parts.push(region.merged_text ?? region.ours_text);
  });
  if (unresolved > 0) {
    return { ok: false, unresolved };
  }
  return { ok: true, text: parts.join("") };
}

/**
 * The digest of one `file.changed` event payload, when the event stream carries it.
 *
 * The event payload is `unknown` in TypeScript by design (step 6 kept it opaque; step 8 adds typed
 * payloads). This reads only the two fields the editor needs and refuses anything else — it is how
 * "the disk changed" becomes a badge without a whole-file comparison.
 */
export function fileChangeOf(payload: unknown): {
  workspace: string | null;
  path: string | null;
  digest: string | null;
} {
  if (typeof payload !== "object" || payload === null) {
    return { workspace: null, path: null, digest: null };
  }
  const record = payload as Record<string, unknown>;
  return {
    workspace: typeof record.workspace === "string" ? record.workspace : null,
    path: typeof record.path === "string" ? record.path : null,
    digest: typeof record.digest === "string" ? record.digest : null,
  };
}

/** True when a `file.changed` event is about the buffer and its digest differs from our base. */
export function eventInvalidatesBase(
  state: DocumentState,
  event: { workspace: string | null; path: string | null; digest: string | null },
): boolean {
  if (state.status !== "loaded") {
    return false;
  }
  if (event.workspace !== null && event.workspace !== state.workspace) {
    return false;
  }
  if (event.path === null || event.path !== state.path) {
    return false;
  }
  if (event.digest === null) {
    // A rescan carries no digest: the honest answer is "maybe", which is a badge.
    return true;
  }
  return event.digest !== state.baseDigest;
}
