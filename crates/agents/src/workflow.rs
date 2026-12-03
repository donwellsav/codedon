//! The terminal-agent workflow layer (phase B8.8): presets, MCP wiring, the config writer, adapter
//! install pins and the receipt-bridge draft.
//!
//! This module is deliberately **pure**: it renders strings, decides target paths and builds argv.
//! It never spawns a process, never reads or writes a file and never talks to the network, so the
//! rules are table-driven unit tests (the same split the crate uses for the queue and policy
//! machines). The engine is the composition root that resolves a trusted root, does the atomic
//! write (with a `.bak-<UTC stamp>` copy), runs the pinned npm install behind its own bounded
//! command and projects these values onto `/v1/agents/*`.
//!
//! The preset table is the old product's documented terminal-launch contract (`agents.md`
//! §"Presets and detection", §"MCP wiring matrix", §"Per-agent setup"), reproduced here as data:
//!
//! * `command` is the **interactive CLI**, not the ACP adapter. An agent session started from a
//!   preset is a real terminal session (the PTY is the supervisor); the ACP surface is separate.
//! * `mcp` says where that CLI documents its MCP configuration. A project scope means the engine
//!   may write that fixed file inside the trusted root; `global` means the snippet is returned and
//!   **nothing is written** (the engine never edits a home-directory config).
//! * `resume` only exists where the CLI documents it. Every other preset offers **Relaunch** with
//!   the reason; no flag is invented.
//!
//! Honesty rules encoded here rather than in the UI:
//!
//! 1. A missing CLI is a listed row with `detected:false`; it is never omitted and never guessed.
//! 2. aider has no MCP client, so its `mcp.supported` is `false` and `config_target` is `None`.
//! 3. The policy → flag mapping uses the CLIs' own documented spellings; it is a launch hint, not
//!    a sandbox claim (the terminal launch is not contained).
//! 4. A receipt draft is a draft: `verified:false`, a status of `draft`, and the output's SHA-256
//!    over the **bounded** captured bytes. It is never painted as a verified receipt.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The largest existing config file the writer will merge into (the reference product's cap).
pub const MAX_CONFIG_BYTES: usize = 128 * 1024;

/// The most captured output a receipt draft hashes (the rest is reported, not silently cut).
pub const MAX_DRAFT_OUTPUT_BYTES: usize = 1024 * 1024;

/// One terminal preset: the interactive CLI a tab launches (never the ACP adapter).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preset {
    /// The stable id (`claude`, `codex`, `opencode`, `gemini`, `aider`, `cursor-agent`, `omp`,
    /// `custom`).
    pub id: String,
    /// The display name.
    pub name: String,
    /// The program looked up on `PATH`.
    pub program: String,
    /// The default argv after the program (empty: these CLIs are interactive TUIs).
    pub args_default: Vec<String>,
    /// The preset is a TUI an agent can drive; every preset is today.
    pub tui: bool,
    /// Where the CLI documents its MCP configuration.
    pub mcp: McpRule,
    /// How the CLI documents a resume, when it does.
    pub resume: ResumeRule,
    /// The documentation link shown in the launch dialog.
    pub docs: String,
}

/// The MCP configuration rule for one preset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpRule {
    /// The CLI documents an MCP client (aider does not).
    pub supported: bool,
    /// The configuration form (`json_mcp_servers`, `opencode_json`, `toml`, `none`, `generic`).
    pub kind: String,
    /// `project`, `global`, `none` or `generic`.
    pub scope: String,
    /// The project-relative file written at project scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The user-level file, shown as a snippet and never written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_file: Option<String>,
    /// The launch-time injection flags, when the CLI documents one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub launch_args: Vec<String>,
    /// Why the rule is what it is (shown verbatim).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// The documented resume path for one preset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResumeRule {
    /// `flag`, `subcommand` or `none`.
    pub mode: String,
    /// The argv a resume appends (empty when unsupported).
    pub argv: Vec<String>,
    /// The sentence shown when no resume exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl Preset {
    /// The program-plus-args argv a fresh launch uses (before policy/MCP flags).
    #[must_use]
    pub fn launch_base(&self) -> Vec<String> {
        std::iter::once(self.program.clone())
            .chain(self.args_default.iter().cloned())
            .collect()
    }

    /// The project-relative config file this preset writes, when it has one.
    #[must_use]
    pub fn config_file(&self) -> Option<&str> {
        self.mcp.file.as_deref()
    }
}

fn preset(
    id: &str,
    name: &str,
    program: &str,
    mcp: McpRule,
    resume: ResumeRule,
    docs: &str,
) -> Preset {
    Preset {
        id: id.to_string(),
        name: name.to_string(),
        program: program.to_string(),
        args_default: Vec::new(),
        tui: true,
        mcp,
        resume,
        docs: docs.to_string(),
    }
}

fn json_mcp(
    file: Option<&str>,
    global: Option<&str>,
    launch: &[&str],
    note: Option<&str>,
) -> McpRule {
    McpRule {
        supported: true,
        kind: "json_mcp_servers".to_string(),
        scope: if file.is_some() { "project" } else { "global" }.to_string(),
        file: file.map(str::to_string),
        global_file: global.map(str::to_string),
        launch_args: launch.iter().map(|value| (*value).to_string()).collect(),
        note: note.map(str::to_string),
    }
}

fn no_mcp(note: &str) -> McpRule {
    McpRule {
        supported: false,
        kind: "none".to_string(),
        scope: "none".to_string(),
        file: None,
        global_file: None,
        launch_args: Vec::new(),
        note: Some(note.to_string()),
    }
}

fn resume_flag(argv: &[&str]) -> ResumeRule {
    ResumeRule {
        mode: "flag".to_string(),
        argv: argv.iter().map(|value| (*value).to_string()).collect(),
        reason: None,
    }
}

