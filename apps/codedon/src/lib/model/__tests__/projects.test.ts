/**
 * Phase B8.7 view-model tests: the pure helpers behind the Projects surface and the RecordView
 * "Use in project" dialog. No DOM: the rules (name/pick validation, artifact rows, catalogue
 * filter, labels) are the engine's and are asserted here without a browser.
 */
import { describe, expect, it } from "vitest";

import {
  artifactRows,
  buildStatusLabel,
  filterClones,
  filterScrapbookEntries,
  formatBytes,
  hasArtifact,
  parsePicks,
  picksError,
  projectCounts,
  projectNameError,
  projectStatusLabel,
  scaffoldPicks,
  scrapbookLicence,
  shortRevision,
} from "../projects";
import type { Clone, Project, ScrapbookEntry } from "../projects";

function project(overrides: Partial<Project> = {}): Project {
  return {
    id: "prj-1",
    name: "app",
    root: "ws-1",
    status: "ready",
    created_at: "2026-12-02T11:41:42.123Z",
    updated_at: "2026-12-02T11:41:44.123Z",
    spec: {
      name: "app",
      picks: ["alpha-crate"],
      ci: false,
      check: "skipped",
      force: false,
      offline: false,
    },
    build: {
      job: "job-1",
      status: "ok",
      artifact_sha256: "a".repeat(64),
      artifact_bytes: 1024,
      files: 7,
    },
    artifacts: [
      { name: "bundle.zip", path: "C:/data/bundle.zip", bytes: 1024, sha256: "a".repeat(64) },
      {
        name: "licence-bundle.zip",
        path: "C:/data/licence.zip",
        bytes: 512,
        sha256: "b".repeat(64),
      },
    ],
    ...overrides,
  };
}

describe("project labels and rows", () => {
  it("labels the four lifecycle statuses and keeps unknown ones honest", () => {
    expect(projectStatusLabel("building")).toBe("Building");
    expect(projectStatusLabel("ready")).toBe("Ready");
    expect(projectStatusLabel("failed")).toBe("Failed");
    expect(projectStatusLabel("idle")).toBe("Idle");
    expect(projectStatusLabel("something-new")).toBe("Idle");
    expect(buildStatusLabel("ok")).toBe("succeeded");
    expect(buildStatusLabel("running")).toBe("running");
  });

  it("formats bytes with the shared binary units", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(2048)).toBe("2.00 KiB");
    expect(formatBytes(5 * 1024 * 1024)).toBe("5.00 MiB");
    expect(formatBytes(-1)).toBe("0 B");
  });

  it("sorts artifact rows by name and reports presence", () => {
    const rows = artifactRows(project());
    expect(rows.map((row) => row.name)).toEqual(["bundle.zip", "licence-bundle.zip"]);
    expect(hasArtifact(project())).toBe(true);
    expect(hasArtifact(project({ artifacts: [] }))).toBe(false);
  });

  it("counts files, artifacts and picks without inventing a build", () => {
    expect(projectCounts(project())).toEqual({ files: 7, artifacts: 2, picks: 1 });
    expect(projectCounts(project({ build: undefined, artifacts: [] }))).toEqual({
      files: 0,
      artifacts: 0,
      picks: 1,
    });
  });
});

describe("name and pick validation mirrors the engine", () => {
  it("accepts a directory-safe project name", () => {
    expect(projectNameError("my-app_2")).toBeNull();
  });

  it("refuses empty, oversized and path-like names", () => {
    expect(projectNameError("")).not.toBeNull();
    expect(projectNameError("x".repeat(65))).not.toBeNull();
    expect(projectNameError("../escape")).not.toBeNull();
    expect(projectNameError("a b")).not.toBeNull();
  });

  it("accepts 1-24 lowercase ids and refuses the rest", () => {
    expect(picksError(["alpha-crate"])).toBeNull();
    expect(picksError([])).not.toBeNull();
    expect(picksError(Array.from({ length: 25 }, (_, index) => `id-${index}`))).not.toBeNull();
    expect(picksError(["../etc"])).not.toBeNull();
    expect(picksError(["Upper"])).not.toBeNull();
  });

  it("parses a comma/space separated pick list without duplicates", () => {
    expect(parsePicks("alpha-crate, beta-part  alpha-crate")).toEqual(["alpha-crate", "beta-part"]);
    expect(parsePicks("   ")).toEqual([]);
    expect(scaffoldPicks("craft-aaf")).toEqual(["craft-aaf"]);
  });
});

describe("clone and scrapbook helpers", () => {
  const clones: Clone[] = [
    {
      name: "ready",
      url: "https://example.test/a.git",
      path: "C:/clones/a",
      status: "ready",
      created_at: "2026-12-02T11:41:42.123Z",
      updated_at: "2026-12-02T11:41:42.123Z",
    },
    {
      name: "failed",
      url: "https://example.test/b.git",
      path: "C:/clones/b",
      status: "failed",
      created_at: "2026-12-02T11:41:42.123Z",
      updated_at: "2026-12-02T11:41:42.123Z",
      last_error: "git clone exited 128",
    },
  ];

  it("filters clones by status and shortens revisions", () => {
    expect(filterClones(clones, "all")).toHaveLength(2);
    expect(filterClones(clones, "ready").map((clone) => clone.name)).toEqual(["ready"]);
    expect(shortRevision("c".repeat(40))).toHaveLength(7);
    expect(shortRevision(undefined)).toBe("-");
  });

  it("filters catalogue entries by path or language, case-insensitively", () => {
    const entries: ScrapbookEntry[] = [
      { path: "src/lib.rs", kind: "file", bytes: 20, sha256: "a", language: "rust" },
      { path: "README.md", kind: "file", bytes: 12, sha256: "b", language: "markdown" },
    ];
    expect(filterScrapbookEntries(entries, "RUST").map((entry) => entry.path)).toEqual([
      "src/lib.rs",
    ]);
    expect(filterScrapbookEntries(entries, "readme").map((entry) => entry.path)).toEqual([
      "README.md",
    ]);
    expect(filterScrapbookEntries(entries, "")).toHaveLength(2);
    expect(scrapbookLicence(entries)).toBeUndefined();
    expect(scrapbookLicence([{ ...entries[0]!, licence: "MIT" }, entries[1]!])).toBe("MIT");
  });
});
