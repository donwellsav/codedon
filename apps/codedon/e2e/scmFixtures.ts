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

/** The initial `git_branches` fixture (local and remote-tracking rows with drift). */
export const SCM_BRANCHES = {
  workspace: WORKSPACE,
  current: "main",
  locals: [
    {
      name: "feature/scm",
      upstream: "origin/feature",
      ahead: 1,
      behind: 0,
      current: false,
    },
    { name: "main", upstream: "origin/main", ahead: 2, behind: 1, current: true },
  ],
  remotes: [
    { name: "origin/feature", remote: "origin", branch: "feature", ahead: 1, behind: 0 },
    { name: "origin/main", remote: "origin", branch: "main", ahead: 2, behind: 1 },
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

// ── history, blame and the remote verbs (gap phase git-history, schema revision 29) ──────────

const COMMIT_HEAD = "a".repeat(40);
const COMMIT_MERGE = "c".repeat(40);
const COMMIT_OLD = "d".repeat(40);

/** The `git_history` fixture: a merge, a side commit and the root, with the engine's lanes. */
export const SCM_HISTORY = {
  workspace: WORKSPACE,
  branch: "main",
  commits: [
    {
      sha: COMMIT_HEAD,
      short: "aaaaaaa",
      parents: [COMMIT_MERGE, "b".repeat(40)],
      refs: ["HEAD -> main", "origin/main"],
      author: "Codedon Test",
      author_email: "test@example.invalid",
      author_time: "2026-12-02T11:41:42.000Z",
      subject: "merge the scm panel",
      lane: 0,
    },
    {
      sha: COMMIT_MERGE,
      short: "ccccccc",
      parents: [COMMIT_OLD],
      refs: [],
      author: "Codedon Test",
      author_email: "test@example.invalid",
      author_time: "2026-12-01T11:41:42.000Z",
      subject: "start the SCM panel",
      lane: 1,
    },
    {
      sha: COMMIT_OLD,
      short: "ddddddd",
      parents: [],
      refs: ["tag: v0.1"],
      author: "Someone Else",
      author_email: "else@example.invalid",
      author_time: "2026-11-30T11:41:42.000Z",
      subject: "initial",
      lane: 0,
    },
  ],
  edges: [{ from: 0, to: 1 }, { from: 0 }, { from: 1, to: 2 }],
  lanes: 2,
  truncated: false,
};

/** The `git_commit_detail` fixtures, keyed by full sha. */
export const SCM_COMMIT_DETAILS: Record<string, unknown> = {
  [COMMIT_HEAD]: {
    workspace: WORKSPACE,
    sha: COMMIT_HEAD,
    short: "aaaaaaa",
    parents: [COMMIT_MERGE, "b".repeat(40)],
    refs: ["HEAD -> main", "origin/main"],
    author: "Codedon Test",
    author_email: "test@example.invalid",
    author_time: "2026-12-02T11:41:42.000Z",
    subject: "merge the scm panel",
    body: "The panel now shows the history graph.",
    files: [
      {
        path: "README.md",
        status: "modified",
        added: 3,
        removed: 3,
        binary: false,
      },
      {
        path: "src/lib.rs",
        old_path: "src/old.rs",
        status: "renamed",
        binary: true,
      },
    ],
    files_truncated: false,
    files_skipped: 0,
  },
  [COMMIT_MERGE]: {
    workspace: WORKSPACE,
    sha: COMMIT_MERGE,
    short: "ccccccc",
    parents: [COMMIT_OLD],
    refs: [],
    author: "Codedon Test",
    author_email: "test@example.invalid",
    author_time: "2026-12-01T11:41:42.000Z",
    subject: "start the SCM panel",
    body: "",
    files: [{ path: "src/lib.rs", status: "added", added: 1, removed: 0, binary: false }],
    files_truncated: false,
    files_skipped: 0,
  },
  [COMMIT_OLD]: {
    workspace: WORKSPACE,
    sha: COMMIT_OLD,
    short: "ddddddd",
    parents: [],
    refs: ["tag: v0.1"],
    author: "Someone Else",
    author_email: "else@example.invalid",
    author_time: "2026-11-30T11:41:42.000Z",
    subject: "initial",
    body: "",
    files: [{ path: "README.md", status: "added", added: 80, removed: 0, binary: false }],
    files_truncated: false,
    files_skipped: 0,
  },
};

/** The `git_show` fixtures, keyed by `sha:path`. */
export const SCM_SHOWS: Record<string, unknown> = {
  [`${COMMIT_HEAD}:README.md`]: {
    workspace: WORKSPACE,
    sha: COMMIT_HEAD,
    path: "README.md",
    text: "# Codedon\n\nThe SCM panel is here.\n",
    truncated: false,
    binary: false,
  },
  [`${COMMIT_HEAD}:src/lib.rs`]: {
    workspace: WORKSPACE,
    sha: COMMIT_HEAD,
    path: "src/lib.rs",
    text: "",
    truncated: false,
    binary: true,
  },
};

/** The `git_blame` fixtures, keyed by path. */
export const SCM_BLAME: Record<string, unknown> = {
  "README.md": {
    workspace: WORKSPACE,
    path: "README.md",
    lines: [
      {
        line: 1,
        commit: COMMIT_HEAD,
        short: "aaaaaaa",
        author: "Codedon Test",
        author_time: "2026-12-02T11:41:42.000Z",
        summary: "merge the scm panel",
        boundary: false,
      },
      {
        line: 2,
        commit: COMMIT_OLD,
        short: "ddddddd",
        author: "Someone Else",
        author_time: "2026-11-30T11:41:42.000Z",
        summary: "initial",
        boundary: true,
      },
    ],
    total_lines: 2,
    truncated: false,
    binary: false,
  },
};

/** The `git_remotes` fixture: one origin with an upstream on main. */
export const SCM_REMOTES = {
  workspace: WORKSPACE,
  current: "main",
  remotes: [
    {
      name: "origin",
      url: "https://example.test/org/repo.git",
      upstream: "origin/main",
      ahead: 2,
      behind: 0,
      tracking: ["origin/main", "origin/feature"],
    },
  ],
};

/** The `git_remotes` fixture for a branch with no upstream (pull/push must explain the refusal). */
export const SCM_REMOTES_NO_UPSTREAM = {
  workspace: WORKSPACE,
  current: "main",
  remotes: [
    {
      name: "origin",
      url: "https://example.test/org/repo.git",
      ahead: 0,
      behind: 0,
      tracking: [],
    },
  ],
};

/** One network verb's successful `GitRemoteResponse`. */
function scmRemoteResult(operation: "fetch" | "pull" | "push") {
  return {
    workspace: WORKSPACE,
    operation,
    remote: "origin",
    ...(operation === "fetch" ? {} : { branch: "main" }),
    ahead: operation === "push" ? 2 : 0,
    behind: 0,
    up_to_date: false,
    updated: true,
    steps:
      operation === "push"
        ? [
            { stage: "push", line: "To https://example.test/org/repo.git" },
            { stage: "push", line: "   ddddddd..aaaaaaa  main -> main" },
          ]
        : [{ stage: "fetch", line: "From https://example.test/org/repo.git" }],
    steps_truncated: false,
    duration_ms: 42,
  };
}
/** The three verbs' fixtures, precomputed so the in-page bridge gets plain data. */
export const SCM_REMOTE_RESULTS = {
  fetch: scmRemoteResult("fetch"),
  pull: scmRemoteResult("pull"),
  push: scmRemoteResult("push"),
};

// ── tags, worktrees and submodules (gap phase tags/worktrees/submodules) ────────────────────

const TAG_PIN = "d".repeat(40);

/** The `git_tags` fixture: one lightweight and one annotated local tag, plus one remote row. */
export const SCM_TAGS = {
  workspace: WORKSPACE,
  tags: [
    {
      name: "v0.1",
      target: TAG_PIN,
      short: "ddddddd",
      date: "2026-11-30T11:41:42.000Z",
      annotated: false,
    },
    {
      name: "v0.2",
      target: TAG_PIN,
      short: "ddddddd",
      date: "2026-12-02T11:41:42.000Z",
      annotated: true,
      subject: "release 0.2",
    },
  ],
  remote: "origin",
  remote_tags: [
    { remote: "origin", name: "v0.1", target: TAG_PIN, annotated: false },
    { remote: "origin", name: "v0.2", target: TAG_PIN, annotated: true },
  ],
  remote_truncated: false,
};

/** The `git_worktrees` fixture: the current main worktree plus one linked one. */
export const SCM_WORKTREES = {
  workspace: WORKSPACE,
  root: "C:/Users/test/AppData/Local/dev.codedon.desktop/data/worktrees/ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
  worktrees: [
    {
      path: "C:/work/proj",
      head: TAG_PIN,
      short: "ddddddd",
      branch: "main",
      detached: false,
      bare: false,
      locked: false,
      prunable: false,
      main: true,
      current: true,
    },
    {
      path: "C:/Users/test/AppData/Local/dev.codedon.desktop/data/worktrees/ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6/feature-wt",
      head: "e".repeat(40),
      short: "eeeeeee",
      branch: "feature/wt",
      detached: false,
      bare: false,
      locked: false,
      prunable: false,
      main: false,
      current: false,
    },
  ],
};

/** The `git_submodules` fixture: one initialized submodule at its pin. */
export const SCM_SUBMODULES = {
  workspace: WORKSPACE,
  available: true,
  submodules: [
    {
      path: "vendor/thing",
      url: "https://example.test/org/thing.git",
      pin: "0123456789abcdef0123456789abcdef01234567",
      short: "0123456",
      commit: "0123456789abcdef0123456789abcdef01234567",
      dirty: false,
      state: "initialized",
      branch: "main",
    },
  ],
};

/** The typed-unavailable shape for a repository with no `.gitmodules`. */
export const SCM_SUBMODULES_UNAVAILABLE = {
  workspace: WORKSPACE,
  available: false,
  submodules: [],
};

// ── merge-conflict editor (gap phase merge-conflict editor, schema revision 33) ────────────────

/** The merge-conflict listing: one text conflict and one non-editable symlink conflict. */
export const SCM_CONFLICTS = {
  workspace: WORKSPACE,
  operation: "merge",
  truncated: false,
  files: [
    { path: "src/lib.rs", code: "both_modified", kind: "text", worktree_present: true },
    { path: "assets/logo.bin", code: "both_added", kind: "symlink", worktree_present: true },
  ],
};

/** A conflict listing with no conflicted files: the operation can be continued. */
export const SCM_CONFLICTS_EMPTY = {
  workspace: WORKSPACE,
  operation: "merge",
  truncated: false,
  files: [],
};

/** A repository with no merge, rebase or cherry-pick in progress. */
export const SCM_CONFLICTS_NONE = {
  workspace: WORKSPACE,
  truncated: false,
  files: [],
};

/** The work-tree text of the `src/lib.rs` conflict (offsets are UTF-16 code units). */
const CONFLICT_WORKTREE_TEXT =
  "pub fn a() {}\n<<<<<<< HEAD\npub fn ours() {}\n=======\npub fn theirs() {}\n>>>>>>> feature\n";

/** The three stage blobs, work-tree copy and one parsed region of `src/lib.rs`. */
export const SCM_CONFLICT_DATA: Record<string, unknown> = {
  "src/lib.rs": {
    workspace: WORKSPACE,
    path: "src/lib.rs",
    code: "both_modified",
    kind: "text",
    operation: "merge",
    base: {
      stage: 1,
      mode: "100644",
      oid: "a".repeat(40),
      bytes: 14,
      text: "pub fn a() {}\n",
      readable: true,
      binary: false,
      digest: "e".repeat(64),
    },
    ours: {
      stage: 2,
      mode: "100644",
      oid: "b".repeat(40),
      bytes: 17,
      text: "pub fn ours() {}\n",
      readable: true,
      binary: false,
      digest: "f".repeat(64),
    },
    theirs: {
      stage: 3,
      mode: "100644",
      oid: "c".repeat(40),
      bytes: 19,
      text: "pub fn theirs() {}\n",
      readable: true,
      binary: false,
      digest: "1".repeat(64),
    },
    worktree: {
      bytes: CONFLICT_WORKTREE_TEXT.length,
      sha256: "d".repeat(64),
      text: CONFLICT_WORKTREE_TEXT,
      readable: true,
      binary: false,
      bom: false,
      eol: "lf",
      trailing_newline: true,
      has_markers: true,
    },
    regions: [
      {
        index: 0,
        start: 14,
        end: 14 + 13 + 17 + 8 + 19 + 16,
        start_line: 2,
        end_line: 6,
        ours_text: "pub fn ours() {}\n",
        theirs_text: "pub fn theirs() {}\n",
      },
    ],
    marker_size: 7,
  },
  "assets/logo.bin": {
    workspace: WORKSPACE,
    path: "assets/logo.bin",
    code: "both_added",
    kind: "symlink",
    operation: "merge",
    ours: {
      stage: 2,
      mode: "120000",
      oid: "2".repeat(40),
      bytes: 11,
      text: "",
      readable: false,
      binary: false,
      target: "target-ours",
    },
    theirs: {
      stage: 3,
      mode: "120000",
      oid: "3".repeat(40),
      bytes: 13,
      text: "",
      readable: false,
      binary: false,
      target: "target-theirs",
    },
    regions: [],
    marker_size: 7,
    note: "the work-tree copy of a symbolic link is not read (the link is never dereferenced)",
  },
};

/** A listing with the whole-side cases: binary, delete/modify and submodule. */
export const SCM_CONFLICTS_WHOLE = {
  workspace: WORKSPACE,
  operation: "merge",
  truncated: false,
  files: [
    { path: "blob.bin", code: "both_modified", kind: "text", worktree_present: true },
    { path: "README.md", code: "deleted_by_us", kind: "text", worktree_present: true },
    { path: "vendor-sub", code: "both_modified", kind: "submodule", worktree_present: false },
  ],
};

/** The binary, delete/modify and submodule data behind {@link SCM_CONFLICTS_WHOLE}. */
export const SCM_CONFLICT_DATA_WHOLE: Record<string, unknown> = {
  "blob.bin": {
    workspace: WORKSPACE,
    path: "blob.bin",
    code: "both_modified",
    kind: "text",
    operation: "merge",
    base: {
      stage: 1,
      mode: "100644",
      oid: "4".repeat(40),
      bytes: 4,
      text: "",
      readable: false,
      binary: true,
      digest: "5".repeat(64),
    },
    ours: {
      stage: 2,
      mode: "100644",
      oid: "6".repeat(40),
      bytes: 4,
      text: "",
      readable: false,
      binary: true,
      digest: "7".repeat(64),
    },
    theirs: {
      stage: 3,
      mode: "100644",
      oid: "8".repeat(40),
      bytes: 4,
      text: "",
      readable: false,
      binary: true,
      digest: "9".repeat(64),
    },
    worktree: {
      bytes: 4,
      sha256: "a".repeat(64),
      text: "",
      readable: false,
      binary: true,
      bom: false,
      eol: "lf",
      trailing_newline: false,
      has_markers: false,
    },
    regions: [],
    marker_size: 7,
    note: "the work-tree copy is binary (NUL bytes or invalid UTF-8); its text is never decoded — choose a side or resolve it in the terminal",
  },
  "README.md": {
    workspace: WORKSPACE,
    path: "README.md",
    code: "deleted_by_us",
    kind: "text",
    operation: "merge",
    base: {
      stage: 1,
      mode: "100644",
      oid: "b".repeat(40),
      bytes: 14,
      text: "line 1\nline 2\n",
      readable: true,
      binary: false,
      digest: "c".repeat(64),
    },
    theirs: {
      stage: 3,
      mode: "100644",
      oid: "d".repeat(40),
      bytes: 17,
      text: "line 1\ntheirs\n",
      readable: true,
      binary: false,
      digest: "e".repeat(64),
    },
    worktree: {
      bytes: 17,
      sha256: "f".repeat(64),
      text: "line 1\ntheirs\n",
      readable: true,
      binary: false,
      bom: false,
      eol: "lf",
      trailing_newline: true,
      has_markers: false,
    },
    regions: [],
    marker_size: 7,
  },
  "vendor-sub": {
    workspace: WORKSPACE,
    path: "vendor-sub",
    code: "both_modified",
    kind: "submodule",
    operation: "merge",
    base: {
      stage: 1,
      mode: "160000",
      oid: "1".repeat(40),
      bytes: 0,
      text: "",
      readable: false,
      binary: false,
    },
    ours: {
      stage: 2,
      mode: "160000",
      oid: "2".repeat(40),
      bytes: 0,
      text: "",
      readable: false,
      binary: false,
    },
    theirs: {
      stage: 3,
      mode: "160000",
      oid: "3".repeat(40),
      bytes: 0,
      text: "",
      readable: false,
      binary: false,
    },
    regions: [],
    marker_size: 7,
    note: "the submodule's work tree is not read; choose ours or theirs (the submodule checkout itself is not changed)",
  },
};

/** A `git am` conflict listing and its data (same text conflict, operation `am`). */
export const SCM_CONFLICTS_AM = {
  ...SCM_CONFLICTS,
  operation: "am",
};

/** The `git am` data (the `src/lib.rs` conflict, operation `am`). */
export const SCM_CONFLICT_DATA_AM: Record<string, unknown> = {
  "src/lib.rs": {
    ...(SCM_CONFLICT_DATA["src/lib.rs"] as Record<string, unknown>),
    operation: "am",
  },
};

/** A custom-marker-size conflict: `.gitattributes` sets `conflict-marker-size=8`. */
export const SCM_CONFLICTS_CUSTOM = {
  workspace: WORKSPACE,
  operation: "merge",
  truncated: false,
  files: [{ path: "notes.txt", code: "both_modified", kind: "text", worktree_present: true }],
};

const CUSTOM_WORKTREE_TEXT = "line 1\n<<<<<<<< HEAD\nours\n========\ntheirs\n>>>>>>>> feature\n";

/** The custom-marker conflict data (8-character markers, parsed). */
export const SCM_CONFLICT_DATA_CUSTOM: Record<string, unknown> = {
  "notes.txt": {
    workspace: WORKSPACE,
    path: "notes.txt",
    code: "both_modified",
    kind: "text",
    operation: "merge",
    ours: {
      stage: 2,
      mode: "100644",
      oid: "b".repeat(40),
      bytes: 5,
      text: "ours\n",
      readable: true,
      binary: false,
      digest: "c".repeat(64),
    },
    theirs: {
      stage: 3,
      mode: "100644",
      oid: "d".repeat(40),
      bytes: 7,
      text: "theirs\n",
      readable: true,
      binary: false,
      digest: "e".repeat(64),
    },
    worktree: {
      bytes: CUSTOM_WORKTREE_TEXT.length,
      sha256: "f".repeat(64),
      text: CUSTOM_WORKTREE_TEXT,
      readable: true,
      binary: false,
      bom: false,
      eol: "lf",
      trailing_newline: true,
      has_markers: true,
    },
    regions: [
      {
        index: 0,
        start: 7,
        end: CUSTOM_WORKTREE_TEXT.length,
        start_line: 2,
        end_line: 6,
        ours_text: "ours\n",
        theirs_text: "theirs\n",
      },
    ],
    marker_size: 8,
    marker_attribute: "8",
  },
};

/** A malformed-marker refusal the fake raises when the work-tree copy is re-read. */
export const SCM_CONFLICT_MARKERS_ERROR = {
  ok: false,
  code: "git_conflict_markers",
  message:
    "nested conflict marker at line 3 (the block opened at line 2); refusing to guess the regions",
  retryable: false,
};

// ── history operations (schema revision 43): start merge/rebase/cherry-pick and revert ──────

/** A completed start response (a merge that landed a new commit). */
export const SCM_OPERATION_COMPLETED = {
  workspace: WORKSPACE,
  kind: "merge",
  state: "completed",
  head: "9".repeat(40),
  conflicts: 0,
  summary: "Merge made by the 'ort' strategy.",
  duration_ms: 18,
};

/** A conflicted start response (a merge that stopped on two conflicted files). */
export const SCM_OPERATION_CONFLICTED = {
  workspace: WORKSPACE,
  kind: "merge",
  state: "conflicted",
  in_progress: "merge",
  conflicts: 2,
  summary: "CONFLICT (content): Merge conflict in README.md",
  duration_ms: 21,
};

/** A completed revert response (a new revert commit). */
export const SCM_REVERT_COMPLETED = {
  workspace: WORKSPACE,
  state: "completed",
  head: "8".repeat(40),
  conflicts: 0,
  summary: '[main 8888888] Revert "fix the header split"',
  duration_ms: 11,
};

/** A conflicted revert response (the revert operation stays in progress). */
export const SCM_REVERT_CONFLICTED = {
  workspace: WORKSPACE,
  state: "conflicted",
  in_progress: "revert",
  conflicts: 1,
  summary: "error: could not revert ddddddd... fix the header split",
  duration_ms: 13,
};
