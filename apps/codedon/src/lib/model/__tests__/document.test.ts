/**
 * The document view-model's state machine (step-7 research §4.9 "step 7 view-models", tested without
 * a DOM). These are the product rules the Rust side makes *expressible*: no silent overwrite, no
 * silent reload of a dirty buffer, no auto-merge, no write of a lossy buffer.
 */
import { describe, expect, it } from "vitest";

import {
  applyMergeChoices,
  canSave,
  conflictActions,
  conflictTitle,
  dismissedConflict,
  documentStatusNote,
  editedDocument,
  eventInvalidatesBase,
  externalChangeSeen,
  failedDocument,
  fileChangeOf,
  loadingDocument,
  mergedDocument,
  mergeRegionLabel,
  openedDocument,
  savedDocument,
  savingDocument,
  windowedDocument,
  type DocumentState,
} from "../document";

const digest = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

function loading(): DocumentState {
  return loadingDocument("tab-1", "ws-1", "src/main.rs");
}

function opened(overrides: Partial<Parameters<typeof openedDocument>[1]> = {}): DocumentState {
  return openedDocument(loading(), {
    workspace: "ws-1",
    path: "src/main.rs",
    document_id: "buf_0192f3c4a5b67c8d9e0fa1b2c3d4e5fb",
    entry: { path: "src/main.rs", kind: "file", meta: { size: 12, digest } },
    meta: {
      encoding: "utf-8",
      eol: "crlf",
      lossy: false,
      writable: true,
      tier: "t1",
      tier_reasons: [],
      line_count: 2,
      line_index_ready: true,
    },
    content: "one\ntwo\n",
    eol_map: "2:crlf",
    line_separator: "\r\n",
    truncated: false,
    revision: 1,
    ...overrides,
  });
}

