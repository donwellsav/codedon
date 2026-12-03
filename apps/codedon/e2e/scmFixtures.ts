/**
 * The SCM bridge fixtures (phase B8.1).
 *
 * Contract-shaped values for `/v1/git/*`. The bridge copies them into per-page mutable state and
 * applies the same decision rules the engine does (stage moves a hunk to the index row, unstage
 * moves it back, discard removes it, commit clears the index, checkout switches the branch), so the
 * Playwright spec exercises the real panel against a responsive fake instead of static snapshots.
 */

const DIGEST = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
const SESSION = "sess-0192f3c4a5b67c8d9e0fa1b2c3d4e5f7";
const WORKSPACE = "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6";

function line(kind: "context" | "added" | "removed", text: string, noNewline = false) {
  return { kind, text, no_newline: noNewline };
}

/** One hunk line in the contract's shape. */
interface FixtureHunkLine {
  kind: "context" | "added" | "removed";
  text: string;
  no_newline: boolean;
}

function hunk(
  id: string,
  header: string,
  oldStart: number,
  oldLines: number,
  newStart: number,
  newLines: number,
  lines: FixtureHunkLine[],
) {
  return {
    id,
    header,
    old_start: oldStart,
    old_lines: oldLines,
    new_start: newStart,
    new_lines: newLines,
    lines,
  };
}

const README_HUNK_ONE = hunk("a".repeat(40), "@@ -10,3 +10,4 @@ pub mod parser;", 10, 3, 10, 4, [
  line("context", "pub struct Record {"),
  line("removed", "    pub fields: HashMap<String, String>,"),
  line("added", "    pub fields: HashMap<String, String>,"),
  line("added", "    pub created: Option<String>,"),
  line("context", "}"),
]);

const README_HUNK_TWO = hunk("b".repeat(40), "@@ -20,2 +21,3 @@ impl Record {", 20, 2, 21, 3, [
  line("removed", "        let name = input.lines().next().to_string();"),
  line("added", "        let name = input.lines().next().to_string();"),
  line("added", "        let created = None;"),
  line("context", "        for line in input.lines().skip(1) {"),
]);

const SRC_HUNK = hunk("c".repeat(40), "@@ -1,2 +1,3 @@", 1, 2, 1, 3, [
  line("context", "pub fn a() {}"),
  line("added", "pub fn b() {}"),
]);

/** The initial `git_status` fixture. */
export const SCM_STATUS = {
  workspace: WORKSPACE,
  branch: "main",
  upstream: "origin/main",
  ahead: 2,
  behind: 1,
  clean: false,
  files: [
    { path: "src/lib.rs", status: "modified", staged: true },
    { path: "README.md", status: "modified", staged: false },
    { path: "images/logo.bin", status: "modified", staged: false },
    { path: "notes/new.txt", status: "untracked", staged: false },
  ],
  summary: { changed: 3, staged: 1, untracked: 1 },
  state_sha256: DIGEST,
  staged_sha256: DIGEST,
};

/** The initial `git_hunks` fixture (the review surface). */
export const SCM_HUNKS = {
  workspace: WORKSPACE,
  branch: "main",
  files: [
    {
      path: "README.md",
      status: "modified",
      staged: false,
      added: 3,
      removed: 3,
      binary: false,
      truncated: false,
      base_sha256: DIGEST,
      hunks: [README_HUNK_ONE, README_HUNK_TWO],
      agent_session: SESSION,
      agent_session_confidence: "likely",
      agent_session_source: "tool_call",
      agent_session_at: "2026-12-02T11:41:42.123Z",
    },
    {
      path: "src/lib.rs",
      status: "modified",
      staged: true,
      added: 1,
      removed: 0,
      binary: false,
      truncated: false,
      base_sha256: DIGEST,
      hunks: [SRC_HUNK],
    },
    {
      path: "images/logo.bin",
      status: "modified",
      staged: false,
      added: 0,
      removed: 0,
      binary: true,
      truncated: false,
      base_sha256: DIGEST,
      hunks: [],
    },
  ],
  total_hunks: 3,
  files_total: 3,
  files_truncated: false,
  hunks_truncated: false,
  limits: { files: 500, hunks: 2_000, patch_bytes: 524_288 },
  attribution: {
    source: "heuristic",
    rows: 1,
    note: "a path is linked to an agent session when the engine wrote it (confirmed) or when a reported write-tool location changed during that session's turn (likely); the agent runs as the user, so this is a hint, not proof",
  },
  generated_at: "2026-12-02T11:41:42.123Z",
};