fn no_resume(reason: &str) -> ResumeRule {
    ResumeRule {
        mode: "none".to_string(),
        argv: Vec::new(),
        reason: Some(reason.to_string()),
    }
}

/// The eight documented presets, in the reference product's order.
///
/// This is data, not a hard-coded branch: the UI can render any row it is given, and a user
/// `harnesses.json` cannot silently add a preset (the file belongs to the ACP registry, not the
/// terminal launcher).
#[must_use]
pub fn presets() -> Vec<Preset> {
    vec![
        preset(
            "claude",
            "Claude Code",
            "claude",
            json_mcp(
                Some(".mcp.json"),
                Some("~/.claude.json"),
                &["--mcp-config"],
                Some("project .mcp.json is auto-discovered; Launch also passes --mcp-config <abs>"),
            ),
            resume_flag(&["--resume"]),
            "https://docs.anthropic.com/en/docs/claude-code",
        ),
        preset(
            "codex",
            "OpenAI Codex CLI",
            "codex",
            McpRule {
                supported: true,
                kind: "toml".to_string(),
                scope: "global".to_string(),
                file: None,
                global_file: Some("~/.codex/config.toml".to_string()),
                launch_args: Vec::new(),
                note: Some(
                    "there is no project-local Codex config; the TOML block is shown, never written"
                        .to_string(),
                ),
            },
            ResumeRule {
                mode: "subcommand".to_string(),
                argv: vec!["resume".to_string()],
                reason: None,
            },
            "https://github.com/openai/codex",
        ),
        preset(
            "opencode",
            "opencode",
            "opencode",
            McpRule {
                supported: true,
                kind: "opencode_json".to_string(),
                scope: "project".to_string(),
                file: Some("opencode.json".to_string()),
                global_file: Some("~/.config/opencode/opencode.json".to_string()),
                launch_args: Vec::new(),
                note: Some("the project opencode.json is read on start; no launch flag exists".to_string()),
            },
            resume_flag(&["--continue"]),
            "https://opencode.ai/docs/",
        ),
        preset(
            "gemini",
            "Gemini CLI",
            "gemini",
            json_mcp(
                Some(".gemini/settings.json"),
                Some("~/.gemini/settings.json"),
                &[],
                Some("settings file route; no launch-time injection is documented"),
            ),
            no_resume("Gemini CLI documents no resume flag on this build; Relaunch only"),
            "https://github.com/google-gemini/gemini-cli",
        ),
        preset(
            "aider",
            "aider",
            "aider",
            no_mcp("aider 0.86.2 has no MCP client; there is nothing to wire"),
            no_resume("aider documents no resume flag on this build; Relaunch only"),
            "https://aider.chat/",
        ),
        preset(
            "cursor-agent",
            "Cursor Agent CLI",
            "cursor-agent",
            json_mcp(
                Some(".cursor/mcp.json"),
                Some("~/.cursor/mcp.json"),
                &[],
                Some("the CLI shares the editor's project .cursor/mcp.json".to_string().as_str()),
            ),
            no_resume("Cursor Agent CLI documents no resume flag on this build; Relaunch only"),
            "https://cursor.com/cli",
        ),
        preset(
            "omp",
            "omp",
            "omp",
            McpRule {
                supported: false,
                kind: "generic".to_string(),
                scope: "generic".to_string(),
                file: None,
                global_file: None,
                launch_args: Vec::new(),
                note: Some(
                    "the omp MCP interface was not verified; use the generic snippet and omp's docs"
                        .to_string(),
                ),
            },
            no_resume("omp documents no resume flag on this build; Relaunch only"),
            "https://omp.sh/docs",
        ),
        preset(
            "custom",
            "Custom…",
            "",
            McpRule {
                supported: false,
                kind: "generic".to_string(),
                scope: "generic".to_string(),
                file: None,
                global_file: None,
                launch_args: Vec::new(),
                note: Some("no config file is guessed for a custom argv; copy the generic snippet".to_string()),
            },
            no_resume("a custom argv has no documented resume; Relaunch only"),
            "",
        ),
    ]
}

/// One preset by id.
#[must_use]
pub fn preset_by_id(id: &str) -> Option<Preset> {
    presets().into_iter().find(|preset| preset.id == id)
}

// ── MCP wiring ────────────────────────────────────────────────────────────────────────────────

/// The resolved codedon MCP server command (what the CLI should spawn).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpServer {
    /// The executable.
    pub program: String,
    /// Its arguments (`["mcp"]` for the packed binary).
    pub args: Vec<String>,
    /// The environment the server expects.
    pub env: BTreeMap<String, String>,
}

impl McpServer {
    /// The fixed name the writer merges under.
    pub const NAME: &'static str = "codedon";

    /// The argv form (program + args), used by the opencode snippet.
    #[must_use]
    pub fn argv(&self) -> Vec<String> {
        std::iter::once(self.program.clone())
            .chain(self.args.iter().cloned())
            .collect()
    }
}

/// One rendered snippet, with the file it belongs in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpSnippet {
    /// The preset the snippet is for.
    pub preset: String,
    /// `json` or `toml`.
    pub format: String,
    /// `project`, `global` or `generic`.
    pub scope: String,
    /// The file the snippet belongs in (absent for the generic form).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The exact snippet text.
    pub content: String,
    /// True when the project writer may write this file (global snippets are never written).
    pub written: bool,
}

/// Render the `{"mcpServers":{"codedon":…}}` JSON form (Claude Code, Gemini, Cursor Agent).
#[must_use]
pub fn render_json_mcp_servers(server: &McpServer) -> String {
    let mut env = serde_json::Map::new();
    for (key, value) in &server.env {
        env.insert(key.clone(), serde_json::Value::String(value.clone()));
    }
    let mut entry = serde_json::Map::new();
    entry.insert(
        "command".to_string(),
        serde_json::Value::String(server.program.clone()),
    );
    entry.insert(
        "args".to_string(),
        serde_json::Value::Array(
            server
                .args
                .iter()
                .cloned()
                .map(serde_json::Value::String)
                .collect(),
        ),
    );
    if !env.is_empty() {
        entry.insert("env".to_string(), serde_json::Value::Object(env));
    }
    let mut servers = serde_json::Map::new();
    servers.insert(
        McpServer::NAME.to_string(),
        serde_json::Value::Object(entry),
    );
    let mut root = serde_json::Map::new();
    root.insert("mcpServers".to_string(), serde_json::Value::Object(servers));
    serde_json::to_string_pretty(&serde_json::Value::Object(root)).unwrap_or_default()
}

