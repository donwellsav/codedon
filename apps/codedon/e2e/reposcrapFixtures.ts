/**
 * Gap phase reposcrap: the deterministic fixtures the Playwright bridge answers for
 * `/v1/repos/scrap*`. Plain data only; the mutable book list, job polling and status transitions
 * live inside the page init script (`bridge.ts`).
 */

/** One extracted scrapbook row (the add → scan → extract path finished). */
export const REPOSCRAP_BOOK_EXTRACTED = {
  name: "ripgrep",
  url: "https://github.com/BurntSushi/ripgrep",
  commit: "0123456789abcdef0123456789abcdef01234567",
  previous_commit: "89abcdef0123456789abcdef0123456789abcdef",
  branch: "main",
  commit_date: "2026-12-02T18:00:00.000Z",
  clone_date: "2026-12-03T09:00:00.000Z",
  depth: 1,
  status: "extracted",
  policy: "permissive",
  candidates: 3,
  files: 41,
  bytes: 327_680,
  index_only: false,
  licence: "MIT",
  refreshed_at: "2026-12-03T11:30:00.000Z",
  refresh_count: 1,
  checked: { pass: 1, fail: 0, unverified: 2 },
  index: {
    state: "ready",
    commit: "0123456789abcdef0123456789abcdef01234567",
    rows: 4_210,
    files: 12,
    candidates: 3,
    indexed_at: "2026-12-03T11:30:05.000Z",
    db_bytes: 2_097_152,
    truncated: false,
  },
  update_available: false,
  auto_refresh: false,
  last_check: {
    at: "2026-12-03T11:30:05.000Z",
    local_commit: "0123456789abcdef0123456789abcdef01234567",
    remote_commit: "0123456789abcdef0123456789abcdef01234567",
    up_to_date: true,
  },
} as const;

/** One scrapbook that is cloned but not scanned yet. */
export const REPOSCRAP_BOOK_ADDED = {
  name: "demo",
  url: "C:/work/demo",
  commit: "fedcba9876543210fedcba9876543210fedcba98",
  branch: "main",
  commit_date: "2026-12-03T08:00:00.000Z",
  clone_date: "2026-12-03T12:00:00.000Z",
  depth: 1,
  status: "added",
  policy: "permissive",
  candidates: 0,
  files: 0,
  bytes: 0,
  index_only: true,
  refresh_count: 0,
  index: {
    state: "missing",
    commit: "",
    rows: 0,
    files: 0,
    candidates: 0,
    indexed_at: "",
    db_bytes: 0,
    truncated: false,
  },
  update_available: false,
  auto_refresh: false,
} as const;

/** `GET /v1/repos/scrap` — the two seeded books. */
export const REPOSCRAP_LIST = {
  books: [REPOSCRAP_BOOK_EXTRACTED, REPOSCRAP_BOOK_ADDED],
  total: 2,
  watcher: { available: true, watched: 2, debounce_ms: 750 },
} as const;

/** The candidates `GET /v1/repos/scrap/ripgrep` records. */
export const REPOSCRAP_CANDIDATES = [
  {
    id: "crate-grep",
    kind: "crate",
    language: "rust",
    title: "grep",
    summary: "The grep crate: line-oriented search over a matcher.",
    dir: "crates/grep",
    entry: "crates/grep/src/lib.rs",
    deps: ["memchr 2", "regex-automata 0.4"],
    closure: ["crate-matcher", "crate-searcher"],
    files: 12,
    bytes: 98_304,
    lines: 4_210,
    tests: 31,
    licence: {
      spdx: "MIT",
      components: ["MIT"],
      status: "detected",
      source: "LICENSE-MIT",
    },
    index_only: false,
    payload_path: "scraps/crate-grep/payload",
    hash: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a0",
    build: { status: "pass" },
  },
  {
    id: "package-web",
    kind: "package",
    language: "typescript",
    title: "@demo/web",
    summary: "The browser demo package.",
    dir: "packages/web",
    entry: "packages/web/src/index.ts",
    deps: ["react 19"],
    closure: [],
    files: 6,
    bytes: 12_288,
    lines: 640,
    tests: 2,
    licence: {
      spdx: "UNLICENSED",
      components: [],
      status: "unknown",
      source: "LICENSE.md",
    },
    index_only: true,
    extraction_reason: "the detected licence is not on the permissive allowlist: index-only",
    build: { status: "unverified", reason: "typescript candidates are never built by extract" },
  },
  {
    id: "doc-guide",
    kind: "doc",
    language: "markdown",
    title: "docs/GUIDE.md",
    summary: "A user guide.",
    dir: "docs",
    entry: "docs/GUIDE.md",
    deps: [],
    closure: [],
    files: 1,
    bytes: 8_192,
    lines: 0,
    tests: 0,
    licence: {
      spdx: "MIT",
      components: ["MIT"],
      status: "detected",
      source: "LICENSE-MIT",
    },
    index_only: false,
    payload_path: "scraps/doc-guide/payload",
    hash: "0d542e0c8804e39aa7f37eb00da5a762149dc682d7829451287e11b938e94594",
    build: { status: "unverified", reason: "documentation candidates are never built by extract" },
  },
] as const;