/** The initial `git_branches` fixture. */
export const SCM_BRANCHES = {
  workspace: WORKSPACE,
  current: "main",
  locals: [
    { name: "feature/scm", ahead: 1, behind: 0, current: false },
    { name: "main", ahead: 2, behind: 1, current: true },
  ],
};

/** The initial `git_log` fixture. */
export const SCM_LOG = {
  workspace: WORKSPACE,
  commits: [
    {
      sha: "d".repeat(40),
      short: "ddddddd",
      author: "Codedon Test",
      date: "2026-12-02T11:41:42+00:00",
      subject: "start the SCM panel",
    },
    {
      sha: "e".repeat(40),
      short: "eeeeeee",
      author: "Codedon Test",
      date: "2026-12-01T09:12:00+00:00",
      subject: "initial",
    },
  ],
};

/** A `git_diff` fixture for one row: the unified patch and its parsed hunks. */
export function scmDiff(path: string, staged: boolean) {
  const file = SCM_HUNKS.files.find((row) => row.path === path && row.staged === staged);
  const hunks = file?.hunks ?? [];
  const patch = hunks
    .map((entry) => {
      const lines = entry.lines.map((row) => {
        const prefix = row.kind === "added" ? "+" : row.kind === "removed" ? "-" : " ";
        return `${prefix}${row.text}`;
      });
      return [`@@ ${entry.header.slice(3)}`, ...lines].join("\n");
    })
    .join("\n");
  return {
    workspace: WORKSPACE,
    path,
    staged,
    patch: `diff --git a/${path} b/${path}\n${patch}\n`,
    binary: file?.binary ?? false,
    truncated: file?.truncated ?? false,
    bytes: patch.length,
    base_sha256: DIGEST,
    hunks,
  };
}

/** The workspace id the fixtures answer for. */
export const SCM_WORKSPACE = WORKSPACE;

/** The `git_info` fixture: the SCM inspector's Info tab for the two changed files. */
export const SCM_INFO: Record<
  string,
  {
    workspace: string;
    path: string;
    status: string;
    language?: string;
    size: number;
    binary: boolean;
    encoding: string;
    staged: { changed: boolean; status: string; added: number; removed: number };
    unstaged: { changed: boolean; status: string; added: number; removed: number };
  }
> = {
  "README.md": {
    workspace: WORKSPACE,
    path: "README.md",
    status: "modified",
    language: "markdown",
    size: 512,
    binary: false,
    encoding: "utf8",
    staged: { changed: false, status: "unknown", added: 0, removed: 0 },
    unstaged: { changed: true, status: "modified", added: 3, removed: 3 },
  },
  "src/lib.rs": {
    workspace: WORKSPACE,
    path: "src/lib.rs",
    status: "modified",
    language: "rust",
    size: 42,
    binary: false,
    encoding: "utf8",
    staged: { changed: true, status: "modified", added: 1, removed: 0 },
    unstaged: { changed: false, status: "unknown", added: 0, removed: 0 },
  },
};

/** The tree-sitter outline fixtures (README.md's headings and src/lib.rs's functions). */
export const SCM_OUTLINE: Record<
  string,
  Array<{ name: string; kind: string; container?: string; line: number; level: number }>
> = {
  "README.md": [
    { name: "Getting started", kind: "heading", line: 1, level: 0 },
    { name: "Usage", kind: "heading", line: 8, level: 0 },
  ],
  "src/lib.rs": [
    { name: "a", kind: "function", line: 1, level: 0 },
    { name: "b", kind: "function", line: 2, level: 0 },
  ],
};

/** An LSP `documentSymbol` result for src/lib.rs (the editor's server-sourced outline). */
export const SCM_LSP_SYMBOLS = [
  {
    name: "a",
    kind: 12,
    range: { start: { line: 0, character: 0 }, end: { line: 0, character: 13 } },
    selectionRange: { start: { line: 0, character: 8 }, end: { line: 0, character: 8 } },
  },
  {
    name: "b",
    kind: 12,
    range: { start: { line: 1, character: 0 }, end: { line: 1, character: 13 } },
    selectionRange: { start: { line: 1, character: 8 }, end: { line: 1, character: 8 } },
  },
];