/// Render the project `.mcp.json` form (same shape as [`render_json_mcp_servers`]).
#[must_use]
pub fn render_project_mcp_json(server: &McpServer) -> String {
    render_json_mcp_servers(server)
}

/// Render the opencode `{"mcp":{"codedon":{"type":"local",…}}}` form.
#[must_use]
pub fn render_opencode_json(server: &McpServer) -> String {
    let mut env = serde_json::Map::new();
    for (key, value) in &server.env {
        env.insert(key.clone(), serde_json::Value::String(value.clone()));
    }
    let mut entry = serde_json::Map::new();
    entry.insert(
        "type".to_string(),
        serde_json::Value::String("local".to_string()),
    );
    entry.insert(
        "command".to_string(),
        serde_json::Value::Array(
            server
                .argv()
                .into_iter()
                .map(serde_json::Value::String)
                .collect(),
        ),
    );
    if !env.is_empty() {
        entry.insert("environment".to_string(), serde_json::Value::Object(env));
    }
    let mut mcp = serde_json::Map::new();
    mcp.insert(
        McpServer::NAME.to_string(),
        serde_json::Value::Object(entry),
    );
    let mut root = serde_json::Map::new();
    root.insert("mcp".to_string(), serde_json::Value::Object(mcp));
    serde_json::to_string_pretty(&serde_json::Value::Object(root)).unwrap_or_default()
}

/// Render the Codex `[mcp_servers.codedon]` TOML block.
#[must_use]
pub fn render_codex_toml(server: &McpServer) -> String {
    let mut text = String::new();
    text.push_str("[mcp_servers.codedon]\n");
    let _ = writeln!(text, "command = {}", toml_string(&server.program));
    text.push_str("args = [");
    for (index, arg) in server.args.iter().enumerate() {
        if index > 0 {
            text.push_str(", ");
        }
        text.push_str(&toml_string(arg));
    }
    text.push_str("]\n");
    if !server.env.is_empty() {
        text.push_str("\n[mcp_servers.codedon.env]\n");
        for (key, value) in &server.env {
            let _ = writeln!(text, "{} = {}", toml_string(key), toml_string(value));
        }
    }
    text
}

fn toml_string(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('"');
    for character in value.chars() {
        match character {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            other => escaped.push(other),
        }
    }
    escaped.push('"');
    escaped
}

/// Every snippet the MCP card shows, in the reference order: per-preset project/global forms plus
/// the two generic forms.
#[must_use]
pub fn mcp_snippets(server: &McpServer) -> Vec<McpSnippet> {
    let mut snippets = Vec::new();
    for preset in presets() {
        if !preset.mcp.supported {
            continue;
        }
        let (content, format) = match preset.mcp.kind.as_str() {
            "opencode_json" => (render_opencode_json(server), "json"),
            "toml" => (render_codex_toml(server), "toml"),
            _ => (render_json_mcp_servers(server), "json"),
        };
        if let Some(file) = preset.mcp.file.clone() {
            snippets.push(McpSnippet {
                preset: preset.id.clone(),
                format: format.to_string(),
                scope: "project".to_string(),
                path: Some(file),
                content: content.clone(),
                written: true,
            });
        }
        if let Some(global) = preset.mcp.global_file.clone() {
            snippets.push(McpSnippet {
                preset: preset.id.clone(),
                format: format.to_string(),
                scope: "global".to_string(),
                path: Some(global),
                content,
                written: false,
            });
        }
    }
    snippets.push(McpSnippet {
        preset: "generic".to_string(),
        format: "json".to_string(),
        scope: "generic".to_string(),
        path: None,
        content: render_json_mcp_servers(server),
        written: false,
    });
    snippets
}

// ── the config writer ─────────────────────────────────────────────────────────────────────────

/// A refusal from the workflow layer. The engine maps each variant onto the closed wire vocabulary;
/// the crate never names a wire code.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WorkflowError {
    /// The preset does not document an MCP client (aider, omp, custom).
    #[error("`{preset}` has no documented MCP configuration: {reason}")]
    McpUnsupported {
        /// The preset id.
        preset: String,
        /// The honest reason.
        reason: String,
    },
    /// The preset's documented config is user-level only (Codex); nothing is written.
    #[error(
        "`{preset}` reads MCP configuration from {path}, which is never written; use the snippet"
    )]
    GlobalOnly {
        /// The preset id.
        preset: String,
        /// The global file.
        path: String,
    },
    /// The target path is a VCS internal or credential-shaped name.
    #[error("the config target `{path}` is refused: {reason}")]
    TargetRefused {
        /// The relative path.
        path: String,
        /// Why.
        reason: String,
    },
    /// The existing file is not valid JSON (merging would clobber unknown content).
    #[error("the existing config is not a JSON object; merging is refused: {reason}")]
    InvalidExisting {
        /// The parser's sentence.
        reason: String,
    },
    /// The existing or rendered file is over the 128 KiB cap.
    #[error("the config file is {bytes} bytes; the writer refuses more than {limit}")]
    TooLarge {
        /// The observed size.
        bytes: usize,
        /// The cap.
        limit: usize,
    },
}

/// The fixed target filenames, with their preset.
#[must_use]
pub fn config_target(preset_id: &str) -> Option<&'static str> {
    match preset_id {
        "claude" => Some(".mcp.json"),
        "opencode" => Some("opencode.json"),
        "gemini" => Some(".gemini/settings.json"),
        "cursor-agent" => Some(".cursor/mcp.json"),
        _ => None,
    }
}

