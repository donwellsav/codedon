/**
 * Repository context files: AGENTS.md rules, `.agents/skills/*.md` reusable commands, and a
 * read-only `.mcp.json` registry view.
 *
 * These are ordinary trusted-workspace text files read through the existing files routes. Prompt
 * assembly is explicit: rules are included only while the Context tab's switch is on, and a
 * `/skill` command expands before the rules preamble.
 */

/** The repository rules file. */
export const RULES_PATH = "AGENTS.md";
/** The reusable-skill directory. */
export const SKILLS_DIR = ".agents/skills";
/** The common MCP project file read for the registry view. */
export const MCP_PROJECT_PATH = ".mcp.json";
/** The rules prompt cap (characters). */
export const MAX_RULES_CHARS = 16_000;

/** One loaded skill. */
export interface SkillFile {
  /** The slash-command name (`review`, `test-plan`). */
  slug: string;
  /** The display title. */
  name: string;
  /** A one-line description. */
  description: string;
  /** The instruction body. */
  body: string;
  /** Workspace-relative path. */
  path: string;
}

/** One MCP server from the project file. */
export interface McpServerSummary {
  name: string;
  /** The command/URL shape, or null when the entry is not recognized. */
  detail: string | null;
}

/** A loaded repository rules file. */
export interface RulesFile {
  path: string;
  content: string;
  /** The digest from the read, for a revision-guarded edit. */
  digest?: string;
  exists: boolean;
}

/** A valid slash-command slug, or null. */
export function skillSlug(value: string): string | null {
  const slug = value.trim().toLowerCase();
  return /^[a-z0-9][a-z0-9-]{0,63}$/.test(slug) ? slug : null;
}

/** `.agents/skills/<slug>.md`. */
export function skillPath(slug: string): string {
  return `${SKILLS_DIR}/${slug}.md`;
}

function frontmatter(content: string): { fields: Map<string, string>; body: string } {
  const text = content.replace(/\r\n/g, "\n");
  if (!text.startsWith("---\n")) {
    return { fields: new Map(), body: text };
  }
  const end = text.indexOf("\n---", 4);
  if (end === -1) {
    return { fields: new Map(), body: text };
  }
  const fields = new Map<string, string>();
  for (const line of text.slice(4, end).split("\n")) {
    const separator = line.indexOf(":");
    if (separator > 0) {
      fields.set(line.slice(0, separator).trim().toLowerCase(), line.slice(separator + 1).trim());
    }
  }
  return { fields, body: text.slice(end + 4).replace(/^\n+/, "") };
}

/** Parse one `.agents/skills/<slug>.md` file; invalid slugs are ignored. */
export function parseSkill(path: string, content: string): SkillFile | null {
  const match = /\/([a-z0-9][a-z0-9-]{0,63})\.md$/i.exec(path.replace(/\\/g, "/"));
  const slug = match?.[1]?.toLowerCase();
  if (slug === undefined) {
    return null;
  }
  const { fields, body } = frontmatter(content);
  const heading = /^#\s+(.+)$/m.exec(body)?.[1]?.trim();
  return {
    slug,
    name: fields.get("name") ?? heading ?? slug,
    description: fields.get("description") ?? "",
    body: body.trim(),
    path,
  };
}

/** The canonical file body for a new skill. */
export function skillTemplate(name: string, description: string): string {
  return [
    "---",
    `name: ${name}`,
    `description: ${description}`,
    "---",
    "",
    `# ${name}`,
    "",
    "Write the reusable instruction here. Use `{{request}}` for the text after the slash command.",
    "",
  ].join("\n");
}

/** Expand one skill with an optional user request. */
export function expandSkill(skill: SkillFile, request: string): string {
  const text = request.trim();
  const body = skill.body.includes("{{request}}")
    ? skill.body.replaceAll("{{request}}", text)
    : text.length === 0
      ? skill.body
      : `${skill.body}\n\nUser request: ${text}`;
  return body.trim();
}

/**
 * Recognize a `/slug` command at the start of the composer text.
 *
 * The command must occupy the first token; trailing text becomes the request. A text that merely
 * contains a slash is not a command.
 */
export function slashCommand(
  text: string,
  skills: SkillFile[],
): { skill: SkillFile; request: string } | null {
  const match = /^\/([a-z0-9][a-z0-9-]{0,63})(?:\s+([\s\S]*))?$/i.exec(text.trim());
  if (match === null) {
    return null;
  }
  const slug = match[1]!.toLowerCase();
  const skill = skills.find((candidate) => candidate.slug === slug);
  return skill === undefined ? null : { skill, request: match[2] ?? "" };
}

/** The prompt preamble for repository rules. */
export function rulesPreamble(rules: string): string {
  const text = rules.trim();
  if (text.length === 0) {
    return "";
  }
  const capped =
    text.length > MAX_RULES_CHARS
      ? `${text.slice(0, MAX_RULES_CHARS)}\n…[rules truncated at ${MAX_RULES_CHARS} characters]`
      : text;
  return `<repository-rules path="${RULES_PATH}">\n${capped}\n</repository-rules>`;
}

/** Prefix a prompt with the repository rules, when both are present. */
export function withRules(rules: string, prompt: string): string {
  const preamble = rulesPreamble(rules);
  return preamble.length === 0 ? prompt : `${preamble}\n\n${prompt}`;
}

/** Parse a project `.mcp.json` `mcpServers` map for the read-only registry view. */
export function parseMcpServers(content: string): McpServerSummary[] {
  let parsed: unknown;
  try {
    parsed = JSON.parse(content);
  } catch {
    return [];
  }
  if (typeof parsed !== "object" || parsed === null) {
    return [];
  }
  const servers = (parsed as { mcpServers?: unknown }).mcpServers;
  if (typeof servers !== "object" || servers === null) {
    return [];
  }
  return Object.entries(servers as Record<string, unknown>)
    .map(([name, value]) => {
      if (typeof value !== "object" || value === null) {
        return { name, detail: null };
      }
      const record = value as { command?: unknown; args?: unknown; url?: unknown };
      const detail =
        typeof record.url === "string"
          ? record.url
          : typeof record.command === "string"
            ? [record.command, ...(Array.isArray(record.args) ? record.args : [])]
                .filter((part): part is string => typeof part === "string")
                .join(" ")
            : null;
      return { name, detail };
    })
    .sort((left, right) => left.name.localeCompare(right.name));
}
