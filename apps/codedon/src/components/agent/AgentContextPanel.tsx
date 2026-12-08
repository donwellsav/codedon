/**
 * The Context tab: repository rules (AGENTS.md), reusable skills (`.agents/skills/*.md`) and a
 * read-only view of the project `.mcp.json` server registry.
 *
 * Files are ordinary trusted-workspace documents read/written through the existing file commands.
 * Nothing here spawns a process or changes agent configuration behind the user's back.
 */
import { useEffect, useState } from "react";
import type { JSX } from "react";

import {
  MCP_PROJECT_PATH,
  RULES_PATH,
  SKILLS_DIR,
  skillPath,
  skillSlug,
  skillTemplate,
  type McpServerSummary,
  type RulesFile,
  type SkillFile,
} from "../../lib/agent/contextFiles";
import { useCommandClient } from "../useShell";

export interface AgentContextPanelProps {
  workspaceId: string | undefined;
  rules: RulesFile;
  rulesEnabled: boolean;
  skills: SkillFile[];
  mcpServers: McpServerSummary[];
  onRulesEnabled: (enabled: boolean) => void;
  onReload: () => void;
}

/** The Context tab. */
export function AgentContextPanel({
  workspaceId,
  rules,
  rulesEnabled,
  skills,
  mcpServers,
  onRulesEnabled,
  onReload,
}: AgentContextPanelProps): JSX.Element {
  const client = useCommandClient();
  const [rulesDraft, setRulesDraft] = useState(rules.content);
  const [selected, setSelected] = useState<string | null>(skills[0]?.slug ?? null);
  const [skillDraft, setSkillDraft] = useState<SkillFile | null>(skills[0] ?? null);
  const [newSkill, setNewSkill] = useState<{ slug: string; name: string; description: string }>({
    slug: "",
    name: "",
    description: "",
  });
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setRulesDraft(rules.content);
  }, [rules.content]);

  useEffect(() => {
    const next = skills.find((skill) => skill.slug === selected) ?? skills[0] ?? null;
    setSkillDraft(next);
    setSelected(next?.slug ?? null);
  }, [skills, selected]);

  const run = async (action: () => Promise<void>): Promise<void> => {
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      await action();
      onReload();
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  };

  const saveRules = (): Promise<void> =>
    run(async () => {
      if (workspaceId === undefined) return;
      await client.filesWrite({
        workspace: workspaceId,
        path: RULES_PATH,
        content: rulesDraft,
        ...(rules.digest === undefined ? {} : { base_digest: rules.digest }),
        create: !rules.exists,
      });
      setMessage("Rules saved to AGENTS.md.");
    });

  const saveSkill = (): Promise<void> =>
    run(async () => {
      if (workspaceId === undefined || skillDraft === null) return;
      const slug = skillSlug(skillDraft.slug);
      if (slug === null) {
        throw new Error("A skill slug must use lowercase letters, digits and dashes.");
      }
      const isNew = !skills.some((skill) => skill.slug === slug);
      await client.filesWrite({
        workspace: workspaceId,
        path: skillPath(slug),
        content: [
          "---",
          `name: ${skillDraft.name.trim() || slug}`,
          `description: ${skillDraft.description.trim()}`,
          "---",
          "",
          skillDraft.body.trim(),
          "",
        ].join("\n"),
        create: isNew,
      });
      setSelected(slug);
      setMessage(`Skill /${slug} saved.`);
    });

  const deleteSkill = (): Promise<void> =>
    run(async () => {
      if (workspaceId === undefined || skillDraft === null) return;
      await client.filesDelete({
        workspace: workspaceId,
        path: skillPath(skillDraft.slug),
        recursive: false,
      });
      setSelected(null);
      setMessage(`Skill /${skillDraft.slug} deleted.`);
    });

  const createSkill = (): Promise<void> =>
    run(async () => {
      if (workspaceId === undefined) return;
      const slug = skillSlug(newSkill.slug);
      if (slug === null) {
        throw new Error("A skill slug must use lowercase letters, digits and dashes.");
      }
      await client.filesWrite({
        workspace: workspaceId,
        path: skillPath(slug),
        content: skillTemplate(newSkill.name.trim() || slug, newSkill.description.trim()),
        create: true,
      });
      setSelected(slug);
      setNewSkill({ slug: "", name: "", description: "" });
      setMessage(`Skill /${slug} created.`);
    });

  return (
    <section aria-label="Agent context" className="cd-agent-context-panel">
      <h2 className="cd-agent-title">Context</h2>
      <p className="cd-muted">
        Rules and skills are ordinary workspace files. A skill is a reusable slash command; rules
        are included in prompts only while the switch below is on.
      </p>
      {error === null ? null : (
        <p className="cd-agent-error" role="alert">
          {error}
        </p>
      )}
      {message === null ? null : (
        <p className="cd-muted" role="status">
          {message}
        </p>
      )}

      <section aria-label="Repository rules" className="cd-agent-context-section">
        <h3 className="cd-agent-subtitle">Repository rules — AGENTS.md</h3>
        <label className="cd-checkbox">
          <input
            type="checkbox"
            checked={rulesEnabled}
            onChange={(event) => onRulesEnabled(event.target.checked)}
          />
          <span>Include these rules in agent prompts</span>
        </label>
        <textarea
          className="cd-input"
          rows={8}
          aria-label="Repository rules"
          value={rulesDraft}
          onChange={(event) => setRulesDraft(event.target.value)}
          placeholder="Add repository-specific instructions here."
        />
        <div className="cd-agent-actions">
          <button
            type="button"
            className="cd-button cd-button-primary"
            disabled={busy || workspaceId === undefined}
            onClick={() => void saveRules()}
          >
            Save rules
          </button>
          <span className="cd-muted">
            {rules.exists ? `Loaded ${rules.path}` : "No rules file yet; Save creates it."}
          </span>
        </div>
      </section>

      <section aria-label="Skills" className="cd-agent-context-section">
        <h3 className="cd-agent-subtitle">Skills — .agents/skills</h3>
        <ul className="cd-agent-skills" aria-label="Available skills">
          {skills.map((skill) => (
            <li key={skill.slug}>
              <button
                type="button"
                className="cd-agent-skill"
                aria-pressed={skill.slug === selected}
                onClick={() => setSelected(skill.slug)}
              >
                /{skill.slug}
                {skill.description === "" ? null : (
                  <span className="cd-muted"> — {skill.description}</span>
                )}
              </button>
            </li>
          ))}
        </ul>
        {skills.length === 0 ? (
          <p className="cd-muted">
            No skills yet. Create one below or commit files under <code>{SKILLS_DIR}</code>.
          </p>
        ) : null}
        {skillDraft === null ? null : (
          <div className="cd-agent-skill-editor">
            <label className="cd-field">
              <span className="cd-field-label">Slug</span>
              <input
                className="cd-input"
                value={skillDraft.slug}
                readOnly
                aria-label="Skill slug"
              />
            </label>
            <label className="cd-field">
              <span className="cd-field-label">Name</span>
              <input
                className="cd-input"
                value={skillDraft.name}
                onChange={(event) => setSkillDraft({ ...skillDraft, name: event.target.value })}
              />
            </label>
            <label className="cd-field">
              <span className="cd-field-label">Description</span>
              <input
                className="cd-input"
                value={skillDraft.description}
                onChange={(event) =>
                  setSkillDraft({ ...skillDraft, description: event.target.value })
                }
              />
            </label>
            <label className="cd-field">
              <span className="cd-field-label">Instructions</span>
              <textarea
                className="cd-input"
                rows={7}
                value={skillDraft.body}
                onChange={(event) => setSkillDraft({ ...skillDraft, body: event.target.value })}
              />
            </label>
            <div className="cd-agent-actions">
              <button
                type="button"
                className="cd-button"
                disabled={busy}
                onClick={() => void saveSkill()}
              >
                Save skill
              </button>
              <button
                type="button"
                className="cd-button"
                disabled={busy}
                onClick={() => void deleteSkill()}
              >
                Delete skill
              </button>
            </div>
          </div>
        )}

        <h4 className="cd-agent-subtitle">New skill</h4>
        <div className="cd-agent-skill-new">
          <label className="cd-field">
            <span className="cd-field-label">Slug</span>
            <input
              className="cd-input"
              value={newSkill.slug}
              placeholder="review"
              onChange={(event) => setNewSkill({ ...newSkill, slug: event.target.value })}
            />
          </label>
          <label className="cd-field">
            <span className="cd-field-label">Name</span>
            <input
              className="cd-input"
              value={newSkill.name}
              placeholder="Review the current change"
              onChange={(event) => setNewSkill({ ...newSkill, name: event.target.value })}
            />
          </label>
          <label className="cd-field">
            <span className="cd-field-label">Description</span>
            <input
              className="cd-input"
              value={newSkill.description}
              onChange={(event) => setNewSkill({ ...newSkill, description: event.target.value })}
            />
          </label>
          <button
            type="button"
            className="cd-button"
            disabled={busy || workspaceId === undefined || newSkill.slug.trim() === ""}
            onClick={() => void createSkill()}
          >
            Create skill
          </button>
        </div>
      </section>

      <section aria-label="MCP server registry" className="cd-agent-context-section">
        <h3 className="cd-agent-subtitle">MCP servers — {MCP_PROJECT_PATH}</h3>
        <button type="button" className="cd-button" disabled={busy} onClick={onReload}>
          Refresh registry
        </button>
        {mcpServers.length === 0 ? (
          <p className="cd-muted">
            No servers in the project registry. The Changes tab writes the coding CLI's own MCP
            configuration; this view reads <code>{MCP_PROJECT_PATH}</code>.
          </p>
        ) : (
          <ul className="cd-agent-mcp-registry">
            {mcpServers.map((server) => (
              <li key={server.name}>
                <strong>{server.name}</strong>
                {server.detail === null ? null : (
                  <span className="cd-muted">
                    {" "}
                    — <code>{server.detail}</code>
                  </span>
                )}
              </li>
            ))}
          </ul>
        )}
      </section>
    </section>
  );
}