/// Refuse VCS internals and credential-shaped target names before any path resolution.
pub fn check_target(relative: &str) -> Result<(), WorkflowError> {
    let path = relative.replace('\\', "/");
    if path.starts_with('/') || path.split('/').any(|part| part == "..") {
        return Err(WorkflowError::TargetRefused {
            path: path.clone(),
            reason: "the target must be a relative path inside the workspace".to_string(),
        });
    }
    for part in path.split('/') {
        if matches!(part, ".git" | ".hg" | ".svn" | ".jj") {
            return Err(WorkflowError::TargetRefused {
                path: path.clone(),
                reason: "VCS metadata is never a config target".to_string(),
            });
        }
    }
    if let Ok(root_relative) = codedon_model::RootRelativePath::parse(&path)
        && let Some(hit) = codedon_core::secret::classify_path(&root_relative, cfg!(windows))
    {
        return Err(WorkflowError::TargetRefused {
            path: path.clone(),
            reason: format!("credential-shaped filename (rule {})", hit.rule),
        });
    }
    Ok(())
}

/// The deterministic backup name beside a target (`opencode.json.bak-20261202T120000Z`).
#[must_use]
pub fn backup_name(target: &str, utc_stamp: &str) -> String {
    format!("{target}.bak-{utc_stamp}")
}

/// One merge result: the exact bytes to write and whether an existing file was changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedConfig {
    /// The file content (pretty JSON).
    pub content: String,
    /// True when an existing file was read and its bytes are preserved (plus the codedon entry).
    pub merged: bool,
    /// True when the codedon entry itself already matched (a no-op write is still reported).
    pub unchanged: bool,
}

/// Merge the codedon MCP entry into an existing project config.
///
/// Only the two documented project shapes are accepted: the generic `mcpServers` object
/// (Claude/Gemini/Cursor) and opencode's `mcp` object. Unknown top-level keys and unknown server
/// entries are preserved verbatim; an unparseable file is refused rather than replaced.
pub fn merge_project_config(
    preset_id: &str,
    existing: Option<&str>,
    server: &McpServer,
) -> Result<MergedConfig, WorkflowError> {
    let preset = preset_by_id(preset_id).ok_or_else(|| WorkflowError::McpUnsupported {
        preset: preset_id.to_string(),
        reason: "no such preset".to_string(),
    })?;
    if !preset.mcp.supported {
        return Err(WorkflowError::McpUnsupported {
            preset: preset_id.to_string(),
            reason: preset
                .mcp
                .note
                .clone()
                .unwrap_or_else(|| "no MCP client".to_string()),
        });
    }
    if preset.mcp.file.is_none() {
        return Err(WorkflowError::GlobalOnly {
            preset: preset_id.to_string(),
            path: preset.mcp.global_file.unwrap_or_default(),
        });
    }
    let Some(existing_text) = existing else {
        let content = render_for_preset(preset_id, server);
        ensure_size(content.len())?;
        return Ok(MergedConfig {
            content,
            merged: false,
            unchanged: false,
        });
    };
    if existing_text.len() > MAX_CONFIG_BYTES {
        return Err(WorkflowError::TooLarge {
            bytes: existing_text.len(),
            limit: MAX_CONFIG_BYTES,
        });
    }
    let mut root: serde_json::Value =
        serde_json::from_str(existing_text).map_err(|error| WorkflowError::InvalidExisting {
            reason: error.to_string(),
        })?;
    let Some(object) = root.as_object_mut() else {
        return Err(WorkflowError::InvalidExisting {
            reason: "the file is a JSON value, not an object".to_string(),
        });
    };
    let (section, entry) = if preset_id == "opencode" {
        ("mcp", opencode_entry(server))
    } else {
        ("mcpServers", mcp_servers_entry(server))
    };
    let block = object
        .entry(section.to_string())
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    let Some(servers) = block.as_object_mut() else {
        return Err(WorkflowError::InvalidExisting {
            reason: format!("`{section}` exists but is not an object"),
        });
    };
    let unchanged = servers.get(McpServer::NAME) == Some(&entry);
    servers.insert(McpServer::NAME.to_string(), entry);
    let content =
        serde_json::to_string_pretty(&root).map_err(|error| WorkflowError::InvalidExisting {
            reason: error.to_string(),
        })?;
    ensure_size(content.len())?;
    Ok(MergedConfig {
        content,
        merged: true,
        unchanged,
    })
}

fn ensure_size(bytes: usize) -> Result<(), WorkflowError> {
    if bytes > MAX_CONFIG_BYTES {
        return Err(WorkflowError::TooLarge {
            bytes,
            limit: MAX_CONFIG_BYTES,
        });
    }
    Ok(())
}

fn render_for_preset(preset_id: &str, server: &McpServer) -> String {
    if preset_id == "opencode" {
        render_opencode_json(server)
    } else {
        render_json_mcp_servers(server)
    }
}

fn mcp_servers_entry(server: &McpServer) -> serde_json::Value {
    let mut entry = serde_json::Map::new();
    entry.insert(
        "command".to_string(),
        serde_json::Value::String(server.program.clone()),
    );
    entry.insert(
        "args".to_string(),
        serde_json::Value::Array(
            server
                .args
                .iter()
                .cloned()
                .map(serde_json::Value::String)
                .collect(),
        ),
    );
    if !server.env.is_empty() {
        let mut env = serde_json::Map::new();
        for (key, value) in &server.env {
            env.insert(key.clone(), serde_json::Value::String(value.clone()));
        }
        entry.insert("env".to_string(), serde_json::Value::Object(env));
    }
    serde_json::Value::Object(entry)
}

