/**
 * The step-8 view-model tests: path ranking, diagnostics staleness/clearing, index labels, and the
 * request-sequence guard (the view-model half of cancellation).
 */
import { describe, expect, it } from "vitest";

import {
  RequestTracker,
  applyDiagnosticsEvent,
  candidatesFromTree,
  diagnosticsSummary,
  indexStateFromEvent,
  indexStateLabel,
  languageGuess,
  rankPathCandidates,
  type DiagnosticsState,
  type PathCandidate,
} from "../indexLsp";

const CANDIDATES: PathCandidate[] = [
  { path: "src/lib.rs", lang: "rust" },
  { path: "src/handler.rs", lang: "rust" },
  { path: "web/app.ts", lang: "typescript" },
  { path: "README.md", lang: "markdown" },
  { path: "src/parser/tests.rs", lang: "rust" },
];

function diagnostic(severity: number, message: string) {
  return {
    range: {
      start: { line: 1, character: 0 },
      end: { line: 1, character: 3 },
    },
    severity,
    source: "rust-analyzer",
    message,
  };
}

describe("rankPathCandidates", () => {
  it("ranks an exact basename above a path substring", () => {
    const ranked = rankPathCandidates("README.md", CANDIDATES);
    expect(ranked[0]?.path).toBe("README.md");
  });

  it("prefers the basename prefix over a deeper path substring", () => {
    const ranked = rankPathCandidates("hand", CANDIDATES);
    expect(ranked.map((candidate) => candidate.path)).toEqual(["src/handler.rs"]);
  });

  it("supports gappy subsequence matching", () => {
    const ranked = rankPathCandidates("prsr", CANDIDATES);
    expect(ranked.map((candidate) => candidate.path)).toContain("src/parser/tests.rs");
  });

  it("is deterministic and drops non-matches", () => {
    const first = rankPathCandidates("zzz", CANDIDATES);
    expect(first).toEqual([]);
    expect(rankPathCandidates("rs", CANDIDATES)).toEqual(rankPathCandidates("rs", CANDIDATES));
    expect(rankPathCandidates("", CANDIDATES)[0]).toEqual({ path: "README.md", lang: "markdown" });
  });

  it("honours the limit", () => {
    expect(rankPathCandidates("", CANDIDATES, 2)).toHaveLength(2);
  });
});

describe("diagnostics", () => {
  it("stores a batch and summarizes errors/warnings", () => {
    const state: DiagnosticsState = applyDiagnosticsEvent(
      {},
      {
        path: "src/lib.rs",
        document_version: 2,
        diagnostics: [diagnostic(1, "unused variable"), diagnostic(2, "unused import")],
        truncated: false,
      },
    );
    expect(diagnosticsSummary(state)).toEqual({ errors: 1, warnings: 1, total: 2 });
    expect(diagnosticsSummary(state).total).toBe(2);
  });

  it("marks a batch computed for an older version stale and excludes it from the count", () => {
    const state = applyDiagnosticsEvent(
      {},
      {
        path: "src/lib.rs",
        document_version: 1,
        diagnostics: [diagnostic(1, "old")],
      },
      3,
    );
    expect(state["src/lib.rs"]?.stale).toBe(true);
    expect(diagnosticsSummary(state).total).toBe(0);
    expect(state["src/lib.rs"]?.diagnostics).toHaveLength(1);
  });

  it("clears a document on an empty diagnostic list", () => {
    const first = applyDiagnosticsEvent(
      {},
      {
        path: "src/lib.rs",
        document_version: 1,
        diagnostics: [diagnostic(1, "x")],
      },
    );
    const cleared = applyDiagnosticsEvent(first, {
      path: "src/lib.rs",
      document_version: 2,
      diagnostics: [],
    });
    expect(cleared["src/lib.rs"]).toBeUndefined();
    expect(diagnosticsSummary(cleared).total).toBe(0);
  });

  it("ignores malformed payloads and events without a path", () => {
    const state = applyDiagnosticsEvent({}, { diagnostics: [diagnostic(1, "x")] });
    expect(state).toEqual({});
    const malformed = applyDiagnosticsEvent(
      {},
      {
        path: "a.rs",
        diagnostics: [{ nope: true }, diagnostic(1, "kept")],
      },
    );
    expect(malformed["a.rs"]?.diagnostics).toHaveLength(1);
  });

  it("stale batches do not replace a newer already-applied batch", () => {
    const fresh = applyDiagnosticsEvent(
      {},
      {
        path: "a.rs",
        document_version: 2,
        diagnostics: [diagnostic(2, "fresh")],
      },
    );
    const stale = applyDiagnosticsEvent(
      fresh,
      { path: "a.rs", document_version: 1, diagnostics: [diagnostic(1, "old")] },
      2,
    );
    expect(stale["a.rs"]?.stale).toBe(true);
    expect(diagnosticsSummary(stale).total).toBe(0);
  });
});

describe("index state", () => {
  it("labels every lifecycle honestly", () => {
    expect(indexStateLabel(null)).toBe("Index: —");
    expect(
      indexStateLabel(
        indexStateFromEvent("index.progress", {
          state: "building",
          files_indexed: 1200,
          files_total: 2000,
        }),
      ),
    ).toBe("Indexing 1,200/2,000…");
    expect(indexStateLabel(indexStateFromEvent("index.ready", { state: "ready" }))).toBe(
      "Index ready",
    );
    expect(indexStateLabel(indexStateFromEvent("index.limit", { state: "limit" }))).toBe(
      "Index limit reached",
    );
    expect(indexStateFromEvent("file.changed", {})).toBeNull();
  });
});

describe("tree candidates and language guesses", () => {
  it("flattens files from the loaded tree", () => {
    const node = (path: string, kind: string, children: unknown[] = []) => ({
      id: `ws:${path}`,
      workspace: "ws",
      path,
      name: path.split("/").at(-1) ?? path,
      kind,
      ignored: false,
      sensitive: false,
      children,
      truncated: false,
    });
    const candidates = candidatesFromTree([
      node("src", "directory", [node("src/lib.rs", "file")]),
      node("README.md", "file"),
    ] as never);
    expect(candidates.map((candidate) => candidate.path).sort()).toEqual([
      "README.md",
      "src/lib.rs",
    ]);
    expect(languageGuess("src/lib.rs")).toBe("rust");
    expect(languageGuess("unknown.zzz")).toBe("text");
  });
});

describe("RequestTracker (completion/search coalescing)", () => {
  it("only the newest request is current", () => {
    const tracker = new RequestTracker();
    const first = tracker.begin();
    const second = tracker.begin();
    expect(tracker.isCurrent(first)).toBe(false);
    expect(tracker.isCurrent(second)).toBe(true);
    tracker.cancelAll();
    expect(tracker.isCurrent(second)).toBe(false);
  });
});
