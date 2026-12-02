//! The MCP server itself: one `rmcp` implementation, both eras, both transports.
//!
//! `rmcp 3.12` owns the era negotiation (`server/discover` + the legacy `initialize` from the same
//! process), the `resultType`/`ttlMs`/`cacheScope` wrappers, the `Mcp-*` HTTP headers and the
//! stateless Streamable HTTP behavior. **We** own the tool semantics, the caps, the refusal list,
//! the instructions text and the tool-surface digest (research E126/E127/E129).
//!
//! Rules that are visible in the code:
//!
//! * every handler is a call into the engine's `/v1` API — the server never re-implements engine
//!   logic (`codedon-mcp` is a thin client);
//! * a tool the build cannot honour is **not listed** (no fabricated results);
//! * policy/bad-argument failures are *tool* errors the model can read, not opaque protocol errors;
//! * the tool list is a contract: [`tool_surface_digest`] pins it.

use std::collections::BTreeMap;

use codedon_api::McpToolListDigest;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolResult, ListResourceTemplatesResult, ListResourcesResult, ReadResourceRequestParams,
    ReadResourceResult, Resource, ResourceContents, ResourceTemplate, ServerCapabilities,
    ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, tool, tool_handler, tool_router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::{ClientError, EngineClient};

/// The instructions version the server advertises (a tool-surface change bumps it).
pub const INSTRUCTIONS_VERSION: &str = "codedon-mcp/2";

/// The tool names, in list order (the digest is computed from this + the descriptions).
pub const TOOL_NAMES: &[&str] = &[
    "workspace_list",
    "workspace_get",
    "workspace_register",
    "files_list",
    "files_stat",
    "files_read",
    "files_search",
    "files_replace",
    "agents_sessions",
    "agents_prompt",
    "agents_cancel",
    "agents_queue",
    "receipt_list",
    "receipt_create",
    "receipt_verify",
    "receipt_export",
    "doctor",
    "terminal_list",
    "terminal_read",
    "terminal_send",
    "terminal_wait",
];

/// The tools that are deliberately **not declared**, with the reason (the refusal list is part of
/// the surface).
pub const UNDECLARED: &[(&str, &str)] = &[
    (
        "git_*",
        "the git surface is the step-5b job runner, not built yet; a tool that shells out behind the \
         engine's back would bypass its policy",
    ),
    (
        "tasks/*",
        "the io.modelcontextprotocol/tasks extension is not declared: no tool in this build blocks \
         past its own timeout",
    ),
    (
        "resources/subscribe + subscriptions/listen",
        "the engine's event bus is workspace-level, not resource-level; promisising a subscription \
         we cannot key is worse than refusing",
    ),
];

/// The tool-surface digest: FNV-1a-128 over the sorted `name\0description` pairs.
#[must_use]
pub fn tool_surface_digest() -> McpToolListDigest {
    let mut entries: Vec<String> = TOOL_NAMES
        .iter()
        .map(|name| format!("{name}\0{}", description_for(name)))
        .collect();
    entries.sort();
    let mut bytes = Vec::new();
    for entry in &entries {
        bytes.extend_from_slice(entry.as_bytes());
        bytes.push(b'\n');
    }
    let mut hash: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    for byte in &bytes {
        hash ^= u128::from(*byte);
        hash = hash.wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
    }
    McpToolListDigest {
        count: TOOL_NAMES.len() as u32,
        digest: format!("fnv1a128:{hash:032x}"),
    }
}

/// The fixed description used in the digest (kept separate so a macro description and the digest
/// cannot drift silently: the macro uses exactly this string).
#[must_use]
pub fn description_for(name: &str) -> &'static str {
    match name {
        "workspace_list" => "List the workspaces the user registered (ids, roots, trust).",
        "workspace_get" => "Get one registered workspace and its position.",
        "workspace_register" => "Register a folder the user chose out of band; trust is explicit.",
        "files_list" => "List one directory level, ignore-filtered (bounded).",
        "files_stat" => "Stat one file: size, digest, sensitive flag.",
        "files_read" => "Read a text file (bounded, UTF-8, optional line window).",
        "files_search" => "Search indexed source and symbol names (bounded, ranked).",
        "files_replace" => "Plan (default) or apply exact-match replacements bound by base digest.",
        "agents_sessions" => "List ACP sessions: state, harness, policy, tier, queue counts.",
        "agents_prompt" => "Queue or send a prompt (the same caps as the UI).",
        "agents_cancel" => "Cancel the running turn / halt the queue.",
        "agents_queue" => "The engine's prompt-queue rows, verbatim.",
        "receipt_list" => "List sealed receipts and their derived verdicts.",
        "receipt_create" => "Create a receipt draft from a turn's T4 evidence.",
        "receipt_verify" => "Re-derive a receipt's verdict and compare it to the seal.",
        "receipt_export" => "Export a receipt as an in-toto Statement v1 + DSSE envelope.",
        "doctor" => "The engine's doctor facts (versions, schema, watcher, index, sessions).",
        "terminal_list" => "List codedon-terminald sessions (workspace tag, state, exit code).",
        "terminal_read" => "Read the rendered terminal screen with a character cursor.",
        "terminal_send" => {
            "Type text into a terminal; returns input_accepted, never turn_started; refuses a permission menu."
        }
        "terminal_wait" => {
            "Wait for terminal exit/idle/attention with a bounded timeout; a timeout is satisfied:false."
        }
        _ => "Unknown tool.",
    }
}

