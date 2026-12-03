import { describe, expect, it } from "vitest";

import {
  DEFAULT_FIELDS,
  canApply,
  computePreview,
  countsOf,
  expandTemplate,
  formatDateMs,
  renameBatchRequest,
  rowStatus,
  splitExtension,
  titleCase,
  validateName,
  type RenameItem,
} from "../bulkRename";
import {
  basename,
  createFileRequest,
  deleteConfirmationValid,
  deleteRequest,
  explorerActions,
  joinPath,
  languageChip,
  mkdirRequest,
  parentOf,
  quickNameHint,
  renameRequest,
  splitPath,
} from "../explorer";
import {
  DEFAULT_SEARCH_FIELDS,
  MAX_CONTEXT_LINES,
  contentRequest,
  contentRows,
  p95,
  pathQuery,
  replaceRequest,
  replaceSummary,
  resultCountLine,
  searchSummary,
  symbolQuery,
} from "../search";
import {
  activateSecondary,
  afterTabClose,
  closeSplit,
  fromRecord,
  noSplit,
  restoreSplit,
  splitEditor,
  toRecord,
  type SplitState,
} from "../splits";

const items: RenameItem[] = [
  { name: "a.md", isDir: false, modifiedMs: Date.UTC(2026, 1, 3) },
  { name: "b.md", isDir: false, modifiedMs: 0 },
  { name: "notes", isDir: true, modifiedMs: 0 },
];

describe("bulk rename (rustyfiles port)", () => {
  it("splits extensions and title-cases words", () => {
    expect(splitExtension("a.tar.gz", false)).toEqual(["a.tar", ".gz"]);
    expect(splitExtension(".gitignore", false)).toEqual([".gitignore", ""]);
    expect(splitExtension("folder", true)).toEqual(["folder", ""]);
    expect(titleCase("hello WORLD-again")).toBe("Hello World-Again");
  });

  it("formats the UTC date token", () => {
    expect(formatDateMs(Date.UTC(2026, 1, 3))).toBe("2026-02-03");
    expect(formatDateMs(0)).toBe("");
    expect(
      expandTemplate("{name}-{n:03}-{unknown}", (token) =>
        token === "name" ? "x" : token === "n:03" ? "007" : null,
      ),
    ).toBe("x-007-{unknown}");
  });

  it("computes find & replace with a literal (no $ expansion) and regex modes", () => {
    const literal = computePreview([{ name: "a.md", isDir: false, modifiedMs: 0 }], {
      fields: { ...DEFAULT_FIELDS, find: "a", replace: "$1" },
      existing: [],
    });
    expect(literal[0]?.newName).toBe("$1.md");
    const regex = computePreview([{ name: "a.md", isDir: false, modifiedMs: 0 }], {
      fields: { ...DEFAULT_FIELDS, find: "(a)", replace: "$1$1", regex: true },
      existing: [],
    });
    expect(regex[0]?.newName).toBe("aa.md");
    const bad = computePreview(items, {
      fields: { ...DEFAULT_FIELDS, find: "(", regex: true },
      existing: [],
    });
    expect(bad[0]?.error?.key).toBe("bad_regex");
  });

  it("computes the pattern, case and prefix/suffix modes", () => {
    const pattern = computePreview(items.slice(0, 2), {
      fields: { ...DEFAULT_FIELDS, tab: "pattern", pattern: "f{n:02}.{ext}", includeExt: true },
      existing: [],
    });
    expect(pattern[0]?.newName).toBe("f01.md");
    expect(pattern[1]?.newName).toBe("f02.md");
    const cased = computePreview([{ name: "my FILE.md", isDir: false, modifiedMs: 0 }], {
      fields: { ...DEFAULT_FIELDS, tab: "case", caseKind: "upper" },
      existing: [],
    });
    expect(cased[0]?.newName).toBe("MY FILE.md");
    const prefix = computePreview([{ name: "x.md", isDir: false, modifiedMs: 0 }], {
      fields: { ...DEFAULT_FIELDS, tab: "prefix_suffix", prefix: "2026-", suffix: "-final" },
      existing: [],
    });
    expect(prefix[0]?.newName).toBe("2026-x-final.md");
  });

  it("refuses invalid names, duplicates and sibling collisions", () => {
    expect(validateName("ok.md")).toBeNull();
    expect(validateName("")?.key).toBe("empty");
    expect(validateName("a/b")?.key).toBe("invalid_chars");
    expect(validateName("CON.txt")?.key).toBe("reserved");
    expect(validateName("a.")?.key).toBe("trailing_dot_space");
    const duplicates = computePreview(
      [
        { name: "a.md", isDir: false, modifiedMs: 0 },
        { name: "b.md", isDir: false, modifiedMs: 0 },
      ],
      { fields: { ...DEFAULT_FIELDS, find: "a|b", replace: "same", regex: true }, existing: [] },
    );
    expect(duplicates.map((row) => row.error?.key)).toEqual(["duplicate", "duplicate"]);
    const collision = computePreview([{ name: "a.md", isDir: false, modifiedMs: 0 }], {
      fields: { ...DEFAULT_FIELDS, find: "a", replace: "taken" },
      existing: ["taken.md"],
    });
    expect(collision[0]?.error?.key).toBe("exists");
  });

  it("keeps unchanged rows and gates Apply on zero errors", () => {
    const rows = computePreview(items, {
      fields: { ...DEFAULT_FIELDS, find: "zzz" },
      existing: [],
    });
    expect(rows.every((row) => row.changed === false)).toBe(true);
    expect(countsOf(rows)).toMatchObject({ total: 3, renamable: 0, errors: 0, changed: 0 });
    expect(canApply(rows)).toBe(false);

    const blocked = computePreview([{ name: "a.md", isDir: false, modifiedMs: 0 }], {
      fields: { ...DEFAULT_FIELDS, find: "a", replace: "bad?" },
      existing: [],
    });
    expect(canApply(blocked)).toBe(false);
    expect(rowStatus(blocked[0]!)).toBe("blocked");

    const ok = computePreview(items, {
      fields: { ...DEFAULT_FIELDS, find: "a", replace: "z" },
      existing: [],
    });
    expect(canApply(ok)).toBe(true);
    expect(rowStatus(ok[0]!)).toBe("rename");
    expect(rowStatus(ok[1]!)).toBe("unchanged");
  });

  it("emits the exact apply body with confirm true only for a write", () => {
    const rows = computePreview([{ name: "a.md", isDir: false, modifiedMs: 0 }], {
      fields: { ...DEFAULT_FIELDS, find: "a", replace: "z" },
      existing: [],
    });
    expect(renameBatchRequest("ws-1", "docs", rows, true)).toMatchObject({
      workspace: "ws-1",
      dir: "docs",
      items: [{ from: "a.md", to: "z.md" }],
      dry_run: true,
      confirm: false,
    });
    expect(renameBatchRequest("ws-1", "docs", rows, false).confirm).toBe(true);
  });
});