fn opencode_entry(server: &McpServer) -> serde_json::Value {
    let mut entry = serde_json::Map::new();
    entry.insert(
        "type".to_string(),
        serde_json::Value::String("local".to_string()),
    );
    entry.insert(
        "command".to_string(),
        serde_json::Value::Array(
            server
                .argv()
                .into_iter()
                .map(serde_json::Value::String)
                .collect(),
        ),
    );
    if !server.env.is_empty() {
        let mut env = serde_json::Map::new();
        for (key, value) in &server.env {
            env.insert(key.clone(), serde_json::Value::String(value.clone()));
        }
        entry.insert("environment".to_string(), serde_json::Value::Object(env));
    }
    serde_json::Value::Object(entry)
}

// ── launch argv ───────────────────────────────────────────────────────────────────────────────

/// The terminal-launch policy names (the engine's `AgentPolicy` values, as strings so this module
/// stays independent of the wire contract).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchPolicy {
    /// Read-only.
    ReadOnly,
    /// Writes inside the workspace.
    WorkspaceWrite,
    /// Full local access.
    Full,
}

impl LaunchPolicy {
    /// Parse the policy string used by the wire/MCP surface.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "read-only" => Some(Self::ReadOnly),
            "workspace-write" => Some(Self::WorkspaceWrite),
            "full" => Some(Self::Full),
            _ => None,
        }
    }
}

/// The CLI's own documented policy flags.
///
/// Claude Code documents `--permission-mode <plan|acceptEdits|bypassPermissions>`; Codex documents
/// `--sandbox <read-only|workspace-write|danger-full-access>` plus `--ask-for-approval
/// <untrusted|on-request|never>`. Every other preset gets no invented flag. This is a **launch
/// hint**: the terminal process is not contained by it, as the launch dialog says.
#[must_use]
pub fn policy_args(preset_id: &str, policy: LaunchPolicy) -> Vec<String> {
    match (preset_id, policy) {
        ("claude", LaunchPolicy::ReadOnly) => {
            vec!["--permission-mode".to_string(), "plan".to_string()]
        }
        ("claude", LaunchPolicy::WorkspaceWrite) => {
            vec!["--permission-mode".to_string(), "acceptEdits".to_string()]
        }
        ("claude", LaunchPolicy::Full) => vec![
            "--permission-mode".to_string(),
            "bypassPermissions".to_string(),
        ],
        ("codex", LaunchPolicy::ReadOnly) => vec![
            "--sandbox".to_string(),
            "read-only".to_string(),
            "--ask-for-approval".to_string(),
            "on-request".to_string(),
        ],
        ("codex", LaunchPolicy::WorkspaceWrite) => vec![
            "--sandbox".to_string(),
            "workspace-write".to_string(),
            "--ask-for-approval".to_string(),
            "on-request".to_string(),
        ],
        ("codex", LaunchPolicy::Full) => vec![
            "--sandbox".to_string(),
            "danger-full-access".to_string(),
            "--ask-for-approval".to_string(),
            "never".to_string(),
        ],
        _ => Vec::new(),
    }
}

/// The exact fresh-launch argv the panel shows and runs: program, default args, and the documented
/// MCP injection **only** when the preset documents a launch flag *and* the caller has verified the
/// project config file is wired.
///
/// This is the launcher's form of [`launch_argv`] without the policy flags: the launcher has no
/// policy control, so it must not invent one. A preset with no documented `launch_args` (every CLI
/// except Claude Code) is unchanged even when a project MCP file exists — those CLIs read their own
/// config and no flag is documented for them.
#[must_use]
pub fn launch_with_mcp(preset_id: &str, mcp_config: Option<&Path>) -> Option<Vec<String>> {
    let preset = preset_by_id(preset_id)?;
    if preset.id == "custom" {
        return None;
    }
    let mut argv = preset.launch_base();
    if let Some(path) = mcp_config {
        for flag in &preset.mcp.launch_args {
            argv.push(flag.clone());
            argv.push(path.to_string_lossy().to_string());
        }
    }
    Some(argv)
}

/// The argv a preset launch uses: program, default args, the documented MCP injection (only when a
/// project config file actually exists) and the policy flags.
///
/// The MCP configuration file must be **absolute** for the injection flags that take a path; the
/// engine resolves it inside the trusted root. A `None` file means the CLI reads its own config.
#[must_use]
pub fn launch_argv(
    preset_id: &str,
    policy: LaunchPolicy,
    mcp_config: Option<&Path>,
) -> Option<Vec<String>> {
    let mut argv = launch_with_mcp(preset_id, mcp_config)?;
    argv.extend(policy_args(preset_id, policy));
    Some(argv)
}

/// The documented resume argv, when the preset has one.
#[must_use]
pub fn resume_argv(preset_id: &str) -> Option<Vec<String>> {
    let preset = preset_by_id(preset_id)?;
    match preset.resume.mode.as_str() {
        "none" => None,
        _ => Some(preset.resume.argv.clone()),
    }
}

// ── adapter install ───────────────────────────────────────────────────────────────────────────

/// One pinned ACP adapter the engine can install with npm.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdapterPin {
    /// The adapter id (`claude-code-acp`, `codex-acp`).
    pub id: String,
    /// The display name.
    pub name: String,
    /// The npm package.
    pub package: String,
    /// The exact pin (`@zed-industries/claude-code-acp@0.16.2`).
    pub pin: String,
    /// The binary the package installs.
    pub bin: String,
    /// The install hint.
    pub install_hint: String,
    /// The documentation link.
    pub docs: String,
}