/** `GET /v1/repos/scrap/ripgrep`. */
export const REPOSCRAP_DETAIL = {
  book: REPOSCRAP_BOOK_EXTRACTED,
  candidates: REPOSCRAP_CANDIDATES,
  docs: [
    {
      path: "docs/GUIDE.md",
      bytes: 8_192,
      sha256: "0d542e0c8804e39aa7f37eb00da5a762149dc682d7829451287e11b938e94594",
      reference: false,
    },
  ],
  ci: [{ path: ".github/workflows/ci.yml", bytes: 512 }],
  truncated: false,
} as const;

/** The bounded context pack for `crate-grep`. */
export const REPOSCRAP_CONTEXT = {
  format: "repo-context/1",
  book: "ripgrep",
  id: "crate-grep",
  kind: "crate",
  title: "grep",
  summary: "The grep crate: line-oriented search over a matcher.",
  source: {
    url: "https://github.com/BurntSushi/ripgrep",
    commit: "0123456789abcdef0123456789abcdef01234567",
    branch: "main",
  },
  licence: "MIT",
  policy: "permissive",
  index_only: false,
  payload_dir: "scraps/crate-grep/payload",
  entry: "crates/grep/src/lib.rs",
  symbols: [
    {
      name: "Grep",
      kind: "struct",
      file: "crates/grep/src/lib.rs",
      line: 12,
      signature: "pub struct Grep { searcher: Searcher }",
    },
    {
      name: "search",
      kind: "fn",
      file: "crates/grep/src/lib.rs",
      line: 42,
      signature: "pub fn search(&self, haystack: &[u8]) -> Result<Vec<Match>, Error>",
    },
  ],
  wiring: [
    "cargo add --path scraps/crate-grep/payload",
    "edition 2021",
    "dependency: `memchr 2`",
    "licence: MIT (detected)",
  ],
  risks: [
    "licence: MIT (allow-listed; keep the notice)",
    "size: 12 files · 98304 bytes · 4210 lines · 31 heuristic tests",
    "build: pass — evidence, not a claim",
  ],
  how_to_copy:
    "Copy `scraps/crate-grep/payload` into your project and adapt the imports. Payloads are verbatim upstream code; never edit them in place.",
  markdown:
    "# Context pack — crate-grep (crate)\n\n## Identity\n\n- book: `ripgrep`\n- candidate: `crate-grep` (`crate`, `rust`)\n\n## What it is\n\nThe grep crate: line-oriented search over a matcher.\n\n## API surface\n\n- `Grep` struct — `crates/grep/src/lib.rs:12`\n- `search` fn — `crates/grep/src/lib.rs:42`\n\n## Wiring\n\n- cargo add --path scraps/crate-grep/payload\n- licence: MIT (detected)\n\n## Risks\n\n- licence: MIT (allow-listed; keep the notice)\n- build: pass — evidence, not a claim\n\n## How to copy\n\nCopy `scraps/crate-grep/payload` into your project and adapt the imports.\n",
  bytes: 620,
  max_bytes: 8192,
  trimmed: [],
  truncated: false,
} as const;

/** `GET /v1/repos/scrap/search` — the catalogued line the panel finds. */
export const REPOSCRAP_SEARCH = {
  format: "reposcrap-search/1",
  query: "fn search",
  mode: "fts",
  fts5: true,
  ext: ["rs"],
  limit: 40,
  count: 2,
  results: [
    {
      book: "ripgrep",
      candidate: "crate-grep",
      kind: "crate",
      path: "crates/grep/src/lib.rs",
      payload_path: "scraps/crate-grep/payload",
      line: 42,
      text: "pub fn search(&self, haystack: &[u8]) -> Result<Vec<Match>, Error> {",
      score: -1.2,
    },
    {
      book: "ripgrep",
      candidate: "crate-matcher",
      kind: "crate",
      path: "crates/matcher/src/lib.rs",
      line: 8,
      text: "fn search(&self, haystack: &[u8]) -> bool {",
      score: -0.4,
    },
  ],
} as const;

/** The report artifact (a tiny Markdown/PDF payload; the UI downloads the shell's bytes). */
export const REPOSCRAP_REPORT = {
  file_name: "ripgrep-REPORT.md",
  content_type: "text/markdown; charset=utf-8",
  bytes: 15,
  sha256: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a0",
  data_base64: "IyBSZXBvIHJlcG9ydA==",
} as const;
