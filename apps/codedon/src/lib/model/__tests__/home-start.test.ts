/**
 * The Home/Start view-model (phase B8.11): library starter cards, the workspace receipt claim and
 * rows, the intent→project requests and the clone validation. Everything is derived from engine
 * shapes; the tests assert the honest labels and the request bodies the routes receive.
 */
import { describe, expect, it } from "vitest";

import {
  cloneNameFromUrl,
  cloneRequest,
  scaffoldRequest,
  startTargetProblem,
  starterIntents,
  vendRecordId,
  vendRequest,
  verdictLabel,
  workspaceReceiptClaim,
  workspaceReceiptRows,
} from "../home";
import type { LibraryEntryRow } from "../library";
import type { ReceiptSummary } from "../../receipts/types";

function entry(id: string, category: string, title = id): LibraryEntryRow {
  return {
    id,
    kind: "crate",
    category,
    title,
    summary: "summary",
    tags: [],
    highlight: false,
    license: "MIT OR Apache-2.0",
    build: "pass",
    closure_size: 0,
    file_count: 1,
    lines: 10,
    score: 1,
    matched: [],
  };
}

function summary(overrides: Partial<ReceiptSummary>): ReceiptSummary {
  return {
    id: "rcpt_1",
    verdict: "verified",
    schema: "codedon.dev/receipt/2",
    pre_v2: false,
    intent: "intent",
    claim: "the workspace is registered",
    claim_kind: "workspace",
    created_at: "2026-12-02T11:41:42.000Z",
    evidence_count: 0,
    coverage: { required: 0, run: 0, passed: 0, failed: 0, not_run: 0, grade: "none" },
    signing: { profile: "unsigned", signed: false, state: "unsigned" },
    attachment: { attached: false, ref_name: "refs/notes/receipts", state: "none" },
    matches_stored: true,
    accepted: true,
    ...overrides,
  };
}

describe("library starter intents", () => {
  it("derives cards only from categories the library page returned", () => {
    const intents = starterIntents(
      [
        entry("aaf", "parsers"),
        entry("omf", "parsers"),
        entry("font", "media"),
        entry("ui", "editor"),
      ],
      [
        { value: "parsers", count: 12 },
        { value: "media", count: 3 },
        { value: "editor", count: 0 },
        { value: "empty", count: 9 },
      ],
      2,
    );
    expect(intents.map((intent) => intent.id)).toEqual(["category:parsers", "category:media"]);
    expect(intents[0]).toMatchObject({
      category: "parsers",
      label: "Parsers",
      description: "12 parsers entries in the library",
      picks: ["aaf", "omf"],
      count: 12,
    });
    expect(intents[1]?.picks).toEqual(["font"]);
    // The category with no visible entry never becomes a card, and the cap is honoured.
    expect(intents).toHaveLength(2);
  });

  it("falls back to the visible count when the facet is absent", () => {
    const intents = starterIntents([entry("a", "tools"), entry("b", "tools")], []);
    expect(intents[0]?.count).toBeNull();
    expect(intents[0]?.description).toBe("2 entries on this page");
  });
});

describe("workspace receipts strip", () => {
  it("states a claim without claiming verification", () => {
    const claim = workspaceReceiptClaim("project", "C:/work/project");
    expect(claim.kind).toBe("workspace");
    expect(claim.outcome).toContain("project");
    expect(claim.truth_condition).toContain("C:/work/project");
    expect(claim.required_checks).toEqual([]);
    expect(claim.does_not?.join(" ")).toContain("prove the project builds");
  });

  it("labels verdicts and details honestly", () => {
    expect(verdictLabel("verified")).toBe("Verified");
    expect(verdictLabel("contradicted")).toBe("Failed (contradicted)");
    expect(verdictLabel("partial")).toBe("Partial");
    const rows = workspaceReceiptRows([
      summary({ id: "r1", verdict: "verified", accepted: true }),
      summary({
        id: "r2",
        verdict: "contradicted",
        accepted: false,
        matches_stored: false,
        claim: "",
        intent: "fallback intent",
      }),
      summary({ id: "r3", verdict: "partial", accepted: false, matches_stored: true }),
      summary({ id: "r4", verdict: "unverified" }),
    ]);
    expect(rows).toHaveLength(3);
    expect(rows[0]).toMatchObject({
      id: "r1",
      label: "Verified",
      accepted: true,
      detail: "accepted by the verdict engine",
    });
    expect(rows[1]).toMatchObject({
      id: "r2",
      label: "Failed (contradicted)",
      accepted: false,
      claim: "fallback intent",
      detail: "stored verdict differs from the derived verdict",
    });
    expect(rows[2]?.detail).toBe("stored verdict; acceptance withheld");
  });
});

describe("intent to project Start flow", () => {
  const intent = starterIntents(
    [entry("aaf", "parsers"), entry("omf", "parsers")],
    [{ value: "parsers", count: 2 }],
  )[0]!;

  it("builds the scaffold and vendor requests the routes expect", () => {
    expect(scaffoldRequest(intent, { root: "ws-1", name: "my-app" })).toEqual({
      root: "ws-1",
      project: "my-app",
      picks: ["aaf", "omf"],
      ci: false,
      check: false,
      force: false,
      offline: true,
      wait: false,
      confirm: "call",
    });
    expect(vendRequest({ root: "ws-1", name: "vendor" })).toEqual({
      root: "ws-1",
      dest: "vendor",
      force: false,
      wait: false,
      confirm: "call",
    });
    expect(vendRecordId(intent)).toBe("aaf");
  });

  it("validates the start target before the engine does", () => {
    expect(startTargetProblem({ root: "", name: "x" }, false)).toContain("Register and trust");
    expect(startTargetProblem({ root: "", name: "x" }, true)).toContain("Choose the workspace");
    expect(startTargetProblem({ root: "ws", name: "" }, true)).toContain("project name");
    expect(startTargetProblem({ root: "ws", name: "app" }, true)).toBeNull();
  });
});

describe("clone repository action", () => {
  it("parses a name from common URL shapes", () => {
    expect(cloneNameFromUrl("https://github.com/owner/name.git")).toBe("name");
    expect(cloneNameFromUrl("git@github.com:owner/name.git")).toBe("name");
    expect(cloneNameFromUrl("C:/work/name")).toBe("name");
    expect(cloneNameFromUrl("")).toBe("");
  });

  it("builds a confirmed clone request and refuses incomplete input", () => {
    expect(cloneRequest("https://github.com/owner/name.git", "")).toEqual({
      request: {
        url: "https://github.com/owner/name.git",
        name: "name",
        confirm: "call",
      },
      problem: null,
    });
    expect(cloneRequest("  ", "name").problem).toContain("Enter the repository URL");
    expect(cloneRequest("https://x/y", "bad name").problem).toContain("letters, digits");
    expect(cloneRequest("https://", "").problem).toContain("Name the clone row");
  });
});