describe("explorer model", () => {
  it("offers the right verbs per target kind", () => {
    const file = explorerActions({ workspace: "ws", path: "a.md", name: "a.md", kind: "file" });
    expect(file.map((action) => action.id)).toEqual([
      "rename",
      "delete",
      "replace_in_file",
      "copy_path",
      "reveal",
    ]);
    const folder = explorerActions({
      workspace: "ws",
      path: "docs",
      name: "docs",
      kind: "directory",
    });
    expect(folder.map((action) => action.id)).toEqual([
      "new_file",
      "new_folder",
      "rename",
      "delete",
      "bulk_rename",
      "copy_path",
      "reveal",
    ]);
    const root = explorerActions({ workspace: "ws", path: "", name: "ws", kind: "root" });
    expect(root.map((action) => action.id)).not.toContain("delete");
    expect(root.map((action) => action.id)).toContain("new_folder");
  });

  it("derives paths and request bodies", () => {
    expect(splitPath("a/b/c.md")).toEqual(["a", "b", "c.md"]);
    expect(basename("a/b/c.md")).toBe("c.md");
    expect(parentOf("a/b/c.md")).toBe("a/b");
    expect(joinPath("", "x")).toBe("x");
    expect(joinPath("a", "x")).toBe("a/x");
    expect(mkdirRequest("ws", "a", "b")).toEqual({ workspace: "ws", path: "a/b", parents: true });
    expect(createFileRequest("ws", "a", "b.md")).toMatchObject({ path: "a/b.md", create: true });
    expect(renameRequest("ws", "a/b.md", "c.md")).toMatchObject({ from: "a/b.md", to: "a/c.md" });
    expect(deleteRequest("ws", "a", true, false)).toEqual({
      workspace: "ws",
      path: "a",
      recursive: false,
    });
    expect(deleteRequest("ws", "a", true, true).recursive).toBe(true);
  });

  it("labels languages and hints names", () => {
    expect(languageChip("src/main.rs")).toBe("rust");
    expect(languageChip("LICENSE")).toBe("text");
    expect(quickNameHint("ok")).toBeNull();
    expect(quickNameHint("")).not.toBeNull();
    expect(quickNameHint("a:b")).not.toBeNull();
    expect(deleteConfirmationValid(true, true, false)).toBe(false);
    expect(deleteConfirmationValid(true, true, true)).toBe(true);
    expect(deleteConfirmationValid(false, false, false)).toBe(true);
  });
});

