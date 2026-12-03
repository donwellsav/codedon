/**
 * Contract-shaped library fixtures for the Playwright bridge.
 *
 * These are data only: the real UI runs against them exactly as it runs against the engine. They
 * mirror `/v1/library/*` (schema revision 8) and model the two-entry shape the tests exercise: one
 * MIT/Apache crate and one NOASSERTION part (so the licence-gated action and the note path render).
 *
 * Nothing here is imported by the application bundle; the bridge receives it through
 * `page.addInitScript`.
 */

export const LIBRARY_STATUS = {
  configured: true,
  root: "C:/work/scraplibrary",
  catalog_digest: "3862b625f7cf85866b4f15151305f9abb10b4ae71f84edebe75cd948b02dad0c",
  generated_at: "2026-11-28T09:58:53+00:00",
  entries: { total: 322, crates: 204, parts: 115, docs: 3, files: 4518, bytes: 76108953 },
  licence: {
    backed: 316,
    noassertion: 6,
    distinct: 2,
    top: [
      { license: "MIT OR Apache-2.0", count: 316 },
      { license: "NOASSERTION", count: 6 },
    ],
  },
  last_verified: {
    at: "2026-12-02T11:41:42.000Z",
    ok: true,
    files: 4518,
    problems: 0,
    licence_files: 0,
    catalog_digest: "3862b625f7cf85866b4f15151305f9abb10b4ae71f84edebe75cd948b02dad0c",
    duration_ms: 55570,
  },
  report: {
    pdf_available: true,
    digest: "8da1b2f88a2938c359861e9a091f415c69ef178fcc1413b305cdbc18f2e153b8",
    page_count: 23,
    typst_version: "0.15.1",
  },
} as const;

const ROWS = [
  {
    id: "craft-aaf",
    kind: "crate",
    category: "parsers",
    title: "AAF and OMF interchange",
    summary: "Clean-room AAF/OMF readers and writers over one mob-style composition model.",
    tags: ["aaf", "omf"],
    highlight: true,
    language: "Rust",
    license: "MIT OR Apache-2.0",
    build: "pass",
    build_checked_at: "2026-11-25T07:18:09+00:00",
    closure_size: 6,
    file_count: 20,
    lines: 5879,
    score: 13.2,
    matched: ["aaf"],
  },
  {
    id: "woff2-subset",
    kind: "part",
    category: "media",
    title: "WOFF2 font subsetting",
    summary: "Per-request font subsetting with licence-aware renaming.",
    tags: ["fonts", "woff2"],
    highlight: false,
    language: "Rust",
    license: "NOASSERTION",
    build: "n/a",
    closure_size: 0,
    file_count: 9,
    lines: 2121,
    score: 4.5,
    matched: ["font"],
  },
] as const;

export const LIBRARY_PAGE = {
  query: "",
  total: 322,
  returned: 2,
  offset: 0,
  limit: 100,
  has_more: true,
  sort: "relevance",
  counts: {
    kind: { crate: 1, part: 1, doc: 0 },
    category: { parsers: 1, media: 1, platform: 0, editor: 0, agents: 0, shipping: 0 },
    build: { pass: 1, fail: 0, unverified: 0, "n/a": 1 },
  },
  facets: {
    kinds: [
      { value: "crate", count: 1 },
      { value: "part", count: 1 },
      { value: "doc", count: 0 },
    ],
    categories: [
      { value: "parsers", count: 1 },
      { value: "media", count: 1 },
      { value: "platform", count: 0 },
      { value: "editor", count: 0 },
      { value: "agents", count: 0 },
      { value: "shipping", count: 0 },
    ],
    builds: [
      { value: "pass", count: 1 },
      { value: "fail", count: 0 },
      { value: "unverified", count: 0 },
      { value: "n/a", count: 1 },
    ],
  },
  entries: ROWS,
} as const;

