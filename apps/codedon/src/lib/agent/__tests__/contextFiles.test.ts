import { describe, expect, it } from "vitest";

import {
  MAX_RULES_CHARS,
  expandSkill,
  parseMcpServers,
  parseSkill,
  rulesPreamble,
  skillPath,
  skillSlug,
  skillTemplate,
  slashCommand,
  withRules,
  type SkillFile,
} from "../contextFiles";

const skill = (overrides: Partial<SkillFile> = {}): SkillFile => ({
  slug: "review",
  name: "Review change",
  description: "Review the current diff",
  body: "Review this change.\n\n{{request}}",
  path: ".agents/skills/review.md",
  ...overrides,
});

describe("repository context files", () => {
  it("parses frontmatter and falls back to a heading", () => {
    const parsed = parseSkill(
      ".agents/skills/review.md",
      "---\nname: Deep review\ndescription: Check it\n---\n\n# Fallback\n\nDo it.\n",
    );
    expect(parsed).toEqual({
      slug: "review",
      name: "Deep review",
      description: "Check it",
      body: "# Fallback\n\nDo it.",
      path: ".agents/skills/review.md",
    });
    expect(parseSkill(".agents/skills/Bad Name.md", "x")).toBeNull();
    expect(parseSkill("README.md", "x")).toBeNull();
  });

  it("validates slugs and builds skill paths/templates", () => {
    expect(skillSlug("Review-2")).toBe("review-2");
    expect(skillSlug("no spaces")).toBeNull();
    expect(skillPath("review")).toBe(".agents/skills/review.md");
    expect(skillTemplate("Review", "Look closely")).toContain("name: Review");
  });

  it("expands only an explicit slash command and inserts the request", () => {
    expect(slashCommand("/review", [skill()])).toEqual({
      skill: skill(),
      request: "",
    });
    expect(slashCommand("/review focus on tests", [skill()])?.request).toBe("focus on tests");
    expect(slashCommand("review this", [skill()])).toBeNull();
    expect(slashCommand("/unknown", [skill()])).toBeNull();
    expect(expandSkill(skill(), "focus on tests")).toBe("Review this change.\n\nfocus on tests");
    expect(expandSkill(skill({ body: "Always do {{request}} now." }), "the thing")).toBe(
      "Always do the thing now.",
    );
  });

  it("caps rules and prefixes them only when present", () => {
    const preamble = rulesPreamble("be terse");
    expect(preamble).toContain('<repository-rules path="AGENTS.md">');
    expect(withRules("be terse", "do it")).toBe(`${preamble}\n\ndo it`);
    expect(withRules("", "do it")).toBe("do it");
    const capped = rulesPreamble("x".repeat(MAX_RULES_CHARS + 10));
    expect(capped).toContain("rules truncated");
  });

  it("reads the MCP registry without inventing servers", () => {
    expect(
      parseMcpServers(
        JSON.stringify({
          mcpServers: {
            codedon: { command: "codedon-mcp", args: ["--port", "1"] },
            remote: { url: "https://example.test/mcp" },
          },
        }),
      ),
    ).toEqual([
      { name: "codedon", detail: "codedon-mcp --port 1" },
      { name: "remote", detail: "https://example.test/mcp" },
    ]);
    expect(parseMcpServers("not json")).toEqual([]);
    expect(parseMcpServers(JSON.stringify({ servers: {} }))).toEqual([]);
  });
});