describe("search model", () => {
  it("builds the three request shapes", () => {
    expect(
      contentRequest("ws", {
        mode: "content",
        query: "parse",
        include: "src/**/*.rs",
        exclude: "target/**",
        contentMode: "phrase",
        caseSensitive: true,
        regex: false,
        contextLines: 2,
        lang: "rust",
      }),
    ).toEqual({
      workspace: "ws",
      query: "parse",
      mode: "phrase",
      path_glob: "src/**/*.rs",
      exclude_glob: "target/**",
      context_lines: 2,
      case_sensitive: true,
      langs: ["rust"],
      limit_files: 50,
    });
    expect(
      symbolQuery("ws", {
        mode: "symbols",
        query: "x",
        include: "",
        exclude: "",
        contentMode: "all",
        caseSensitive: false,
        regex: false,
        contextLines: 0,
        lang: "",
      }),
    ).toEqual({ workspace: "ws", q: "x", limit: 100 });
    expect(
      pathQuery("ws", {
        mode: "paths",
        query: "x",
        include: "",
        exclude: "target/**",
        contentMode: "all",
        caseSensitive: false,
        regex: false,
        contextLines: 0,
        lang: "",
      }),
    ).toEqual({ workspace: "ws", q: "x", exclude_glob: "target/**", limit: 200 });
  });

  it("marks a content query as a bounded regex scan, never FTS semantics", () => {
    const request = contentRequest("ws", {
      ...DEFAULT_SEARCH_FIELDS,
      query: "fn\\s+\\w+",
      regex: true,
      contentMode: "phrase",
      contextLines: 9,
    });
    expect(request.regex).toBe(true);
    // The phrase/any/all mode does not apply to a regex; the request never sends one.
    expect(request.mode).toBeUndefined();
    // And the engine clamps context lines; the client clamps too.
    expect(request.context_lines).toBe(MAX_CONTEXT_LINES);
    expect(
      searchSummary(
        "content",
        { files: 1, matches: 2, truncated: false, durationMs: 4 },
        { regex: true },
      ),
    ).toContain("bounded regex scan");
    expect(searchSummary("content", null, { regex: true })).toContain("bounded scan");
  });

  it("flattens rows and summarises honestly", () => {
    const rows = contentRows([
      {
        path: "src/lib.rs",
        lang: "rust",
        matches: 2,
        snippets: [
          {
            line: 7,
            column_utf16: 11,
            preview: "pub fn parse()",
            context_before: ["use crate::parser;"],
            context_after: ["}", "// trailing"],
          },
        ],
      },
    ]);
    expect(rows[0]).toMatchObject({ path: "src/lib.rs", matches: 2 });
    expect(rows[0]?.snippets[0]).toMatchObject({
      line: 7,
      columnUtf16: 11,
      contextBefore: ["use crate::parser;"],
      contextAfter: ["}", "// trailing"],
    });
    expect(
      searchSummary("content", { files: 2, matches: 3, truncated: false, durationMs: 12 }),
    ).toBe("2 file(s) · 3 match(es) · 12 ms");
    expect(
      searchSummary("content", { files: 1, matches: 1, truncated: true, durationMs: 50 }),
    ).toContain("capped");
    expect(searchSummary("symbols", null)).toContain("definitions");
    expect(resultCountLine(1, 1)).toBe("1 match in 1 file");
    expect(resultCountLine(2, 3)).toBe("3 matches in 2 files");
  });

  it("builds replace requests and reports the plan", () => {
    const preview = replaceRequest(
      "ws",
      { find: "a", replace: "b", caseSensitive: false, regex: false, include: "" },
      false,
    );
    expect(preview.dry_run).toBe(true);
    expect(preview.include).toBeUndefined();
    expect(
      replaceRequest(
        "ws",
        { find: "a", replace: "b", caseSensitive: true, regex: true, include: "*.rs" },
        true,
      ),
    ).toMatchObject({ dry_run: false, regex: true, include: "*.rs", case_sensitive: true });
    expect(replaceSummary(null)).toContain("Preview");
    expect(
      replaceSummary({ total_matches: 3, files_changed: 2, dry_run: true, truncated: false }),
    ).toBe("3 match(es) in 2 file(s) would change.");
  });

  it("measures p95 with the nearest-rank rule", () => {
    expect(p95([])).toBe(0);
    expect(p95([5])).toBe(5);
    expect(p95([1, 2, 3, 4, 5, 6, 7, 8, 9, 10])).toBe(10);
    expect(p95([10, 1, 2, 3, 4, 5, 6, 7, 8, 9, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20])).toBe(19);
  });

  it("ranks a 5,000-candidate quick-open page inside the view-model p95 budget", async () => {
    // The measured B8.4 budget is the *view-model* half (flatten + rank); the engine route's own
    // latency is the index crate's suite. 200 ranked pages of 5,000 candidates, nearest-rank p95.
    const { rankPathCandidates } = await import("../indexLsp");
    const candidates = Array.from({ length: 5_000 }, (_, index) => ({
      path: `src/module${index}/file${index}.rs`,
      lang: "rust",
    }));
    const samples: number[] = [];
    for (let iteration = 0; iteration < 200; iteration += 1) {
      const started = performance.now();
      rankPathCandidates(iteration % 2 === 0 ? "file" : "module", candidates, 50);
      samples.push(performance.now() - started);
    }
    const measured = p95(samples);
    // The measured value is recorded in docs/scaffold-b8.3-b8.6-evidence.md; it is printed so a
    // future run can compare the number, not just the pass/fail.
    console.info(
      `[b8.4] quick-open view-model p95 over ${samples.length} pages: ${measured.toFixed(2)} ms`,
    );
    // Recorded in docs/scaffold-b8.3-b8.6-evidence.md (a slow CI box may raise the absolute number,
    // but a ranked page over 50 ms is a regression the budget refuses).
    expect(measured).toBeLessThan(50);
  });
});