/// The pinned adapters (the reference product's two npm packages).
#[must_use]
pub fn adapter_pins() -> Vec<AdapterPin> {
    vec![
        AdapterPin {
            id: "claude-code-acp".to_string(),
            name: "Claude Code ACP".to_string(),
            package: "@zed-industries/claude-code-acp".to_string(),
            pin: "@zed-industries/claude-code-acp@0.16.2".to_string(),
            bin: if cfg!(windows) {
                "claude-code-acp.cmd".to_string()
            } else {
                "claude-code-acp".to_string()
            },
            install_hint: "npm i -D @zed-industries/claude-code-acp@0.16.2".to_string(),
            docs: "https://github.com/zed-industries/claude-code-acp".to_string(),
        },
        AdapterPin {
            id: "codex-acp".to_string(),
            name: "Codex ACP".to_string(),
            package: "@zed-industries/codex-acp".to_string(),
            pin: "@zed-industries/codex-acp@0.16.0".to_string(),
            bin: if cfg!(windows) {
                "codex-acp.cmd".to_string()
            } else {
                "codex-acp".to_string()
            },
            install_hint: "npm i -D @zed-industries/codex-acp@0.16.0".to_string(),
            docs: "https://github.com/zed-industries/codex-acp".to_string(),
        },
    ]
}

/// One pinned adapter by id.
#[must_use]
pub fn adapter_by_id(id: &str) -> Option<AdapterPin> {
    adapter_pins().into_iter().find(|pin| pin.id == id)
}

/// The pinned npm argv: `npm install --prefix <dir> --no-audit --no-fund --save-exact <pin>`.
///
/// `program` is the resolved npm executable (`CODEDON_NPM`'s contents in tests), so the engine can
/// spawn exactly this argv and nothing else.
#[must_use]
pub fn install_argv(program: &str, prefix: &Path, pin: &AdapterPin) -> Vec<String> {
    vec![
        program.to_string(),
        "install".to_string(),
        "--prefix".to_string(),
        prefix.to_string_lossy().to_string(),
        "--no-audit".to_string(),
        "--no-fund".to_string(),
        "--save-exact".to_string(),
        pin.pin.clone(),
    ]
}

/// The installed binary path under an install prefix (`<prefix>/node_modules/.bin/<bin>`).
#[must_use]
pub fn install_bin(prefix: &Path, pin: &AdapterPin) -> std::path::PathBuf {
    prefix.join("node_modules").join(".bin").join(&pin.bin)
}

// ── receipt bridge ──────────────────────────────────────────────────────────────────────────

/// The evidence draft an exited terminal agent tab can hand to the Receipts surface.
///
/// It is explicitly a **draft** (`status:"draft"`, `verified:false`): a terminal command and its
/// captured output are facts, but they are not a receipt and nothing here claims verification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptDraft {
    /// Always `draft`.
    pub status: String,
    /// Always false: the draft is never painted as verified.
    pub verified: bool,
    /// The launched command line as the tab recorded it.
    pub command: String,
    /// The working directory.
    pub cwd: String,
    /// The process exit code.
    pub exit_code: i32,
    /// SHA-256 of the captured output bytes.
    pub output_sha256: String,
    /// The captured byte count.
    pub output_bytes: u64,
    /// True when the capture was cut at the draft cap.
    pub output_truncated: bool,
    /// When the session started (RFC 3339), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// When the session ended (RFC 3339), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    /// The fixed note the UI shows.
    pub note: String,
}