export const LIBRARY_RECORD = {
  entry: {
    id: "craft-aaf",
    kind: "crate",
    package: "craft-aaf",
    dir: "crates/aaf",
    category: "parsers",
    title: "AAF and OMF interchange",
    summary: "Clean-room AAF/OMF readers and writers over one mob-style composition model.",
    tags: ["aaf", "omf"],
    highlight: true,
    language: "Rust",
    entry_file: "src/lib.rs",
    closure: ["craft-audio"],
    deps: ["thiserror"],
    license: "MIT OR Apache-2.0",
    source: {
      repo: "craft-libs",
      commit: "2c81ed850319ef3504ce56d82379b346522af18e",
      paths: ["crates/aaf"],
      url: "https://example.invalid/craft-libs/crates/aaf",
    },
    notes: "Clean-room AAF Edit Protocol + OMF Bento.",
    lines: 5879,
    tests: 44,
    file_count: 20,
    bytes: 276321,
    scrap_path: "scraps/crate/craft-aaf",
    build: { status: "pass", checked_at: "2026-11-25T07:18:09+00:00", rc: 0 },
  },
  scrap_md: "# craft-aaf\n\nClean-room AAF/OMF.\n",
  scrap_md_available: true,
  scrap_md_truncated: false,
  closure: [
    {
      package: "craft-audio",
      id: "craft-audio",
      title: "Audio primitives",
      kind: "crate",
      build: "pass",
      resolved: true,
    },
  ],
  license: "MIT OR Apache-2.0",
  license_evidence: {
    scope: "repo-root",
    files: [
      {
        path: "LICENSE-MIT",
        sha256: "2f42c0cafc8ad394d91373fe1f342aee5453850b151a51405c68cae9ada86d26",
        spdx: "MIT",
      },
      {
        path: "LICENSE-APACHE",
        sha256: "0d542e0c8804e39aa7f37eb00da5a762149dc682d7829451287e11b938e94594",
        spdx: "Apache-2.0",
      },
    ],
    payload_licence_files: [],
  },
  build: { status: "pass", checked_at: "2026-11-25T07:18:09+00:00", rc: 0 },
  source: {
    repo: "craft-libs",
    commit: "2c81ed850319ef3504ce56d82379b346522af18e",
    paths: ["crates/aaf"],
    url: "https://example.invalid/craft-libs/crates/aaf",
  },
  source_url: "https://example.invalid/craft-libs/crates/aaf",
  risk: {
    score: 20.9,
    band: "moderate",
    unsafe_blocks: 0,
    panic_family: 122,
    lines: 5879,
    panic_per_kloc: 20.8,
    doc_coverage: 0.208,
    tests: 44,
  },
  limitations: {
    format: ".aaf, .omf",
    total: 12,
    items: [
      {
        kind: "unsupported-feature",
        text: "big-endian AAF files are not supported",
        file: "payload/aaf/src/aaf/store.rs",
        line: 456,
      },
    ],
  },
  frictions: [
    {
      area: "craft-aaf",
      symptom: "no README in the payload; the flow had to be read from lib.rs",
      found_during: "agent run 4",
    },
  ],
  payload: {
    hash: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
    files: 20,
    bytes: 276321,
    example_file: "payload/aaf/examples/roundtrip.rs",
    test_file: "payload/aaf/tests/parse.rs",
  },
  // Phase B1b: the record's real usage snippets (call sites first, then a doc example).
  snippets: [
    {
      kind: "call-site",
      app: "filmcraft",
      file: "crates/interchange/src/aaf.rs",
      line: 66,
      text: "let doc = comp::from_project(project, sequence, &name, &opts.media, comp::Nests::Compositions, &mut report)?;",
      origin: "",
    },
    {
      kind: "call-site",
      app: "soundcraft",
      file: "crates/audio/interchange.rs",
      line: 118,
      text: "let parsed = craft_aaf::aaf::read(&bytes)?;",
      origin: "",
    },
    {
      kind: "example",
      app: "",
      file: "aaf/README.md",
      line: 0,
      text: 'use craft_aaf::{aaf, omf};\n\nlet bytes = std::fs::read("session.aaf")?;\nlet parsed = aaf::read(&bytes)?;',
      origin: "README",
    },
  ],
  snippet_total: 3,
  snippets_truncated: false,
} as const;