describe("editor split model", () => {
  const tabs = ["ws:a.rs", "ws:b.rs", "ws:c.rs"];

  it("splits on the active tab and keeps the secondary tab across a second direction", () => {
    const right = splitEditor(noSplit, "right", "ws:b.rs", tabs);
    expect(right).toEqual({ direction: "right", secondaryActiveId: "ws:b.rs" });
    const down = splitEditor(right, "down", "ws:a.rs", tabs);
    expect(down).toEqual({ direction: "down", secondaryActiveId: "ws:b.rs" });
    expect(splitEditor(noSplit, "right", null, tabs).secondaryActiveId).toBe("ws:c.rs");
  });

  it("activates, closes and repairs the secondary pane", () => {
    const right = splitEditor(noSplit, "right", "ws:b.rs", tabs);
    expect(activateSecondary(right, "ws:a.rs", tabs).secondaryActiveId).toBe("ws:a.rs");
    expect(activateSecondary(right, "nope", tabs)).toBe(right);
    expect(closeSplit(right)).toEqual(noSplit);
    expect(afterTabClose(right, "ws:b.rs", ["ws:a.rs", "ws:c.rs"]).secondaryActiveId).toBe(
      "ws:c.rs",
    );
    expect(afterTabClose(right, "ws:a.rs", tabs)).toBe(right);
    expect(afterTabClose(right, "ws:b.rs", [])).toEqual(noSplit);
  });

  it("round-trips the versioned record and refuses malformed ones", () => {
    const state: SplitState = { direction: "down", secondaryActiveId: "ws:b.rs" };
    const record = toRecord(state, (id) => (id === "ws:b.rs" ? "b.rs" : null));
    expect(record).toEqual({ version: 1, direction: "down", secondaryPath: "b.rs" });
    const raw = JSON.stringify(record);
    expect(fromRecord(raw)).toEqual(record);
    expect(fromRecord("{")).toBeNull();
    expect(
      fromRecord(JSON.stringify({ version: 99, direction: "right", secondaryPath: null })),
    ).toBeNull();
    expect(
      fromRecord(JSON.stringify({ version: 1, direction: "diagonal", secondaryPath: null })),
    ).toBeNull();
    const restored = restoreSplit(record, new Map([["b.rs", "ws:b.rs"]]));
    expect(restored).toEqual({ direction: "down", secondaryActiveId: "ws:b.rs" });
    expect(restoreSplit(record, new Map())).toEqual(noSplit);
  });
});