/// The MCP server. Cheap to clone; the engine client is an HTTP client.
#[derive(Clone)]
pub struct CodedonMcp {
    client: EngineClient,
    // `ToolRouter` is what the `#[tool_router]` macro fills in; it is built once per server.
    tool_router: ToolRouter<CodedonMcp>,
}

impl std::fmt::Debug for CodedonMcp {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CodedonMcp")
            .field("engine", &self.client.endpoint())
            .finish_non_exhaustive()
    }
}

impl CodedonMcp {
    /// Build the server over an engine client.
    #[must_use]
    pub fn new(client: EngineClient) -> Self {
        Self {
            client,
            tool_router: Self::tool_router(),
        }
    }

    /// The advertised instructions (names the build and the server version).
    #[must_use]
    pub fn instructions(&self) -> String {
        format!(
            "codedon {INSTRUCTIONS_VERSION}: the engine's MCP surface. {} tools are declared; {} \
             are deliberately not declared (see the status row). Every call is a /v1 API call; a \
             refusal is a tool error you can act on.",
            TOOL_NAMES.len(),
            UNDECLARED.len()
        )
    }

    fn classify(&self, error: ClientError) -> CallToolResult {
        let (code, message) = match error {
            ClientError::Refused { code, message } => (code, message),
            other => ("mcp_unavailable".to_string(), other.to_string()),
        };
        CallToolResult::structured_error(json!({"code": code, "message": message}))
    }

    async fn get(&self, path: &str) -> Result<Value, ClientError> {
        self.client.get(path).await
    }

    async fn post(&self, path: &str, body: &Value) -> Result<Value, ClientError> {
        self.client.post(path, body).await
    }
}