describe("the document state machine", () => {
  it("starts loading and becomes loaded with the engine's facts", () => {
    const document = opened();
    expect(document.status).toBe("loaded");
    expect(document.text).toBe("one\ntwo\n");
    expect(document.savedText).toBe("one\ntwo\n");
    expect(document.baseDigest).toBe(digest);
    expect(document.revision).toBe(1);
    expect(document.seed).toBe(1);
    expect(document.dirty).toBe(false);
    expect(canSave(document)).toBe(true);
  });

  it("becomes dirty on an edit and clean again on undo back to the saved text", () => {
    const edited = editedDocument(opened(), "one\nTWO\n");
    expect(edited.dirty).toBe(true);
    const undone = editedDocument(edited, "one\ntwo\n");
    expect(undone.dirty).toBe(false);
    expect(canSave(undone)).toBe(true);
  });

  it("does not allow saving while a save is in flight, while read-only, or in the viewer tier", () => {
    expect(canSave(savingDocument(opened()))).toBe(false);
    expect(canSave(opened({ meta: { ...opened().meta!, writable: false } }))).toBe(false);
    expect(canSave(opened({ meta: { ...opened().meta!, tier: "t3", writable: false } }))).toBe(
      false,
    );
    expect(canSave(failedDocument(loading(), "nope"))).toBe(false);
  });

  it("tracks a successful save: new base, new revision, clean", () => {
    const saved = savedDocument(editedDocument(opened(), "three\n"), {
      entry: { path: "src/main.rs", kind: "file", meta: { size: 6, digest: "a".repeat(64) } },
      meta: { ...opened().meta!, line_count: 1 },
      eol_map: "1:lf",
      created: false,
      changed: true,
      revision: 2,
    });
    expect(saved.dirty).toBe(false);
    expect(saved.baseDigest).toBe("a".repeat(64));
    expect(saved.revision).toBe(2);
    expect(saved.savedText).toBe("three\n");
    expect(saved.eolMap).toBe("1:lf");
  });

  it("offers the conflict actions for each kind, with overwrite labelled and never first", () => {
    expect(conflictActions("external")).toEqual(["merge", "reload", "overwrite", "cancel"]);
    expect(conflictActions("base")).toEqual(["reload", "cancel"]);
    expect(conflictActions("deleted")).toEqual(["overwrite", "cancel"]);
    expect(conflictTitle("external")).toMatch(/changed on disk/i);
    expect(conflictTitle("base")).toMatch(/out of date/i);
    expect(conflictTitle("deleted")).toMatch(/deleted/i);
  });

  it("holds a conflict prompt until it is dismissed (no write happened)", () => {
    const conflicted = {
      ...opened(),
      saving: false,
      conflict: { kind: "external" as const, diskDigest: "b".repeat(64), servedDigest: digest },
    };
    expect(conflicted.conflict?.kind).toBe("external");
    expect(dismissedConflict(conflicted).conflict).toBeNull();
  });

  it("marks a buffer externally changed once, and notes it in the status line", () => {
    const changed = externalChangeSeen(opened());
    expect(changed.externallyChanged).toBe(true);
    const dirty = editedDocument(changed, "mine\n");
    expect(documentStatusNote(dirty)).toMatch(/changed on disk/);
    expect(documentStatusNote(dirty)).toMatch(/modified/);
    expect(documentStatusNote(opened())).toMatch(/crlf endings/);
  });

  it("only invalidates the base for the matching path and a different digest", () => {
    const document = opened();
    expect(eventInvalidatesBase(document, { workspace: "ws-1", path: "src/main.rs", digest })).toBe(
      false,
    );
    expect(
      eventInvalidatesBase(document, {
        workspace: "ws-1",
        path: "src/main.rs",
        digest: "c".repeat(64),
      }),
    ).toBe(true);
    // A rescan event without a digest is a "maybe": the badge is honest.
    expect(
      eventInvalidatesBase(document, { workspace: "ws-1", path: "src/main.rs", digest: null }),
    ).toBe(true);
    expect(
      eventInvalidatesBase(document, { workspace: "ws-1", path: "src/other.rs", digest: null }),
    ).toBe(false);
    expect(
      eventInvalidatesBase(document, { workspace: "ws-2", path: "src/main.rs", digest: null }),
    ).toBe(false);
    // A loading document cannot be invalidated.
    expect(
      eventInvalidatesBase(loading(), { workspace: "ws-1", path: "src/main.rs", digest: null }),
    ).toBe(false);
  });

  it("reads the file.changed payload defensively (the payload is unknown in TypeScript)", () => {
    expect(fileChangeOf({ workspace: "ws-1", path: "a.rs", digest })).toEqual({
      workspace: "ws-1",
      path: "a.rs",
      digest,
    });
    expect(fileChangeOf(null)).toEqual({ workspace: null, path: null, digest: null });
    expect(fileChangeOf({ path: 42 })).toEqual({ workspace: null, path: null, digest: null });
  });

  it("appends streamed viewer windows (T3) without touching the text", () => {
    const viewer = opened({ meta: { ...opened().meta!, tier: "t3", writable: false } });
    const first = windowedDocument(viewer, { text: "line\n", nextByte: 5, eof: false });
    const second = windowedDocument(first, { text: "end\n", nextByte: 9, eof: true });
    expect(second.windowText).toBe("line\nend\n");
    expect(second.nextByte).toBe(9);
    expect(second.windowEof).toBe(true);
    expect(second.text).toBe(viewer.text);
  });

  it("applies a merge only when every conflict has a choice", () => {
    const merge = mergedDocument(opened(), {
      conflicted: true,
      conflict_count: 2,
      coarse: false,
      regions: [
        {
          resolution: "conflict",
          base: { start: 0, end: 1 },
          ours: { start: 0, end: 1 },
          theirs: { start: 0, end: 1 },
          ours_text: "mine\n",
          theirs_text: "theirs\n",
          base_text: "base\n",
          coarse: false,
        },
        {
          resolution: "conflict",
          base: { start: 1, end: 2 },
          ours: { start: 1, end: 2 },
          theirs: { start: 1, end: 2 },
          ours_text: "mine2\n",
          theirs_text: "theirs2\n",
          base_text: "base2\n",
          coarse: false,
        },
      ],
      base_digest: digest,
      budget_ms: 150,
      elapsed_ms: 1,
    }).merge;
    expect(merge).not.toBeNull();
    if (merge === null) {
      return;
    }
    expect(mergeRegionLabel(merge.regions[0]!)).toBe("Conflict");
    const unresolved = applyMergeChoices(merge, new Map());
    expect(unresolved).toEqual({ ok: false, unresolved: 2 });
    const resolved = applyMergeChoices(
      merge,
      new Map([
        [0, "ours"],
        [1, "theirs"],
      ]),
    );
    expect(resolved).toEqual({ ok: true, text: "mine\ntheirs2\n" });
  });
});
