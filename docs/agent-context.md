# Agent context: rules, skills and MCP registry

The Agents **Context** tab manages three ordinary workspace artifacts. No contract route was added;
it uses the existing trusted-file list/read/write/delete commands.

## Repository rules — `AGENTS.md`

- The panel reads `AGENTS.md` at the workspace root and offers an editor.
- The **Include these rules in agent prompts** switch is on by default. While on, every prompt the
  composer sends is prefixed with a capped `<repository-rules path="AGENTS.md">` block.
- The rules are part of the prompt text, so the engine's prompt digest and turn evidence reflect
  them. They are not a hidden system instruction.
- The block is capped at 16,000 characters and says when it was truncated.

## Skills — `.agents/skills/*.md`

- One Markdown file per skill. Frontmatter fields `name` and `description` are optional; the first
  heading is the fallback name.
- In the composer, a prompt that starts with `/slug` expands to the skill body. `{{request}}` is
  replaced by the text after the command; without it, the request is appended.
- The Context tab can create, edit and delete skill files. The default template explains the
  `{{request}}` marker.
- Skills are just files: commit them with the repository to share them.

## MCP registry — `.mcp.json` (read-only)

- The Context tab reads `.mcp.json` and lists each `mcpServers` entry with its command or URL.
- Wiring a CLI's own MCP file remains the Changes tab's job. This view never writes or launches an
  MCP server.

## Limits

- Rules and skills are not sandboxed from the agent: the prompt is text the adapter can ignore.
- Only workspace files are read; there is no global/user skill directory in this revision.
- `/skill` matching is exact and only at the start of the composer text.