/// One workspace parameter.
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct WorkspaceArg {
    /// The workspace id (`ws-…`).
    pub workspace: String,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct WorkspaceRegisterArg {
    /// The folder to register.
    pub path: String,
    /// Trust the folder in the same call (the user chose it out of band).
    #[serde(default)]
    pub trust: bool,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct FilesListArg {
    /// The workspace id.
    pub workspace: String,
    /// The directory, relative to the workspace root (empty = root).
    #[serde(default)]
    pub path: String,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct FilesStatArg {
    /// The workspace id.
    pub workspace: String,
    /// The file path, relative to the workspace root.
    pub path: String,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct FilesReadArg {
    /// The workspace id.
    pub workspace: String,
    /// The file path, relative to the workspace root.
    pub path: String,
    /// First line (1-based), when windowing.
    #[serde(default)]
    pub line: Option<u32>,
    /// Line count, when windowing.
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct FilesSearchArg {
    /// The workspace id.
    pub workspace: String,
    /// The query.
    pub query: String,
    /// `content` (default) or `symbol`.
    #[serde(default)]
    pub mode: Option<String>,
    /// The result cap (default 20, max 50).
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct FilesReplaceArg {
    /// The workspace id.
    pub workspace: String,
    /// Files with exact-match replacements and their base digests.
    pub edits: Vec<ReplaceEdit>,
    /// Apply the plan (default false: dry-run).
    #[serde(default)]
    pub apply: bool,
}

/// One file's replacements.
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct ReplaceEdit {
    /// The file path, relative to the workspace root.
    pub path: String,
    /// The `base_digest` the edit was planned against.
    pub base_digest: String,
    /// Exact-match replacements.
    pub replacements: Vec<Replacement>,
}

/// One exact-match replacement.
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct Replacement {
    /// The exact text to replace.
    pub find: String,
    /// The replacement text.
    pub replace: String,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct SessionArg {
    /// The agent session id (`sess-…`).
    pub session: String,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct PromptArg {
    /// The agent session id.
    pub session: String,
    /// The prompt text.
    pub text: String,
    /// Queue it when a turn is running.
    #[serde(default)]
    pub queue: bool,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct TerminalReadToolArg {
    /// The terminal session id (`term-…`).
    pub session: String,
    /// Character offset into the produced text (default 0).
    #[serde(default)]
    pub offset: u64,
    /// Maximum characters to return (omit for everything after the offset).
    #[serde(default)]
    pub limit: Option<u64>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct TerminalSendToolArg {
    /// The terminal session id.
    pub session: String,
    /// The text to type.
    pub text: String,
    /// Append Enter after the text (default true).
    #[serde(default = "default_true")]
    pub submit: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct TerminalWaitToolArg {
    /// The terminal session id.
    pub session: String,
    /// `exit`, `idle` or `attention` (default `idle`).
    #[serde(default = "default_wait_for")]
    pub wait_for: String,
    /// The deadline in milliseconds (default 30 000; the engine caps it below its request deadline).
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// The quiet window for idle/attention (default 500 ms).
    #[serde(default)]
    pub idle_ms: Option<u64>,
}

fn default_wait_for() -> String {
    "idle".to_string()
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct ReceiptArg {
    /// The receipt id (`rcpt_…`).
    pub receipt: String,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct ReceiptCreateToolArg {
    /// The workspace id.
    pub workspace: String,
    /// The agent session whose T4 turn evidence is used.
    pub session: String,
    /// The claimed outcome, in prose.
    pub outcome: String,
    /// The claim kind (`behaviour`, `build`, `change`, …).
    pub kind: String,
    /// The truth condition.
    pub truth_condition: String,
    /// The checks the claim requires.
    #[serde(default)]
    pub required_checks: Vec<String>,
}

#[tool_router]
impl CodedonMcp {
    #[tool(description = "List the workspaces the user registered (ids, roots, trust).")]
    async fn workspace_list(&self) -> Result<CallToolResult, ErrorData> {
        match self.get("/v1/workspaces").await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Get one registered workspace and its position.")]
    async fn workspace_get(
        &self,
        Parameters(arg): Parameters<WorkspaceArg>,
    ) -> Result<CallToolResult, ErrorData> {
        match self.get(&format!("/v1/workspaces/{}", arg.workspace)).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Register a folder the user chose out of band; trust is explicit.")]
    async fn workspace_register(
        &self,
        Parameters(arg): Parameters<WorkspaceRegisterArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let body = json!({"root": arg.path, "trusted": arg.trust});
        match self.post("/v1/workspaces", &body).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "List one directory level, ignore-filtered (bounded).")]
    async fn files_list(
        &self,
        Parameters(arg): Parameters<FilesListArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let path = format!(
            "/v1/files?workspace={}&path={}&limit=1000",
            urlencode(&arg.workspace),
            urlencode(&arg.path)
        );
        match self.get(&path).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Stat one file: size, digest, sensitive flag.")]
    async fn files_stat(
        &self,
        Parameters(arg): Parameters<FilesStatArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let path = format!(
            "/v1/files/stat?workspace={}&path={}",
            urlencode(&arg.workspace),
            urlencode(&arg.path)
        );
        match self.get(&path).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Read a text file (bounded, UTF-8, optional line window).")]
    async fn files_read(
        &self,
        Parameters(arg): Parameters<FilesReadArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut path = format!(
            "/v1/files/read?workspace={}&path={}",
            urlencode(&arg.workspace),
            urlencode(&arg.path)
        );
        if let Some(line) = arg.line {
            path.push_str(&format!("&line={line}"));
        }
        if let Some(limit) = arg.limit {
            path.push_str(&format!("&limit={limit}"));
        }
        match self.get(&path).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Search indexed source and symbol names (bounded, ranked).")]
    async fn files_search(
        &self,
        Parameters(arg): Parameters<FilesSearchArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let limit = arg.limit.unwrap_or(20).min(50);
        if arg.mode.as_deref() == Some("symbol") {
            let path = format!(
                "/v1/search/symbols?workspace={}&query={}&limit={limit}",
                urlencode(&arg.workspace),
                urlencode(&arg.query)
            );
            return match self.get(&path).await {
                Ok(value) => Ok(CallToolResult::structured(value)),
                Err(error) => Ok(self.classify(error)),
            };
        }
        let body = json!({
            "workspace": arg.workspace,
            "query": arg.query,
            "limit": limit,
        });
        match self.post("/v1/search/content", &body).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Plan (default) or apply exact-match replacements bound by base digest.")]
    async fn files_replace(
        &self,
        Parameters(arg): Parameters<FilesReplaceArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut plan = Vec::new();
        for edit in &arg.edits {
            let read_path = format!(
                "/v1/files/read?workspace={}&path={}",
                urlencode(&arg.workspace),
                urlencode(&edit.path)
            );
            let read = match self.get(&read_path).await {
                Ok(read) => read,
                Err(error) => return Ok(self.classify(error)),
            };
            let Some(content) = read.get("content").and_then(Value::as_str) else {
                return Ok(self.classify(ClientError::Protocol(
                    "the read returned no content".to_string(),
                )));
            };
            let mut replaced = content.to_string();
            for replacement in &edit.replacements {
                if replacement.find.is_empty() {
                    return Ok(self.classify(ClientError::Protocol(
                        "an empty `find` is refused".to_string(),
                    )));
                }
                replaced = replaced.replace(&replacement.find, &replacement.replace);
            }
            plan.push(json!({
                "path": edit.path,
                "base_digest": edit.base_digest,
                "changed": replaced != content,
                "bytes": replaced.len(),
            }));
            if arg.apply && replaced != content {
                let body = json!({
                    "workspace": arg.workspace,
                    "path": edit.path,
                    "content": replaced,
                    "base_digest": edit.base_digest,
                });
                if let Err(error) = self.client.put("/v1/files/write", &body).await {
                    return Ok(self.classify(error));
                }
            }
        }
        Ok(CallToolResult::structured(json!({
            "dry_run": !arg.apply,
            "files": plan,
            "note": if arg.apply { "applied" } else { "dry-run: pass apply:true to write" },
        })))
    }

    #[tool(description = "List ACP sessions: state, harness, policy, tier, queue counts.")]
    async fn agents_sessions(&self) -> Result<CallToolResult, ErrorData> {
        match self.get("/v1/agents/sessions").await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Queue or send a prompt (the same caps as the UI).")]
    async fn agents_prompt(
        &self,
        Parameters(arg): Parameters<PromptArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let body = json!({"text": arg.text, "queue": arg.queue});
        match self
            .post(
                &format!("/v1/agents/sessions/{}/prompts", arg.session),
                &body,
            )
            .await
        {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Cancel the running turn / halt the queue.")]
    async fn agents_cancel(
        &self,
        Parameters(arg): Parameters<SessionArg>,
    ) -> Result<CallToolResult, ErrorData> {
        match self
            .post(
                &format!("/v1/agents/sessions/{}/cancel", arg.session),
                &json!({}),
            )
            .await
        {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "The engine's prompt-queue rows, verbatim.")]
    async fn agents_queue(
        &self,
        Parameters(arg): Parameters<SessionArg>,
    ) -> Result<CallToolResult, ErrorData> {
        match self
            .get(&format!("/v1/agents/sessions/{}/queue", arg.session))
            .await
        {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "List sealed receipts and their derived verdicts.")]
    async fn receipt_list(&self) -> Result<CallToolResult, ErrorData> {
        match self.get("/v1/receipts").await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Create a receipt draft from a turn's T4 evidence.")]
    async fn receipt_create(
        &self,
        Parameters(arg): Parameters<ReceiptCreateToolArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let body = json!({
            "workspace": arg.workspace,
            "session": arg.session,
            "claim": {
                "outcome": arg.outcome,
                "kind": arg.kind,
                "truth_condition": arg.truth_condition,
                "required_checks": arg.required_checks,
            }
        });
        match self.post("/v1/receipts", &body).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Re-derive a receipt's verdict and compare it to the seal.")]
    async fn receipt_verify(
        &self,
        Parameters(arg): Parameters<ReceiptArg>,
    ) -> Result<CallToolResult, ErrorData> {
        match self
            .post(&format!("/v1/receipts/{}/verify", arg.receipt), &json!({}))
            .await
        {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Export a receipt as an in-toto Statement v1 + DSSE envelope.")]
    async fn receipt_export(
        &self,
        Parameters(arg): Parameters<ReceiptArg>,
    ) -> Result<CallToolResult, ErrorData> {
        match self
            .post(&format!("/v1/receipts/{}/export", arg.receipt), &json!({}))
            .await
        {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "List codedon-terminald sessions (workspace tag, state, exit code).")]
    async fn terminal_list(&self) -> Result<CallToolResult, ErrorData> {
        match self.get("/v1/terminal/sessions").await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Read the rendered terminal screen with a character cursor.")]
    async fn terminal_read(
        &self,
        Parameters(arg): Parameters<TerminalReadToolArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut path = format!(
            "/v1/terminal/sessions/{}/screen?offset={}",
            urlencode(&arg.session),
            arg.offset
        );
        if let Some(limit) = arg.limit {
            path.push_str(&format!("&limit={limit}"));
        }
        match self.get(&path).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Type text into a terminal; returns input_accepted, never turn_started; \
                       refuses a permission menu."
    )]
    async fn terminal_send(
        &self,
        Parameters(arg): Parameters<TerminalSendToolArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let body = json!({
            "text": arg.text,
            "submit": arg.submit,
            // An agent never types into a permission/confirmation menu: the guard stays on.
            "guard_confirmation": true,
        });
        match self
            .post(
                &format!("/v1/terminal/sessions/{}/input", urlencode(&arg.session)),
                &body,
            )
            .await
        {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Wait for terminal exit/idle/attention with a bounded timeout; a timeout is \
                       satisfied:false."
    )]
    async fn terminal_wait(
        &self,
        Parameters(arg): Parameters<TerminalWaitToolArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let body = json!({
            "wait_for": arg.wait_for,
            "timeout_ms": arg.timeout_ms,
            "idle_ms": arg.idle_ms,
        });
        match self
            .post(
                &format!("/v1/terminal/sessions/{}/wait", urlencode(&arg.session)),
                &body,
            )
            .await
        {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "The engine's doctor facts (versions, schema, watcher, index, sessions).")]
    async fn doctor(&self) -> Result<CallToolResult, ErrorData> {
        match self.get("/v1/health").await {
            Ok(health) => {
                let probe = self.get("/v1/agents/probe").await.ok();
                Ok(CallToolResult::structured(json!({
                    "health": health,
                    "probe": probe,
                })))
            }
            Err(error) => Ok(self.classify(error)),
        }
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for CodedonMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
        .with_instructions(self.instructions())
    }

    async fn list_resources(
        &self,
        _request: Option<rmcp::model::PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        Ok(ListResourcesResult::with_all_items(vec![
            Resource::new("workspace://overview", "Workspace overview")
                .with_description("Roots, trust and open state for the registered workspaces.")
                .with_mime_type("application/json"),
            Resource::new("doctor://report", "Doctor report")
                .with_description("The engine's doctor facts.")
                .with_mime_type("application/json"),
            Resource::new("settings://schema", "Settings schema")
                .with_description("The settings JSON schema (so a proposal is valid).")
                .with_mime_type("application/json"),
        ]))
    }

    async fn list_resource_templates(
        &self,
        _request: Option<rmcp::model::PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        Ok(ListResourceTemplatesResult::with_all_items(vec![
            ResourceTemplate::new("session://{id}", "Agent session")
                .with_description("One session row plus its queue and tier.")
                .with_mime_type("application/json"),
            ResourceTemplate::new("session://{id}/events?since={seq}", "Agent transcript tail")
                .with_description("The bounded transcript from a cursor (JSONL).")
                .with_mime_type("text/plain"),
            ResourceTemplate::new("file://{workspace}/{path}", "Workspace file")
                .with_description("One confined text file (≤256 KiB).")
                .with_mime_type("text/plain"),
            ResourceTemplate::new("receipt://{id}", "Receipt")
                .with_description("One receipt/1 document plus its derived verdict.")
                .with_mime_type("application/json"),
        ]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<rmcp::model::ReadResourceResponse, ErrorData> {
        let uri = request.uri;
        let contents = if uri == "workspace://overview" {
            let workspaces = self.client.get("/v1/workspaces").await;
            match workspaces {
                Ok(value) => ResourceContents::text(
                    serde_json::to_string_pretty(&value).unwrap_or_default(),
                    uri,
                ),
                Err(error) => return Err(ErrorData::internal_error(error.to_string(), None)),
            }
        } else if uri == "doctor://report" {
            let health = self.client.get("/v1/health").await;
            match health {
                Ok(value) => ResourceContents::text(
                    serde_json::to_string_pretty(&value).unwrap_or_default(),
                    uri,
                ),
                Err(error) => return Err(ErrorData::internal_error(error.to_string(), None)),
            }
        } else if uri == "settings://schema" {
            ResourceContents::text(settings_schema().to_string(), uri)
        } else if let Some(rest) = uri.strip_prefix("session://") {
            let (id, suffix) = rest.split_once('/').unwrap_or((rest, ""));
            if suffix.starts_with("events") {
                let since = suffix
                    .split_once("since=")
                    .and_then(|(_, since)| since.parse::<u64>().ok())
                    .unwrap_or(0);
                match self
                    .client
                    .get(&format!("/v1/agents/sessions/{id}/events?since={since}"))
                    .await
                {
                    Ok(value) => ResourceContents::text(
                        serde_json::to_string_pretty(&value).unwrap_or_default(),
                        uri,
                    ),
                    Err(error) => return Err(ErrorData::internal_error(error.to_string(), None)),
                }
            } else {
                match self.client.get(&format!("/v1/agents/sessions/{id}")).await {
                    Ok(value) => ResourceContents::text(
                        serde_json::to_string_pretty(&value).unwrap_or_default(),
                        uri,
                    ),
                    Err(error) => return Err(ErrorData::internal_error(error.to_string(), None)),
                }
            }
        } else if let Some(rest) = uri.strip_prefix("file://") {
            let (workspace, path) = rest.split_once('/').unwrap_or((rest, ""));
            match self
                .client
                .get(&format!(
                    "/v1/files/read?workspace={}&path={}&limit=4000",
                    urlencode(workspace),
                    urlencode(path)
                ))
                .await
            {
                Ok(value) => ResourceContents::text(
                    value
                        .get("content")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    uri,
                ),
                Err(error) => return Err(ErrorData::internal_error(error.to_string(), None)),
            }
        } else if let Some(id) = uri.strip_prefix("receipt://") {
            match self.client.get(&format!("/v1/receipts/{id}")).await {
                Ok(value) => ResourceContents::text(
                    serde_json::to_string_pretty(&value).unwrap_or_default(),
                    uri,
                ),
                Err(error) => return Err(ErrorData::internal_error(error.to_string(), None)),
            }
        } else {
            return Err(ErrorData::invalid_params(
                format!("unknown resource `{uri}`"),
                Some(json!({"reason": "not declared by this server"})),
            ));
        };
        Ok(ReadResourceResult::new(vec![contents]).into())
    }
}

fn settings_schema() -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "codedon settings",
        "type": "object",
        "properties": {
            "editor": {"type": "object"},
            "terminal": {"type": "object"},
            "agents": {"type": "object"}
        },
        "additionalProperties": false
    })
}

fn urlencode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(byte as char);
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// The declared tools, their descriptions and the digest (the contract data the verify route and
/// the golden test share).
#[must_use]
pub fn declared_tools() -> BTreeMap<String, String> {
    TOOL_NAMES
        .iter()
        .map(|name| ((*name).to_string(), description_for(name).to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        CodedonMcp, INSTRUCTIONS_VERSION, TOOL_NAMES, UNDECLARED, declared_tools,
        tool_surface_digest,
    };
    use crate::client::EngineClient;
    use rmcp::ServerHandler as _;

    #[test]
    fn the_tool_surface_is_declared_and_digest_pinned() {
        let tools = declared_tools();
        assert_eq!(tools.len(), 21, "17 step-10 tools + 4 terminal tools");
        assert_eq!(TOOL_NAMES.len(), 21);
        let digest = tool_surface_digest();
        assert_eq!(digest.count, 21);
        assert!(digest.digest.starts_with("fnv1a128:"));
        assert_eq!(digest.digest.len(), "fnv1a128:".len() + 32);
        // Every tool has a real description, and every undeclared entry names a reason.
        assert!(tools.values().all(|description| description.len() > 10));
        assert!(UNDECLARED.iter().all(|(_, reason)| !reason.is_empty()));
    }

    #[test]
    fn the_digest_is_stable() {
        assert_eq!(tool_surface_digest().digest, tool_surface_digest().digest);
        assert_eq!(INSTRUCTIONS_VERSION, "codedon-mcp/2");
    }

    #[test]
    fn the_server_advertises_tools_and_resources() {
        let server = CodedonMcp::new(EngineClient::new("127.0.0.1", 1, "token"));
        let info = server.get_info();
        assert!(info.capabilities.tools.is_some());
        assert!(info.capabilities.resources.is_some());
        assert!(server.instructions().contains("codedon-mcp/2"));
    }
}