/** Phase B1b: the extras index list (one available, one the fixture root does not carry). */
export const LIBRARY_EXTRAS = {
  extras: [
    {
      id: "wiki",
      title: "Wiki pages",
      description: "The craft-wiki documentation index.",
      available: true,
      note: "index only: the upstream craft-wiki repository ships no licence file, so this is titles, paths and descriptions, not page text",
      columns: ["title", "app", "path", "description"],
      rows: 286,
    },
    {
      id: "workflows",
      title: "CI workflows",
      description: "The shared craft-common-actions workflow index.",
      available: false,
      note: "the configured library root has no `catalog/workflows.json` index; this library was generated before that extra existed",
      columns: ["name", "file", "trigger", "jobs", "inputs", "lines"],
      rows: 0,
    },
  ],
} as const;

/** Phase B1b: one extras index page (the bridge filters by `q` and pages by `offset`). */
export const LIBRARY_EXTRA = {
  extra: LIBRARY_EXTRAS.extras[0],
  query: "",
  total: 3,
  returned: 3,
  offset: 0,
  limit: 200,
  has_more: false,
  rows: [
    {
      values: {
        title: "Open a document",
        app: "vectorcraft",
        path: "apps/vectorcraft/open-a-document.md",
        description: "Open, place and import a file.",
      },
    },
    {
      values: {
        title: "Troubleshooting",
        app: "vectorcraft",
        path: "apps/vectorcraft/troubleshooting.md",
        description: "Fix common problems and recover unsaved work.",
      },
    },
    {
      values: {
        title: "AI agents",
        app: "wordcraft",
        path: "apps/wordcraft/ai-agents.md",
        description: "Let an AI assistant write and edit documents.",
      },
    },
  ],
} as const;

/** Phase B1b: the native repository-scraper fixtures. */
export const REPO_INDEX_LIST = {
  repos: [
    {
      id: "ri-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      name: "craft-libs",
      source_kind: "workspace",
      source: "workspace:ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      path: "C:/work/proj/craft-libs",
      status: "indexed",
      files: 3,
      directories: 1,
      bytes: 4096,
      licence: "MIT OR Apache-2.0",
      created_at: "2026-12-03T10:00:00.000Z",
      updated_at: "2026-12-03T10:00:00.000Z",
    },
    {
      id: "ri-0192f3c4a5b67c8d9e0fa1b2c3d4e5f7",
      name: "demo-clone",
      source_kind: "clone",
      source: "demo-clone",
      path: "C:/data/clones/demo-clone",
      status: "indexed",
      files: 2,
      directories: 1,
      bytes: 2048,
      created_at: "2026-12-03T09:00:00.000Z",
      updated_at: "2026-12-03T09:00:00.000Z",
    },
  ],
  total: 2,
} as const;

export const REPO_INDEX_DETAIL = {
  repo: REPO_INDEX_LIST.repos[0],
  query: "",
  total: 3,
  returned: 3,
  offset: 0,
  limit: 200,
  has_more: false,
  truncated: false,
  entries: [
    {
      path: "Cargo.toml",
      kind: "file",
      bytes: 512,
      sha256: "2c81ed850319ef3504ce56d82379b346522af18e2c81ed850319ef3504ce56d8",
      language: "toml",
      licence: "MIT OR Apache-2.0",
    },
    {
      path: "src/lib.rs",
      kind: "file",
      bytes: 2048,
      sha256: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a0",
      language: "rust",
      licence: "MIT OR Apache-2.0",
    },
    {
      path: "README.md",
      kind: "file",
      bytes: 1536,
      sha256: "0d542e0c8804e39aa7f37eb00da5a762149dc682d7829451287e11b938e94594",
      language: "markdown",
      licence: "MIT OR Apache-2.0",
    },
  ],
} as const;