/// Build the receipt draft from the facts a terminal tab has.
#[must_use]
pub fn receipt_draft(
    command: &str,
    cwd: &str,
    exit_code: i32,
    output: &[u8],
    started_at: Option<&str>,
    ended_at: Option<&str>,
) -> ReceiptDraft {
    let bounded = &output[..output.len().min(MAX_DRAFT_OUTPUT_BYTES)];
    let mut hasher = Sha256::new();
    hasher.update(bounded);
    let digest = hex::encode(hasher.finalize());
    ReceiptDraft {
        status: "draft".to_string(),
        verified: false,
        command: command.to_string(),
        cwd: cwd.to_string(),
        exit_code,
        output_sha256: digest,
        output_bytes: bounded.len() as u64,
        output_truncated: output.len() > MAX_DRAFT_OUTPUT_BYTES,
        started_at: started_at.map(str::to_string),
        ended_at: ended_at.map(str::to_string),
        note: "a terminal session's command, cwd, exit code and captured-output SHA-256 are \
               facts; this draft is not a receipt and nothing verifies it"
            .to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server() -> McpServer {
        McpServer {
            program: "C:/codedon/codedon-tools.exe".to_string(),
            args: vec!["mcp".to_string()],
            env: [(
                "SCRAP_STUDIO_WORKSPACE".to_string(),
                "C:/Users/test/codedon".to_string(),
            )]
            .into_iter()
            .collect(),
        }
    }

    #[test]
    fn eight_presets_in_documented_order() {
        let ids: Vec<String> = presets().into_iter().map(|preset| preset.id).collect();
        assert_eq!(
            ids,
            vec![
                "claude",
                "codex",
                "opencode",
                "gemini",
                "aider",
                "cursor-agent",
                "omp",
                "custom"
            ]
        );
    }

    #[test]
    fn every_preset_names_its_program_and_mcp_rule() {
        for preset in presets() {
            if preset.id == "custom" {
                assert!(preset.program.is_empty());
                continue;
            }
            assert!(!preset.program.is_empty(), "{} has no program", preset.id);
            assert!(
                !preset.mcp.note.as_deref().unwrap_or_default().is_empty(),
                "{} has no MCP note",
                preset.id
            );
        }
    }

    #[test]
    fn aider_has_no_mcp_client_and_no_config_target() {
        let aider = preset_by_id("aider").expect("aider");
        assert!(!aider.mcp.supported);
        assert!(aider.mcp.file.is_none());
        assert_eq!(config_target("aider"), None);
        assert_eq!(
            merge_project_config("aider", None, &server()),
            Err(WorkflowError::McpUnsupported {
                preset: "aider".to_string(),
                reason: "aider 0.86.2 has no MCP client; there is nothing to wire".to_string(),
            })
        );
    }

    #[test]
    fn codex_is_global_only_and_never_project_written() {
        let codex = preset_by_id("codex").expect("codex");
        assert_eq!(codex.mcp.scope, "global");
        assert_eq!(
            merge_project_config("codex", None, &server()),
            Err(WorkflowError::GlobalOnly {
                preset: "codex".to_string(),
                path: "~/.codex/config.toml".to_string(),
            })
        );
    }

    #[test]
    fn claude_project_config_merges_beside_other_servers() {
        let existing = r#"{
  "mcpServers": {
    "other": {"command": "other-server", "args": []}
  },
  "customTopLevel": 7
}"#;
        let merged = merge_project_config("claude", Some(existing), &server()).expect("merge");
        assert!(merged.merged);
        assert!(!merged.unchanged);
        let parsed: serde_json::Value = serde_json::from_str(&merged.content).expect("json");
        assert_eq!(parsed["customTopLevel"], 7);
        assert_eq!(parsed["mcpServers"]["other"]["command"], "other-server");
        assert_eq!(
            parsed["mcpServers"]["codedon"]["command"],
            "C:/codedon/codedon-tools.exe"
        );
        assert_eq!(
            parsed["mcpServers"]["codedon"]["args"][0],
            serde_json::Value::String("mcp".to_string())
        );
        assert_eq!(
            parsed["mcpServers"]["codedon"]["env"]["SCRAP_STUDIO_WORKSPACE"],
            "C:/Users/test/codedon"
        );
    }

    #[test]
    fn merging_the_same_entry_twice_is_unchanged_but_reported() {
        let first = merge_project_config("claude", None, &server()).expect("first");
        let second =
            merge_project_config("claude", Some(&first.content), &server()).expect("second");
        assert!(second.merged);
        assert!(second.unchanged);
        assert_eq!(first.content, second.content);
    }

    #[test]
    fn opencode_uses_its_own_shape_and_preserves_other_keys() {
        let existing = r#"{"$schema":"https://opencode.ai/config.json","mcp":{"other":{"type":"local","command":["x"]}}}"#;
        let merged = merge_project_config("opencode", Some(existing), &server()).expect("merge");
        let parsed: serde_json::Value = serde_json::from_str(&merged.content).expect("json");
        assert_eq!(parsed["$schema"], "https://opencode.ai/config.json");
        assert_eq!(parsed["mcp"]["other"]["type"], "local");
        assert_eq!(parsed["mcp"]["codedon"]["type"], "local");
        assert_eq!(
            parsed["mcp"]["codedon"]["command"][0],
            "C:/codedon/codedon-tools.exe"
        );
        assert_eq!(
            parsed["mcp"]["codedon"]["environment"]["SCRAP_STUDIO_WORKSPACE"],
            "C:/Users/test/codedon"
        );
    }

    #[test]
    fn gemini_and_cursor_use_mcp_servers_shape() {
        for id in ["gemini", "cursor-agent"] {
            let merged = merge_project_config(id, None, &server()).expect("fresh");
            let parsed: serde_json::Value = serde_json::from_str(&merged.content).expect("json");
            assert!(!merged.merged);
            assert_eq!(
                parsed["mcpServers"]["codedon"]["command"],
                "C:/codedon/codedon-tools.exe"
            );
        }
    }

    #[test]
    fn invalid_existing_json_is_refused_not_clobbered() {
        let failure = merge_project_config("claude", Some("{not json"), &server());
        assert!(matches!(
            failure,
            Err(WorkflowError::InvalidExisting { .. })
        ));
        let failure = merge_project_config("claude", Some("[1,2,3]"), &server());
        assert!(matches!(
            failure,
            Err(WorkflowError::InvalidExisting { .. })
        ));
        let failure = merge_project_config("claude", Some(r#"{"mcpServers": 4}"#), &server());
        assert!(matches!(
            failure,
            Err(WorkflowError::InvalidExisting { .. })
        ));
    }

    #[test]
    fn oversized_existing_config_is_refused() {
        let huge = format!(r#"{{"pad":"{}"}}"#, "x".repeat(MAX_CONFIG_BYTES));
        assert!(matches!(
            merge_project_config("claude", Some(&huge), &server()),
            Err(WorkflowError::TooLarge { .. })
        ));
    }

    #[test]
    fn vcs_and_secret_targets_are_refused() {
        for path in [".git/config", ".hg/hgrc", "sub/.svn/x"] {
            assert!(matches!(
                check_target(path),
                Err(WorkflowError::TargetRefused { .. })
            ));
        }
        assert!(matches!(
            check_target(".env"),
            Err(WorkflowError::TargetRefused { .. })
        ));
        assert!(matches!(
            check_target("../outside.json"),
            Err(WorkflowError::TargetRefused { .. })
        ));
        assert!(check_target(".mcp.json").is_ok());
        assert!(check_target(".gemini/settings.json").is_ok());
    }

    #[test]
    fn backup_name_is_deterministic_and_beside_the_target() {
        assert_eq!(
            backup_name("opencode.json", "20261202T120000Z"),
            "opencode.json.bak-20261202T120000Z"
        );
        assert_eq!(
            backup_name(".gemini/settings.json", "20261202T120000Z"),
            ".gemini/settings.json.bak-20261202T120000Z"
        );
    }

    #[test]
    fn policy_flags_are_the_clis_own_documented_spellings() {
        assert_eq!(
            policy_args("claude", LaunchPolicy::ReadOnly),
            vec!["--permission-mode", "plan"]
        );
        assert_eq!(
            policy_args("codex", LaunchPolicy::Full),
            vec![
                "--sandbox",
                "danger-full-access",
                "--ask-for-approval",
                "never"
            ]
        );
        assert!(policy_args("gemini", LaunchPolicy::Full).is_empty());
        assert!(policy_args("custom", LaunchPolicy::Full).is_empty());
    }

    #[test]
    fn launch_argv_injects_mcp_only_when_a_config_file_exists() {
        let path = Path::new("C:/ws/.mcp.json");
        let argv = launch_argv("claude", LaunchPolicy::WorkspaceWrite, Some(path)).expect("argv");
        assert_eq!(
            argv,
            vec![
                "claude",
                "--mcp-config",
                "C:/ws/.mcp.json",
                "--permission-mode",
                "acceptEdits"
            ]
        );
        let plain = launch_argv("claude", LaunchPolicy::WorkspaceWrite, None).expect("argv");
        assert_eq!(plain, vec!["claude", "--permission-mode", "acceptEdits"]);
        let codex = launch_argv("codex", LaunchPolicy::Full, Some(path)).expect("argv");
        assert_eq!(codex[0], "codex");
        assert!(!codex.contains(&"--mcp-config".to_string()));
        assert_eq!(launch_argv("custom", LaunchPolicy::Full, None), None);
        assert_eq!(launch_argv("nope", LaunchPolicy::Full, None), None);
    }

    #[test]
    fn launch_with_mcp_is_the_launcher_form_without_policy_flags() {
        let path = Path::new("C:/ws/.mcp.json");
        assert_eq!(
            launch_with_mcp("claude", Some(path)),
            Some(vec![
                "claude".to_string(),
                "--mcp-config".to_string(),
                "C:/ws/.mcp.json".to_string(),
            ])
        );
        assert_eq!(
            launch_with_mcp("claude", None),
            Some(vec!["claude".to_string()])
        );
        // Only the preset whose CLI documents a launch flag gets one; a config file alone is not
        // enough to invent a flag for the others.
        for id in [
            "codex",
            "opencode",
            "gemini",
            "aider",
            "cursor-agent",
            "omp",
        ] {
            let argv = launch_with_mcp(id, Some(path)).expect("argv");
            assert!(
                !argv.contains(&"--mcp-config".to_string()),
                "{id} invented a flag"
            );
        }
        assert_eq!(launch_with_mcp("custom", Some(path)), None);
        assert_eq!(launch_with_mcp("nope", Some(path)), None);
    }

    #[test]
    fn resume_only_where_documented() {
        assert_eq!(resume_argv("claude"), Some(vec!["--resume".to_string()]));
        assert_eq!(resume_argv("codex"), Some(vec!["resume".to_string()]));
        assert_eq!(
            resume_argv("opencode"),
            Some(vec!["--continue".to_string()])
        );
        assert_eq!(resume_argv("gemini"), None);
        assert_eq!(resume_argv("aider"), None);
        assert_eq!(resume_argv("custom"), None);
    }

    #[test]
    fn snippets_cover_project_global_and_generic_forms() {
        let snippets = mcp_snippets(&server());
        let project: Vec<&str> = snippets
            .iter()
            .filter(|snippet| snippet.scope == "project")
            .map(|snippet| snippet.preset.as_str())
            .collect();
        assert_eq!(
            project,
            vec!["claude", "opencode", "gemini", "cursor-agent"]
        );
        assert!(snippets.iter().any(|snippet| snippet.scope == "generic"));
        let codex = snippets
            .iter()
            .find(|snippet| snippet.preset == "codex")
            .expect("codex snippet");
        assert_eq!(codex.format, "toml");
        assert!(codex.content.contains("[mcp_servers.codedon]"));
        assert!(
            codex
                .content
                .contains("command = \"C:/codedon/codedon-tools.exe\"")
        );
        assert!(!codex.written);
    }

    #[test]
    fn toml_string_escapes_quotes_and_backslashes() {
        let rendered = render_codex_toml(&McpServer {
            program: r#"C:\a "b"\codedon.exe"#.to_string(),
            args: vec![],
            env: BTreeMap::new(),
        });
        assert!(
            rendered.contains(r#"command = "C:\\a \"b\"\\codedon.exe""#),
            "{rendered}"
        );
    }

    #[test]
    fn adapter_pins_are_exact_and_install_argv_is_argv_only() {
        let pins = adapter_pins();
        assert_eq!(pins.len(), 2);
        let claude = adapter_by_id("claude-code-acp").expect("pin");
        assert_eq!(claude.pin, "@zed-industries/claude-code-acp@0.16.2");
        let argv = install_argv("npm", Path::new("C:/ws/tools/acp"), &claude);
        assert_eq!(
            argv,
            vec![
                "npm",
                "install",
                "--prefix",
                "C:/ws/tools/acp",
                "--no-audit",
                "--no-fund",
                "--save-exact",
                "@zed-industries/claude-code-acp@0.16.2"
            ]
        );
        assert!(
            install_bin(Path::new("C:/ws/tools/acp"), &claude)
                .to_string_lossy()
                .replace('\\', "/")
                .ends_with("node_modules/.bin/claude-code-acp.cmd")
                || install_bin(Path::new("C:/ws/tools/acp"), &claude)
                    .to_string_lossy()
                    .replace('\\', "/")
                    .ends_with("node_modules/.bin/claude-code-acp")
        );
    }

    #[test]
    fn receipt_draft_is_a_draft_with_the_captured_digest() {
        let draft = receipt_draft(
            "claude --resume",
            "C:/ws",
            3,
            b"agent output",
            Some("2026-12-02T12:00:00.000Z"),
            None,
        );
        assert_eq!(draft.status, "draft");
        assert!(!draft.verified);
        assert_eq!(draft.exit_code, 3);
        assert_eq!(draft.output_bytes, 12);
        assert!(!draft.output_truncated);
        assert_eq!(draft.output_sha256.len(), 64);
        assert!(draft.note.contains("not a receipt"));
    }

    #[test]
    fn receipt_draft_bounds_large_output() {
        let draft = receipt_draft(
            "x",
            "C:/ws",
            0,
            &vec![b'a'; MAX_DRAFT_OUTPUT_BYTES + 10],
            None,
            None,
        );
        assert!(draft.output_truncated);
        assert_eq!(draft.output_bytes as usize, MAX_DRAFT_OUTPUT_BYTES);
    }
}
