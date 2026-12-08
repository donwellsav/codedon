# Per-session model and reasoning selection (schema revision 48)

The start form lists a **model** and **reasoning effort** only when the harness registry entry
declares them. Selection is substituted into the adapter argv, so a choice always changes the
launched process; it is never a label that is silently ignored.

## Registry contract

A harness exposes a choice by declaring accepted values and using the placeholder in `command`:

```json
{
  "id": "custom:my-adapter",
  "kind": "acp",
  "command": ["my-adapter", "--model", "{model}", "--effort", "{reasoning_effort}"],
  "detect": ["my-adapter", "--version"],
  "capabilities": {"loadSession": true, "resume": false, "mcpConfig": true, "subagents": false},
  "models": ["fast", "smart"],
  "default_model": "fast",
  "reasoning_efforts": ["low", "high"],
  "default_reasoning_effort": "low"
}
```

- `{model}` and `{reasoning_effort}` are plain argv-element substitutions; no shell is involved.
- Omitting a declared value uses `default_model` / `default_reasoning_effort`.
- A placeholder with no default and no selected value is refused.
- Declaring `models` while the command has no `{model}` placeholder is refused; the picker is not a
  decoration.
- The built-in adapters do not declare models or efforts because their documented CLIs differ; add
  a user entry with the adapter's real flags instead of guessing.

## Behaviour

- `POST /v1/agents/sessions` accepts optional `model` and `reasoning_effort`.
- `AgentSessionView` records both values; a restart resolves the same argv.
- Invalid or undeclared choices return `agent_invalid_harness_option` (400) before anything spawns.
- The session rail/header shows the model and effort that were actually launched.