export const LIBRARY_CONTEXT = {
  id: "craft-aaf",
  markdown:
    "# Scrap context pack: `craft-aaf`\n\n## Identity\n- id: `craft-aaf`\n\n## Risks (evidence, not verdicts)\n- reuse-risk: moderate\n",
  bytes: 140,
  max_bytes: 8192,
  trimmed: [],
  truncated: false,
} as const;

export const LIBRARY_FILE = {
  path: "payload/aaf/examples/roundtrip.rs",
  language: "Rust",
  line_count: 3,
  sha256: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
  content: 'fn main() {\n    println!("roundtrip");\n}\n',
  lines: ["fn main() {", '    println!("roundtrip");', "}"],
  root: "scrap:craft-aaf",
} as const;

export const LIBRARY_EVIDENCE = {
  summary: { picks: 2, with_limitations: 1, high_risk: 0 },
  picks: [
    { id: "craft-aaf", risk_band: "moderate", risk_score: 20.9, limitation_total: 12 },
    { id: "woff2-subset", limitation_total: 0 },
  ],
  unknown: [],
} as const;

export const LIBRARY_ATTRIBUTION = {
  repositories: [
    {
      repo: "craft-libs",
      commit: "2c81ed850319ef3504ce56d82379b346522af18e",
      scraps: 205,
      licenses: "MIT OR Apache-2.0",
    },
  ],
  noassertion: [
    {
      id: "woff2-subset",
      repo: "font-preview-service",
      note: "upstream repository has no root licence file; not cleared for reuse",
    },
  ],
  licence_files: ["Apache-2.0.txt", "MIT.txt"],
} as const;

export const LIBRARY_CLAIMS = {
  generated_at: "2026-12-02T10:24:45+00:00",
  claims: [
    {
      id: "counts",
      claim: "Catalog has 322 entries: 204 crates, 115 parts, 3 docs.",
      status: "pass",
      evidence: "catalog/catalog.json stats.scraps=322",
    },
    {
      id: "hashes",
      claim: "Every payload file matches the SHA-256 recorded at build time.",
      status: "pass",
      evidence: "scraplib verify (checks 4518 files)",
    },
  ],
  rechecked: ["counts", "hashes"],
} as const;

export const LIBRARY_FORMATS = {
  query: "",
  total: 204,
  rows: [
    {
      crate_name: "craft-aaf",
      group: "parsers",
      formats: ".aaf, .omf",
      access: "read+write",
      apps: 2,
      lines: 5879,
      build: "pass",
    },
  ],
  groups: ["parsers", "media", "platform", "editor", "agents", "shipping"],
  counts: {
    access: { "read+write": 1 },
    build: { pass: 1 },
    group: { parsers: 1 },
  },
} as const;

export const LIBRARY_BUNDLES = {
  bundles: [
    {
      id: "media-pipeline",
      title: "Media pipeline",
      description: "Read, transform and write media.",
      notes: [],
      picks: [
        {
          id: "craft-aaf",
          resolved: true,
          title: "AAF and OMF interchange",
          kind: "crate",
          license: "MIT OR Apache-2.0",
        },
      ],
      pick_count: 1,
      known_pick_count: 1,
    },
  ],
  total: 1,
} as const;

export const LIBRARY_VERIFY = {
  ok: true,
  at: "2026-12-02T11:41:42.000Z",
  files: 4518,
  bytes: 76108953,
  entries: 322,
  licence_files: 0,
  payload_licence_files: 0,
  problems: [],
  duration_ms: 55570,
  catalog_digest: "3862b625f7cf85866b4f15151305f9abb10b4ae71f84edebe75cd948b02dad0c",
} as const;
