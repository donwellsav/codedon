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
use codedon_model::{AbsolutePath, RootRelativePath};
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
pub const INSTRUCTIONS_VERSION: &str = "codedon-mcp/6";

/// The declared resource count (pinned so the engine's status row cannot drift).
pub const RESOURCE_COUNT: u32 = 7;
/// The declared resource-template count (pinned so the engine's status row cannot drift).
pub const TEMPLATE_COUNT: u32 = 7;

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
    // Terminal control (schema revision 14's routes): the full `/v1/terminal/*` surface, argv-only
    // and gated on a trusted workspace. Each tool is still a thin `/v1` call; the engine is the
    // only writer to the daemon.
    "terminal_create",
    "terminal_split",
    "terminal_rename",
    "terminal_focus",
    "terminal_resize",
    "terminal_close",
    "terminal_transcript",
    // Phase B1 (PARITY.md): the library consumer's tools. Every one is a `/v1/library` call; the
    // library crate never depends on `rmcp` and the server never depends on the library crate.
    "library_search",
    "library_record",
    "library_context",
    "library_formats",
    "library_bundles",
    "library_plan",
    "library_evidence",
    "library_attribution",
    "library_copy",
    "library_licence_bundle",
    "library_verify",
    // Phase B8.7 (schema revision 17): the scaffold/vend jobs and the repo/clone surface. The old
    // server refused these; the B5 scaffold/vend routes and the B8.7 repo routes now exist and the
    // long actions are durable native jobs, so the tools are declared and call the engine.
    "library_scaffold",
    "library_vend",
    "repo_list",
    "repo_create",
    "repo_pull",
    // Phase B1b (schema revision 20): the fmtmcp family is declared for real (the old refusal is
    // gone), the library's extras indexes are readable, and the native repository scraper is
    // exposed. `fmt_*` calls the engine's path-based routes, which drive the same sidecar the UI
    // does; nothing is re-implemented here.
    "fmt_capabilities",
    "fmt_detect",
    "fmt_inspect",
    "fmt_extract_text",
    "fmt_convert",
    "library_extras",
    "repo_index",
    "repo_index_search",
    // Schema revision 22: computer use (the Inspect activity's driver over `/v1/computer/*`).
    // These are thin calls into the engine, which owns the driver, the safety/consent re-check and
    // the append-only action log; this crate never talks to a window or a driver directly.
    "computer_status",
    "computer_list_apps",
    "computer_list_windows",
    "computer_tree",
    "computer_screenshot",
    "computer_action",
    "computer_type",
    "computer_key",
    "computer_wait",
    "computer_audit",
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
        "terminal_create" => {
            "Create a terminal: argv only (never a shell string) inside a trusted workspace, cwd workspace-relative. Spawns a real process as the user."
        }
        "terminal_split" => {
            "Split a terminal, spawning a new session in the parent's workspace/cwd (argv only); \
             the shell applies the pane layout."
        }
        "terminal_rename" => "Rename a terminal tab label (trimmed/cleaned; empty resets).",
        "terminal_focus" => {
            "Record which terminal a shell should focus; returns applied:false (the server cannot move another process's focus)."
        }
        "terminal_resize" => "Resize a terminal advisory: the shell's next measured frame may win.",
        "terminal_close" => {
            "Close a terminal session: the fenced kill ends the process; a changed incarnation is a \
             typed outcome:refused, not a crash."
        }
        "terminal_transcript" => {
            "Write a session's bounded raw recording into a trusted workspace; returns metadata, path and SHA-256 (not a rendered screen)."
        }
        "library_search" => {
            "Search the library catalog (old substring+idf ranking, facets, ≤100 rows)."
        }
        "library_record" => {
            "One library record: entry, build, licence evidence, risk, limitations, payload digest."
        }
        "library_context" => {
            "The paste-ready context pack Markdown for one record (trimmed[] says what was cut)."
        }
        "library_formats" => "The library's read/write format matrix, filtered by query.",
        "library_bundles" => "The starter bundles with their picks resolved against the catalog.",
        "library_plan" => {
            "Given a need, ranked candidates plus any starter bundle they satisfy (search+format projection, no model)."
        }
        "library_evidence" => {
            "Batch reuse evidence for ≤24 scrap ids (the compare/project tray read)."
        }
        "library_attribution" => {
            "The licence split, the 29 repository rows and the NOASSERTION records with reasons."
        }
        "library_copy" => {
            "Copy one payload into a trusted workspace (licence-gated; NOASSERTION refused; hashes returned)."
        }
        "library_licence_bundle" => {
            "Write a deterministic licence-bundle ZIP for a pick list (NOASSERTION refused)."
        }
        "library_verify" => {
            "Re-hash the payload and licence evidence (explicit; 55 s cold for the full library)."
        }
        "library_scaffold" => {
            "Scaffold a project from 1–24 library picks into a trusted workspace as a durable job."
        }
        "library_vend" => {
            "Vend one library pick plus its closure into a trusted workspace as a durable job."
        }
        "repo_list" => "List the clones the engine owns (status, revision, path).",
        "repo_create" => {
            "Clone a repository under the engine's data directory as a durable job (confirm:\"call\")."
        }
        "repo_pull" => "Fetch and fast-forward one clone as a durable job (confirm:\"call\").",
        "fmt_capabilities" => {
            "The fmtmcp sidecar's own capability document (formats, targets, limits)."
        }
        "fmt_detect" => "Identify one workspace file's format (bytes-first, with evidence).",
        "fmt_inspect" => "Inspect one workspace file per family (image/PSD/DOCX/XLSX/ZIP/PDF/…).",
        "fmt_extract_text" => {
            "Extract plain text from DOCX/Markdown/HTML/text (PDF text is unsupported)."
        }
        "fmt_convert" => {
            "Convert one workspace file to md/txt/html through the sidecar (bounded, audited)."
        }
        "library_extras" => {
            "List the library's extras indexes (wiki/workflows/corpora/tools/dependencies/app-docs/languages) or page one."
        }
        "repo_index" => {
            "Index an owned clone or one registered workspace directory natively (confirm is implied)."
        }
        "repo_index_search" => {
            "List indexed repositories, or search one index's catalogue (path/sha/licence/language)."
        }
        "computer_status" => {
            "Report the computer-use driver: platform, capabilities, safety tiers and the audit log."
        }
        "computer_list_apps" => {
            "List desktop applications: pid, name, window count and elevated/password-manager flags."
        }
        "computer_list_windows" => {
            "List top-level windows: id, pid, process, title, class, bounds and safety flags."
        }
        "computer_tree" => {
            "Take a bounded accessibility-tree snapshot of one window (element ids are snapshot-scoped)."
        }
        "computer_screenshot" => {
            "Capture one window as PNG with width, height, SHA-256 and bounds."
        }
        "computer_action" => {
            "Run one semantic UI Automation action on one snapshot element (invoke/toggle/set_value/select/expand/collapse/scroll)."
        }
        "computer_type" => {
            "Type text into the foreground target window; requires explicit consent:true and never steals focus."
        }
        "computer_key" => {
            "Press up to 8 bounded keys with shift/control/alt; refuses system shortcuts; requires consent:true."
        }
        "computer_wait" => {
            "Wait for text, an enabled element or a window title with a bounded timeout; a timeout is satisfied:false."
        }
        "computer_audit" => "Read the append-only computer-use action log (newest first, bounded).",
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
             refusal is a tool error you can act on. library_* tools read a configured library \
             root and never migrate it; library_copy/library_licence_bundle write only inside a \
             trusted workspace and refuse NOASSERTION records. The terminal_* tools drive the \
             user's real terminals: create/split run an argv verbatim (never a shell string) in a \
             trusted workspace and spawn a process as the user; send types into a PTY; close ends \
             a process; focus records intent that only the shell can apply; transcript writes the \
             raw recording into a trusted workspace and reports its path and SHA-256. The \
             computer_* tools observe and drive real desktop windows: the reads are tier T0, \
             computer_action is a tier T1 UI Automation action, and computer_type/computer_key are \
             tier T2 raw input that require explicit consent:true, a foreground target and a \
             bounded key vocabulary (system shortcuts are refused).",
            TOOL_NAMES.len(),
            UNDECLARED.len()
        )
    }

    fn classify(&self, error: ClientError) -> CallToolResult {
        ToolProblem::from_engine(error).into_result()
    }

    async fn get(&self, path: &str) -> Result<Value, ClientError> {
        self.client.get(path).await
    }

    async fn post(&self, path: &str, body: &Value) -> Result<Value, ClientError> {
        self.client.post(path, body).await
    }

    /// Resolve a registered workspace and refuse it unless the user trusted it.
    ///
    /// Terminal control spawns and ends real processes and (for a transcript) writes a file, so it
    /// uses the same trust gate as jobs and writes — not merely the daemon tag shape. The
    /// canonical id is the one the registry answered, so a case variant cannot tag a session with
    /// a string the rest of the product does not recognise.
    async fn trusted_terminal_workspace(
        &self,
        workspace: &str,
    ) -> Result<(String, String), ToolProblem> {
        let response = match self
            .get(&format!("/v1/workspaces/{}", urlencode(workspace)))
            .await
        {
            Ok(response) => response,
            Err(error) => return Err(ToolProblem::from_engine(error)),
        };
        let row = &response["workspace"];
        let id = row["id"].as_str().unwrap_or(workspace).to_string();
        if row["trusted"].as_bool() != Some(true) {
            return Err(refusal(
                "workspace_not_trusted",
                format!(
                    "workspace `{id}` is not trusted: terminal control runs processes and writes \
                     files, so the user must trust the folder first"
                ),
            ));
        }
        let root = row["root"]["path"].as_str().unwrap_or_default().to_string();
        if root.is_empty() {
            return Err(refusal(
                "mcp_unavailable",
                format!("workspace `{id}` answered no root path"),
            ));
        }
        Ok((id, root))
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

/// The most `argv` entries a terminal tool accepts (a command line, not a job payload).
const TERMINAL_ARGV_MAX_ITEMS: usize = 64;
/// The longest one `argv` entry may be (the daemon frame is bounded too; this is the tool cap).
const TERMINAL_ARGV_ITEM_MAX_CHARS: usize = 4096;
/// The daemon's geometry bound (`Geometry` refuses zero and anything above 1000).
const TERMINAL_DIMENSION_MAX: u16 = 1000;
/// The longest label a create/rename call may carry (the engine itself cleans to 48 characters).
const TERMINAL_LABEL_MAX_CHARS: usize = 512;
/// The transcript cap: the daemon's recording bound and the engine's single-file write cap.
const TERMINAL_TRANSCRIPT_MAX_BYTES: usize = 1024 * 1024;

/// A tool-call refusal, kept small.
///
/// `CallToolResult` is an MCP wire type; returning it as the `Err` variant would make every
/// internal helper's `Result` large (clippy's `result_large_err`). The wire result is built only at
/// the tool boundary with [`ToolProblem::into_result`].
#[derive(Debug)]
struct ToolProblem {
    /// The stable code (`invalid_request`, `workspace_not_trusted`, an engine code, …).
    code: String,
    /// The message the model reads.
    message: String,
    /// The argument the caller got wrong, when the refusal is an argument error.
    field: Option<&'static str>,
}

impl ToolProblem {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            field: None,
        }
    }

    fn invalid(field: &'static str, message: impl Into<String>) -> Self {
        Self {
            code: "invalid_request".to_string(),
            message: message.into(),
            field: Some(field),
        }
    }

    fn from_engine(error: ClientError) -> Self {
        match error {
            ClientError::Refused { code, message } => Self {
                code,
                message,
                field: None,
            },
            other => Self::new("mcp_unavailable", other.to_string()),
        }
    }

    fn into_result(self) -> CallToolResult {
        let mut body = json!({"code": self.code, "message": self.message});
        if let Some(field) = self.field
            && let Some(map) = body.as_object_mut()
        {
            map.insert("field".to_string(), json!(field));
        }
        CallToolResult::structured_error(body)
    }
}

/// A typed engine-side refusal (the same projection [`CodedonMcp::classify`] makes).
fn refusal(code: &'static str, message: impl Into<String>) -> ToolProblem {
    ToolProblem::new(code, message)
}

/// A bad argument, reported before any network call and naming the field.
fn invalid_field(field: &'static str, message: impl Into<String>) -> ToolProblem {
    ToolProblem::invalid(field, message)
}

/// [`invalid_field`] as a tool result (the computer handlers validate before the network).
fn invalid_tool(field: &'static str, message: impl Into<String>) -> CallToolResult {
    invalid_field(field, message).into_result()
}

/// [`refusal`] as a tool result.
fn refused_tool(code: &'static str, message: impl Into<String>) -> CallToolResult {
    refusal(code, message).into_result()
}
/// Validate an `argv` before it can reach the engine.
///
/// The MCP surface is **argv only**: no tool declares the engine's `command` string, so there is
/// no field a caller could use to run a line through a shell. An empty array is a caller mistake
/// (omit `argv` to run the platform shell); a NUL byte can never be an argv entry.
fn validate_argv(argv: Option<&[String]>) -> Result<(), ToolProblem> {
    let Some(argv) = argv else {
        return Ok(());
    };
    if argv.is_empty() {
        return Err(invalid_field(
            "argv",
            "`argv` must not be empty: omit it to run the default shell, or pass the program as \
             `argv[0]`",
        ));
    }
    if argv.len() > TERMINAL_ARGV_MAX_ITEMS {
        return Err(invalid_field(
            "argv",
            format!(
                "`argv` is capped at {TERMINAL_ARGV_MAX_ITEMS} entries, got {}",
                argv.len()
            ),
        ));
    }
    if argv[0].is_empty() {
        return Err(invalid_field("argv", "`argv[0]` must not be empty"));
    }
    for (index, entry) in argv.iter().enumerate() {
        if entry.contains('\0') {
            return Err(invalid_field(
                "argv",
                format!("`argv[{index}]` contains a NUL byte"),
            ));
        }
        if entry.chars().count() > TERMINAL_ARGV_ITEM_MAX_CHARS {
            return Err(invalid_field(
                "argv",
                format!("`argv[{index}]` is capped at {TERMINAL_ARGV_ITEM_MAX_CHARS} characters"),
            ));
        }
    }
    Ok(())
}

/// The launcher tag, as the engine's closed enum.
fn parse_terminal_kind(kind: Option<&str>) -> Result<Option<&'static str>, ToolProblem> {
    match kind.map(str::trim).filter(|kind| !kind.is_empty()) {
        None => Ok(None),
        Some("shell") => Ok(Some("shell")),
        Some("agent") => Ok(Some("agent")),
        Some("app") => Ok(Some("app")),
        Some(other) => Err(invalid_field(
            "kind",
            format!("`kind` must be shell, agent or app, got {other:?}"),
        )),
    }
}

/// Validate geometry the engine would refuse, so the caller learns about it before the daemon.
fn validate_geometry(cols: Option<u16>, rows: Option<u16>) -> Result<(), ToolProblem> {
    for (field, value) in [("cols", cols), ("rows", rows)] {
        if let Some(value) = value
            && (value == 0 || value > TERMINAL_DIMENSION_MAX)
        {
            return Err(invalid_field(
                field,
                format!("`{field}` must be 1..={TERMINAL_DIMENSION_MAX}, got {value}"),
            ));
        }
    }
    Ok(())
}

/// Validate a label cap (the engine does the real cleaning: trim/collapse/control chars/48 chars).
fn validate_label(label: Option<&str>) -> Result<(), ToolProblem> {
    if let Some(label) = label
        && label.chars().count() > TERMINAL_LABEL_MAX_CHARS
    {
        return Err(invalid_field(
            "label",
            format!("`label` is capped at {TERMINAL_LABEL_MAX_CHARS} characters"),
        ));
    }
    Ok(())
}

/// Resolve the tool's workspace-relative `cwd` against the trusted workspace root.
///
/// `RootRelativePath` refuses absolute paths and `..` at parse time, so the resolved path is
/// confined by the type. An omitted/empty `cwd` is the **workspace root** (never the daemon's own
/// working directory), so a process created through this tool always starts inside the folder the
/// user trusted.
fn workspace_cwd(root: &str, cwd: Option<&str>) -> Result<String, ToolProblem> {
    let root = AbsolutePath::parse_host(root).map_err(|error| {
        refusal(
            "mcp_unavailable",
            format!("the workspace root is not an absolute path: {error}"),
        )
    })?;
    let relative = match cwd.map(str::trim).filter(|cwd| !cwd.is_empty()) {
        Some(cwd) => RootRelativePath::parse(cwd).map_err(|error| {
            invalid_field(
                "cwd",
                format!("`cwd` must be workspace-relative (no `..`, no absolute path): {error}"),
            )
        })?,
        None => RootRelativePath::root(),
    };
    let absolute = relative.to_absolute(&root).map_err(|error| {
        invalid_field(
            "cwd",
            format!("`cwd` does not resolve inside the workspace: {error}"),
        )
    })?;
    Ok(absolute.to_string())
}

/// Project the engine's focus answer **without** claiming another process applied it.
///
/// The engine records intent (`focused:true`) and says `applies_to:"shell"`; a shell or the UI
/// moves the GUI focus, and this server cannot know whether it did. `applied` is therefore always
/// `false`, and `intent_recorded` is the engine's own fact.
fn focus_result(response: &Value) -> Value {
    json!({
        "session_id": response["session_id"],
        "intent_recorded": response["focused"].as_bool().unwrap_or(false),
        "applied": false,
        "applies_to": response["applies_to"],
        "live": response["live"],
        "note": "focus is intent only: codedon records the session a shell should focus, and this \
                 server cannot move another process's GUI focus",
    })
}

/// The transcript metadata keys (everything the route returns except the raw `text`).
const TRANSCRIPT_METADATA_KEYS: &[&str] = &[
    "session_id",
    "incarnation_id",
    "command_line",
    "cwd",
    "cols",
    "rows",
    "started_at_ms",
    "ended_at_ms",
    "exit_code",
    "is_alive",
    "retained_bytes",
    "total_bytes",
    "truncated",
    "alt_screen_seen",
    "alt_screen_active",
];

/// The route's facts, with the (up to 1 MiB) raw text left out.
fn transcript_metadata(response: &Value) -> Value {
    let mut metadata = serde_json::Map::new();
    for key in TRANSCRIPT_METADATA_KEYS {
        if let Some(value) = response.get(*key) {
            metadata.insert((*key).to_string(), value.clone());
        }
    }
    Value::Object(metadata)
}

/// `terminal_create`: one process in a trusted workspace. **No `command` field exists** — argv is
/// the only exec form an MCP caller can express.
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct TerminalCreateToolArg {
    /// The registered, trusted workspace id (`ws-…`). It is also the daemon's workspace tag.
    pub workspace: String,
    /// Run this argv verbatim (no shell, no splitting); omit to run the platform shell.
    #[serde(default)]
    pub argv: Option<Vec<String>>,
    /// The working directory, relative to the workspace root (empty/omitted = the root).
    #[serde(default)]
    pub cwd: Option<String>,
    /// Columns (1..=1000; the engine's default is 120).
    #[serde(default)]
    pub cols: Option<u16>,
    /// Rows (1..=1000; the engine's default is 30).
    #[serde(default)]
    pub rows: Option<u16>,
    /// `shell` (default), `agent` or `app`.
    #[serde(default)]
    pub kind: Option<String>,
    /// A display label for the tab.
    #[serde(default)]
    pub label: Option<String>,
}

/// `terminal_split`: a sibling session in the parent's workspace and cwd.
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct TerminalSplitToolArg {
    /// The parent terminal session id.
    pub session: String,
    /// `right` (default) or `down`; the shell applies the layout.
    #[serde(default)]
    pub direction: Option<String>,
    /// Run this argv verbatim in the new pane; omit to run the platform shell.
    #[serde(default)]
    pub argv: Option<Vec<String>>,
    /// A label for the new pane's tab.
    #[serde(default)]
    pub label: Option<String>,
}

/// `terminal_rename`: the tab label the engine records (the daemon has no label field).
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct TerminalRenameToolArg {
    /// The terminal session id.
    pub session: String,
    /// The new label; the engine trims/collapses it, removes control characters and caps it at 48
    /// characters. An empty value resets the label to the default.
    pub label: String,
}

/// `terminal_focus`/`terminal_resize`/`terminal_close`: one session id.
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct TerminalSessionToolArg {
    /// The terminal session id.
    pub session: String,
}

/// `terminal_resize`: an advisory geometry.
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct TerminalResizeToolArg {
    /// The terminal session id.
    pub session: String,
    /// Columns (1..=1000).
    pub cols: u16,
    /// Rows (1..=1000).
    pub rows: u16,
}

/// `terminal_close`: a fenced kill (the daemon's outcome is the result).
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct TerminalCloseToolArg {
    /// The terminal session id.
    pub session: String,
    /// Fence the kill against a reused id (the incarnation id the caller remembers).
    #[serde(default)]
    pub expected_incarnation_id: Option<String>,
}

/// `terminal_transcript`: write the raw recording into a trusted workspace.
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct TerminalTranscriptToolArg {
    /// The terminal session id.
    pub session: String,
    /// The registered, trusted workspace the transcript is written into.
    pub workspace: String,
    /// The destination file, workspace-relative (a file, not a directory).
    pub path: String,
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

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct LibrarySearchArg {
    /// The query text (empty lists highlights first, then id order).
    #[serde(default)]
    pub q: Option<String>,
    /// `crate` | `part` | `doc`.
    #[serde(default)]
    pub kind: Option<String>,
    /// A category (`parsers`, `media`, …).
    #[serde(default)]
    pub category: Option<String>,
    /// A recorded build status (`pass`, `n/a`, …).
    #[serde(default)]
    pub build: Option<String>,
    /// `relevance` (default) | `title` | `id` | `kind` | `status`.
    #[serde(default)]
    pub sort: Option<String>,
    /// Offset into the whole filtered set.
    #[serde(default)]
    pub offset: Option<u32>,
    /// Page size (1..=100).
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct LibraryIdArg {
    /// The scrap id.
    pub id: String,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct LibraryContextArg {
    /// The scrap id.
    pub id: String,
    /// The byte budget (clamped 512..=65,536; default 8,192).
    #[serde(default)]
    pub max_bytes: Option<i64>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct LibraryFormatsArg {
    /// The query text.
    #[serde(default)]
    pub q: Option<String>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct LibraryPlanArg {
    /// What the caller needs (free text; searched as the catalog query).
    pub need: String,
    /// Maximum candidates (1..=50, default 10).
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct LibraryEvidenceArg {
    /// The scrap ids (≤24).
    pub ids: Vec<String>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct LibraryCopyArg {
    /// The scrap id.
    pub id: String,
    /// The registered workspace the target is under.
    pub workspace: String,
    /// The target directory, workspace-relative.
    pub path: String,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct LibraryLicenceBundleArg {
    /// The registered workspace the target is under.
    pub workspace: String,
    /// The target file path, workspace-relative.
    pub path: String,
    /// The scrap ids to include.
    pub ids: Vec<String>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct LibraryScaffoldArg {
    /// The registered workspace the project is written under.
    pub root: String,
    /// A directory name under the root (never a path).
    pub project: String,
    /// The scrap ids, in catalog order (1–24).
    pub picks: Vec<String>,
    /// The project name (default: the directory name).
    #[serde(default)]
    pub name: Option<String>,
    /// Emit `.github/workflows/ci.yml`.
    #[serde(default)]
    pub ci: bool,
    /// Replace an existing non-empty destination.
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct LibraryVendArg {
    /// The registered workspace the vend is written under.
    pub root: String,
    /// The scrap id to vendor (plus its catalog closure).
    pub id: String,
    /// A directory name under the root.
    pub dest: String,
    /// Replace an existing non-empty destination.
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct RepoCreateArg {
    /// The remote URL (https/http/git/ssh/file; no leading dash).
    pub url: String,
    /// The clone name (default: the URL's last path segment).
    #[serde(default)]
    pub name: Option<String>,
    /// The branch to clone.
    #[serde(default)]
    pub branch: Option<String>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct RepoNameArg {
    /// The clone name.
    pub name: String,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct LibraryExtrasArg {
    /// One extra id (`wiki`, `workflows`, `corpora`, `tools`, `dependencies`, `app-docs`,
    /// `languages`); omit to list every index.
    #[serde(default)]
    pub extra: Option<String>,
    /// Case-insensitive substring over the rows (detail only).
    #[serde(default)]
    pub q: Option<String>,
    /// Offset into the filtered rows (detail only).
    #[serde(default)]
    pub offset: Option<u32>,
    /// Page size 1..=500 (detail only).
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct FmtFileArg {
    /// The registered workspace id the file is read inside.
    pub root: String,
    /// The file path, relative to the workspace root.
    pub path: String,
    /// `fmt_extract_text` only: maximum characters to return.
    #[serde(default)]
    pub max_chars: Option<u64>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct FmtConvertArg {
    /// The registered workspace id the file is read inside.
    pub root: String,
    /// The file path, relative to the workspace root (`.docx`/`.md`/`.html`).
    pub path: String,
    /// The target format (`md`, `txt`, `html`).
    pub target: String,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct RepoIndexArg {
    /// The display name for the index.
    pub name: String,
    /// The registered, trusted workspace id (with `path`).
    #[serde(default)]
    pub root: Option<String>,
    /// The workspace-relative directory (default: the workspace root).
    #[serde(default)]
    pub path: Option<String>,
    /// An engine-owned clone to index (exclusive with `root`).
    #[serde(default)]
    pub clone: Option<String>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct RepoIndexSearchArg {
    /// The index id (`ri-…`); omit to list every index.
    #[serde(default)]
    pub repo: Option<String>,
    /// A case-insensitive substring over path/language/licence (detail only).
    #[serde(default)]
    pub q: Option<String>,
    /// Offset into the filtered catalogue (detail only).
    #[serde(default)]
    pub offset: Option<u32>,
    /// Page size 1..=500 (detail only).
    #[serde(default)]
    pub limit: Option<u32>,
}

// ── computer use (schema revision 22) ──────────────────────────────────────────────────────

/// The semantic action names the engine accepts. The MCP layer validates the vocabulary before any
/// network call so a model reads a field error instead of a generic 422.
const COMPUTER_ACTION_KINDS: &[&str] = &[
    "invoke",
    "toggle",
    "set_value",
    "select",
    "expand",
    "collapse",
    "scroll",
];

/// The bounded key vocabulary (mirrors the engine's; the engine is the authority and re-checks).
const COMPUTER_KEYS: &[&str] = &[
    "enter",
    "return",
    "tab",
    "escape",
    "esc",
    "space",
    "backspace",
    "delete",
    "del",
    "insert",
    "ins",
    "home",
    "end",
    "pageup",
    "pgup",
    "pagedown",
    "pgdn",
    "left",
    "up",
    "right",
    "down",
    "arrowleft",
    "arrowup",
    "arrowright",
    "arrowdown",
];

fn computer_element_error(element: &str) -> Option<&'static str> {
    if element.is_empty() || element.len() > 128 {
        return Some("`element` must be a non-empty snapshot element id (`0`, `0.2`, `0.2.1`)");
    }
    let shaped = element
        .split('.')
        .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()));
    if shaped {
        None
    } else {
        Some("`element` must be a snapshot element path (`0`, `0.2`, `0.2.1`), not a selector")
    }
}

fn computer_key_allowed(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.chars().count() == 1 {
        return lower
            .chars()
            .next()
            .is_some_and(|character| character.is_ascii_alphanumeric());
    }
    if let Some(function) = lower.strip_prefix('f')
        && let Ok(number) = function.parse::<u8>()
    {
        return (1..=24).contains(&number);
    }
    COMPUTER_KEYS.contains(&lower.as_str())
}

fn computer_key_error(modifiers: &[String], keys: &[String]) -> Option<String> {
    if keys.is_empty() || keys.len() > 8 {
        return Some("`keys` must contain 1..=8 names".to_string());
    }
    for key in keys {
        if !computer_key_allowed(key) {
            return Some(format!(
                "`{key}` is not in the bounded key vocabulary (letters, digits, enter, tab, escape, \
                 space, backspace, delete, insert, home, end, pageup, pagedown, arrows, F1–F24)"
            ));
        }
    }
    let modifier_set: Vec<String> = modifiers
        .iter()
        .map(|modifier| modifier.trim().to_ascii_lowercase())
        .collect();
    for modifier in &modifier_set {
        if !["shift", "control", "ctrl", "alt"].contains(&modifier.as_str()) {
            return Some(format!(
                "`{modifier}` is not a supported modifier (shift, control, alt)"
            ));
        }
    }
    let alt = modifier_set.iter().any(|modifier| modifier == "alt");
    let control = modifier_set
        .iter()
        .any(|modifier| modifier == "control" || modifier == "ctrl");
    let shift = modifier_set.iter().any(|modifier| modifier == "shift");
    for key in keys {
        let lower = key.trim().to_ascii_lowercase();
        let blocked = match lower.as_str() {
            "f4" | "tab" | "space" => alt,
            "escape" | "esc" => alt || control,
            "delete" | "del" => control && alt,
            _ => false,
        };
        if blocked {
            let mut prefix = Vec::new();
            if alt {
                prefix.push("alt");
            }
            if control {
                prefix.push("ctrl");
            }
            if shift {
                prefix.push("shift");
            }
            return Some(format!(
                "`{}+{lower}` is a system shortcut and is refused",
                prefix.join("+")
            ));
        }
    }
    None
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct ComputerTreeArg {
    /// The target window id from `computer_list_windows`.
    pub window: i64,
    /// Maximum recursion depth (engine-clamped).
    #[serde(default)]
    pub max_depth: Option<u32>,
    /// Maximum node count (engine-clamped).
    #[serde(default)]
    pub max_nodes: Option<u32>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct ComputerWindowArg {
    /// The target window id from `computer_list_windows`.
    pub window: i64,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct ComputerActionArg {
    /// The target window id.
    pub window: i64,
    /// The snapshot id from `computer_tree`.
    pub snapshot: String,
    /// The element id from that snapshot (`0.2.1`).
    pub element: String,
    /// `invoke` | `toggle` | `set_value` | `select` | `expand` | `collapse` | `scroll`.
    pub action: String,
    /// The value for `set_value` (required then; refused otherwise).
    #[serde(default)]
    pub value: Option<String>,
    /// The horizontal amount for `scroll`: no_amount|small_increment|large_increment|
    /// small_decrement|large_decrement (required for scroll).
    #[serde(default)]
    pub horizontal: Option<String>,
    /// The vertical amount for `scroll`.
    #[serde(default)]
    pub vertical: Option<String>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct ComputerTypeArg {
    /// The target window id.
    pub window: i64,
    /// The text to type.
    pub text: String,
    /// Optional element id to focus first (from the last tree snapshot).
    #[serde(default)]
    pub element: Option<String>,
    /// Press Enter after the text.
    #[serde(default)]
    pub submit: bool,
    /// Explicit consent for tier T2 raw input (required).
    #[serde(default)]
    pub consent: bool,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct ComputerKeyArg {
    /// The target window id.
    pub window: i64,
    /// Modifiers: shift, control, alt.
    #[serde(default)]
    pub modifiers: Vec<String>,
    /// Key names from the bounded vocabulary.
    pub keys: Vec<String>,
    /// Explicit consent for tier T2 raw input (required).
    #[serde(default)]
    pub consent: bool,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct ComputerWaitArg {
    /// The target window id.
    pub window: i64,
    /// `text` | `enabled` | `window_title`.
    pub kind: String,
    /// The text/title to look for.
    pub text: String,
    /// The timeout in milliseconds (engine defaulted and capped).
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct ComputerAuditArg {
    /// Only entries for this window.
    #[serde(default)]
    pub window: Option<i64>,
    /// Page size (engine defaulted and capped).
    #[serde(default)]
    pub limit: Option<u32>,
    /// Offset from the newest entry.
    #[serde(default)]
    pub offset: Option<u32>,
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

    #[tool(
        description = "Create a terminal: argv only (never a shell string) inside a trusted \
                       workspace, cwd workspace-relative. Spawns a real process as the user."
    )]
    async fn terminal_create(
        &self,
        Parameters(arg): Parameters<TerminalCreateToolArg>,
    ) -> Result<CallToolResult, ErrorData> {
        // Cheap argument checks first: a bad argv/geometry is a caller error, never a network trip.
        if let Err(error) = validate_argv(arg.argv.as_deref()) {
            return Ok(error.into_result());
        }
        if let Err(error) = validate_geometry(arg.cols, arg.rows) {
            return Ok(error.into_result());
        }
        if let Err(error) = validate_label(arg.label.as_deref()) {
            return Ok(error.into_result());
        }
        let kind = match parse_terminal_kind(arg.kind.as_deref()) {
            Ok(kind) => kind,
            Err(error) => return Ok(error.into_result()),
        };
        let (workspace, root) = match self.trusted_terminal_workspace(&arg.workspace).await {
            Ok(workspace) => workspace,
            Err(error) => return Ok(error.into_result()),
        };
        let cwd = match workspace_cwd(&root, arg.cwd.as_deref()) {
            Ok(cwd) => cwd,
            Err(error) => return Ok(error.into_result()),
        };
        // The body carries only the engine's argv form: there is deliberately no `command` key,
        // so nothing this tool sends can go through the platform shell.
        let mut body = serde_json::Map::new();
        body.insert("workspace".to_string(), json!(workspace));
        body.insert("kind".to_string(), json!(kind.unwrap_or("shell")));
        body.insert("cwd".to_string(), json!(cwd));
        if let Some(argv) = arg.argv {
            body.insert("argv".to_string(), json!(argv));
        }
        if let Some(cols) = arg.cols {
            body.insert("cols".to_string(), json!(cols));
        }
        if let Some(rows) = arg.rows {
            body.insert("rows".to_string(), json!(rows));
        }
        if let Some(label) = arg.label {
            body.insert("label".to_string(), json!(label));
        }
        match self
            .post("/v1/terminal/sessions", &Value::Object(body))
            .await
        {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Split a terminal, spawning a new session in the parent's workspace/cwd \
                       (argv only); the shell applies the pane layout."
    )]
    async fn terminal_split(
        &self,
        Parameters(arg): Parameters<TerminalSplitToolArg>,
    ) -> Result<CallToolResult, ErrorData> {
        if let Err(error) = validate_argv(arg.argv.as_deref()) {
            return Ok(error.into_result());
        }
        if let Err(error) = validate_label(arg.label.as_deref()) {
            return Ok(error.into_result());
        }
        let direction = match arg.direction.as_deref().map(str::trim) {
            None | Some("") => None,
            Some("right") => Some("right"),
            Some("down") => Some("down"),
            Some(other) => {
                return Ok(invalid_field(
                    "direction",
                    format!("`direction` must be right or down, got {other:?}"),
                )
                .into_result());
            }
        };
        let mut body = serde_json::Map::new();
        if let Some(direction) = direction {
            body.insert("direction".to_string(), json!(direction));
        }
        if let Some(argv) = arg.argv {
            body.insert("argv".to_string(), json!(argv));
        }
        if let Some(label) = arg.label {
            body.insert("label".to_string(), json!(label));
        }
        match self
            .post(
                &format!("/v1/terminal/sessions/{}/split", urlencode(&arg.session)),
                &Value::Object(body),
            )
            .await
        {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Rename a terminal tab label (trimmed/cleaned; empty resets).")]
    async fn terminal_rename(
        &self,
        Parameters(arg): Parameters<TerminalRenameToolArg>,
    ) -> Result<CallToolResult, ErrorData> {
        if let Err(error) = validate_label(Some(&arg.label)) {
            return Ok(error.into_result());
        }
        let body = json!({"label": arg.label});
        match self
            .post(
                &format!("/v1/terminal/sessions/{}/rename", urlencode(&arg.session)),
                &body,
            )
            .await
        {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Record which terminal a shell should focus; returns applied:false (the \
                       server cannot move another process's focus)."
    )]
    async fn terminal_focus(
        &self,
        Parameters(arg): Parameters<TerminalSessionToolArg>,
    ) -> Result<CallToolResult, ErrorData> {
        match self
            .post(
                &format!("/v1/terminal/sessions/{}/focus", urlencode(&arg.session)),
                &json!({}),
            )
            .await
        {
            Ok(value) => Ok(CallToolResult::structured(focus_result(&value))),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Resize a terminal advisory: the shell's next measured frame may win.")]
    async fn terminal_resize(
        &self,
        Parameters(arg): Parameters<TerminalResizeToolArg>,
    ) -> Result<CallToolResult, ErrorData> {
        if let Err(error) = validate_geometry(Some(arg.cols), Some(arg.rows)) {
            return Ok(error.into_result());
        }
        let body = json!({"cols": arg.cols, "rows": arg.rows});
        match self
            .post(
                &format!("/v1/terminal/sessions/{}/resize", urlencode(&arg.session)),
                &body,
            )
            .await
        {
            Ok(mut value) => {
                if let Some(map) = value.as_object_mut() {
                    map.insert("advisory".to_string(), json!(true));
                    map.insert(
                        "note".to_string(),
                        json!(
                            "resize is advisory: the shell re-measures its real layout and may \
                             override it"
                        ),
                    );
                }
                Ok(CallToolResult::structured(value))
            }
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Close a terminal session: the fenced kill ends the process; a changed \
                       incarnation is a typed outcome:refused, not a crash."
    )]
    async fn terminal_close(
        &self,
        Parameters(arg): Parameters<TerminalCloseToolArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut path = format!("/v1/terminal/sessions/{}", urlencode(&arg.session));
        if let Some(expected) = arg.expected_incarnation_id.filter(|id| !id.is_empty()) {
            path.push_str(&format!(
                "?expected_incarnation_id={}",
                urlencode(&expected)
            ));
        }
        match self.client.request_with_status("DELETE", &path, None).await {
            // The fenced-kill refusal is the engine's typed answer: return the outcome so the
            // caller can act on `refused_reason` instead of reading an opaque message.
            Ok((409, mut value)) => {
                if let Some(map) = value.as_object_mut() {
                    map.insert("refused".to_string(), json!(true));
                }
                Ok(CallToolResult::structured(value))
            }
            Ok((status, value)) if status < 400 => Ok(CallToolResult::structured(value)),
            Ok((_status, value)) => Ok(self.classify(crate::client::refusal(&value))),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Write a session's bounded raw recording into a trusted workspace; returns \
                       metadata, path and SHA-256 (not a rendered screen)."
    )]
    async fn terminal_transcript(
        &self,
        Parameters(arg): Parameters<TerminalTranscriptToolArg>,
    ) -> Result<CallToolResult, ErrorData> {
        // Trust and the destination are decided before the recording is even read: an untrusted
        // workspace never receives the bytes, and a bad path is a caller error before the daemon.
        let (workspace, _root) = match self.trusted_terminal_workspace(&arg.workspace).await {
            Ok(workspace) => workspace,
            Err(error) => return Ok(error.into_result()),
        };
        let path = match RootRelativePath::parse(&arg.path) {
            Ok(path) => path,
            Err(error) => {
                return Ok(invalid_field(
                    "path",
                    format!("`path` must be workspace-relative: {error}"),
                )
                .into_result());
            }
        };
        if path.is_root() {
            return Ok(
                invalid_field("path", "`path` must name a file, not the workspace root")
                    .into_result(),
            );
        }
        let response = match self
            .get(&format!(
                "/v1/terminal/sessions/{}/transcript",
                urlencode(&arg.session)
            ))
            .await
        {
            Ok(response) => response,
            Err(error) => return Ok(self.classify(error)),
        };
        let Some(text) = response.get("text").and_then(Value::as_str) else {
            return Ok(refusal(
                "mcp_unavailable",
                "the transcript route answered no raw text",
            )
            .into_result());
        };
        let metadata = transcript_metadata(&response);
        let bytes = text.len();
        if bytes > TERMINAL_TRANSCRIPT_MAX_BYTES {
            // The daemon's 1 MiB recording is lossy-decoded UTF-8, so invalid bytes can expand
            // past the engine's 1 MiB file-write cap. Refuse the save honestly; the caller pages
            // the live output with terminal_read instead of receiving a silently truncated file.
            return Ok(CallToolResult::structured_error(json!({
                "code": "transcript_too_large",
                "message": format!(
                    "the decoded recording is {bytes} bytes, past the {TERMINAL_TRANSCRIPT_MAX_BYTES} \
                     byte workspace write cap; page the output with terminal_read instead"
                ),
                "metadata": metadata,
            })));
        }
        let mut body = serde_json::Map::new();
        body.insert("workspace".to_string(), json!(workspace));
        body.insert("path".to_string(), json!(path.as_str()));
        body.insert("content".to_string(), json!(text));
        body.insert("create".to_string(), json!(false));
        let body = Value::Object(body);
        let written = match self.client.put("/v1/files/write", &body).await {
            Ok(written) => written,
            // The file-write route treats `create:false` on a missing file as a not-found code;
            // the transcript destination is expected not to exist yet, so retry once as a create.
            Err(ClientError::Refused { code, .. })
                if code == "file_not_found" || code == "not_found" =>
            {
                let mut creating = body.clone();
                if let Some(map) = creating.as_object_mut() {
                    map.insert("create".to_string(), json!(true));
                }
                match self.client.put("/v1/files/write", &creating).await {
                    Ok(written) => written,
                    Err(error) => return Ok(self.classify(error)),
                }
            }
            Err(error) => return Ok(self.classify(error)),
        };
        let sha256 = written["entry"]["meta"]["digest"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if sha256.len() != 64 {
            return Ok(refusal(
                "mcp_unavailable",
                "the file write answered no SHA-256 digest",
            )
            .into_result());
        }
        Ok(CallToolResult::structured(json!({
            "metadata": metadata,
            "workspace": workspace,
            "path": path.as_str(),
            "sha256": sha256,
            "bytes": bytes,
            "created": written["created"],
            "changed": written["changed"],
            "media_type": "text/plain",
            "note": "the file is the daemon's bounded raw recording (truncated:true means its head \
                     was dropped); an alternate-screen session reads back as escape sequences, not \
                     as the screen it drew",
        })))
    }

    // ── library (phase B1): every call is a /v1/library route ─────────────────────────────
    #[tool(
        description = "Search the library catalog (old substring+idf ranking, facets, ≤100 rows)."
    )]
    async fn library_search(
        &self,
        Parameters(arg): Parameters<LibrarySearchArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut path = format!(
            "/v1/library/entries?q={}&offset={}&limit={}",
            urlencode(arg.q.as_deref().unwrap_or("")),
            arg.offset.unwrap_or(0),
            arg.limit.unwrap_or(100)
        );
        for (name, value) in [
            ("kind", arg.kind.as_deref()),
            ("category", arg.category.as_deref()),
            ("build", arg.build.as_deref()),
            ("sort", arg.sort.as_deref()),
        ] {
            if let Some(value) = value.filter(|value| !value.is_empty()) {
                path.push_str(&format!("&{name}={}", urlencode(value)));
            }
        }
        match self.get(&path).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "One library record: entry, build, licence evidence, risk, limitations, payload digest."
    )]
    async fn library_record(
        &self,
        Parameters(arg): Parameters<LibraryIdArg>,
    ) -> Result<CallToolResult, ErrorData> {
        match self
            .get(&format!("/v1/library/entries/{}", urlencode(&arg.id)))
            .await
        {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "The paste-ready context pack Markdown for one record (trimmed[] says what was cut)."
    )]
    async fn library_context(
        &self,
        Parameters(arg): Parameters<LibraryContextArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut path = format!("/v1/library/entries/{}/context", urlencode(&arg.id));
        if let Some(max_bytes) = arg.max_bytes {
            path.push_str(&format!("?max_bytes={max_bytes}"));
        }
        match self.get(&path).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "The library's read/write format matrix, filtered by query.")]
    async fn library_formats(
        &self,
        Parameters(arg): Parameters<LibraryFormatsArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let path = format!(
            "/v1/library/formats?q={}",
            urlencode(arg.q.as_deref().unwrap_or(""))
        );
        match self.get(&path).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "The starter bundles with their picks resolved against the catalog.")]
    async fn library_bundles(&self) -> Result<CallToolResult, ErrorData> {
        match self.get("/v1/library/bundles").await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Given a need, ranked candidates plus any starter bundle they satisfy (search+format projection, no model)."
    )]
    async fn library_plan(
        &self,
        Parameters(arg): Parameters<LibraryPlanArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let path = format!(
            "/v1/library/plan?need={}&limit={}",
            urlencode(&arg.need),
            arg.limit.unwrap_or(10).clamp(1, 50)
        );
        match self.get(&path).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Batch reuse evidence for ≤24 scrap ids (the compare/project tray read).")]
    async fn library_evidence(
        &self,
        Parameters(arg): Parameters<LibraryEvidenceArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let ids = arg
            .ids
            .iter()
            .map(|id| urlencode(id))
            .collect::<Vec<_>>()
            .join(",");
        match self.get(&format!("/v1/library/evidence?ids={ids}")).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "The licence split, the 29 repository rows and the NOASSERTION records with reasons."
    )]
    async fn library_attribution(&self) -> Result<CallToolResult, ErrorData> {
        match self.get("/v1/library/attribution").await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Copy one payload into a trusted workspace (licence-gated; NOASSERTION refused; hashes returned)."
    )]
    async fn library_copy(
        &self,
        Parameters(arg): Parameters<LibraryCopyArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let body = json!({
            "workspace": arg.workspace,
            "path": arg.path,
        });
        match self
            .post(
                &format!("/v1/library/entries/{}/copy", urlencode(&arg.id)),
                &body,
            )
            .await
        {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Write a deterministic licence-bundle ZIP for a pick list (NOASSERTION refused)."
    )]
    async fn library_licence_bundle(
        &self,
        Parameters(arg): Parameters<LibraryLicenceBundleArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let body = json!({
            "workspace": arg.workspace,
            "path": arg.path,
            "ids": arg.ids,
        });
        match self.post("/v1/library/licence-bundle", &body).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Re-hash the payload and licence evidence (explicit; 55 s cold for the full library)."
    )]
    async fn library_verify(&self) -> Result<CallToolResult, ErrorData> {
        match self.post("/v1/library/verify", &json!({})).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Scaffold a project from 1–24 library picks into a trusted workspace as a durable job."
    )]
    async fn library_scaffold(
        &self,
        Parameters(arg): Parameters<LibraryScaffoldArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let body = json!({
            "root": arg.root,
            "project": arg.project,
            "picks": arg.picks,
            "name": arg.name,
            "ci": arg.ci,
            "force": arg.force,
            "confirm": "call",
        });
        match self.post("/v1/library/scaffold", &body).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Vend one library pick plus its closure into a trusted workspace as a durable job."
    )]
    async fn library_vend(
        &self,
        Parameters(arg): Parameters<LibraryVendArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let body =
            json!({"root": arg.root, "dest": arg.dest, "force": arg.force, "confirm": "call"});
        match self
            .post(
                &format!("/v1/library/entries/{}/vend", urlencode(&arg.id)),
                &body,
            )
            .await
        {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "List the clones the engine owns (status, revision, path).")]
    async fn repo_list(&self) -> Result<CallToolResult, ErrorData> {
        match self.get("/v1/clones").await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Clone a repository under the engine's data directory as a durable job (confirm is implied)."
    )]
    async fn repo_create(
        &self,
        Parameters(arg): Parameters<RepoCreateArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let body = json!({
            "url": arg.url,
            "name": arg.name,
            "branch": arg.branch,
            "confirm": "call",
        });
        match self.post("/v1/clones", &body).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Fetch and fast-forward one clone as a durable job (confirm is implied).")]
    async fn repo_pull(
        &self,
        Parameters(arg): Parameters<RepoNameArg>,
    ) -> Result<CallToolResult, ErrorData> {
        match self
            .post(
                &format!("/v1/clones/{}/pull", urlencode(&arg.name)),
                &json!({"confirm": "call"}),
            )
            .await
        {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "List an index catalogue for one repository or every index; search is a substring."
    )]
    async fn repo_index_search(
        &self,
        Parameters(arg): Parameters<RepoIndexSearchArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let Some(repo) = arg.repo.filter(|id| !id.is_empty()) else {
            return match self.get("/v1/repos/index").await {
                Ok(value) => Ok(CallToolResult::structured(value)),
                Err(error) => Ok(self.classify(error)),
            };
        };
        let path = format!(
            "/v1/repos/index/{}?q={}&offset={}&limit={}",
            urlencode(&repo),
            urlencode(arg.q.as_deref().unwrap_or("")),
            arg.offset.unwrap_or(0),
            arg.limit.unwrap_or(200)
        );
        match self.get(&path).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Index an owned clone or one registered workspace directory natively (confirm is implied)."
    )]
    async fn repo_index(
        &self,
        Parameters(arg): Parameters<RepoIndexArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let body = json!({
            "name": arg.name,
            "root": arg.root,
            "path": arg.path,
            "clone": arg.clone,
            "confirm": "call",
        });
        match self.post("/v1/repos/index", &body).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "List the library's extras indexes (wiki/workflows/corpora/tools/dependencies/app-docs/languages) or page one."
    )]
    async fn library_extras(
        &self,
        Parameters(arg): Parameters<LibraryExtrasArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let Some(extra) = arg.extra.filter(|id| !id.is_empty()) else {
            return match self.get("/v1/library/extras").await {
                Ok(value) => Ok(CallToolResult::structured(value)),
                Err(error) => Ok(self.classify(error)),
            };
        };
        let path = format!(
            "/v1/library/extras/{}?q={}&offset={}&limit={}",
            urlencode(&extra),
            urlencode(arg.q.as_deref().unwrap_or("")),
            arg.offset.unwrap_or(0),
            arg.limit.unwrap_or(200)
        );
        match self.get(&path).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "The fmtmcp sidecar's own capability document (formats, targets, limits)."
    )]
    async fn fmt_capabilities(&self) -> Result<CallToolResult, ErrorData> {
        match self.get("/v1/convert/capabilities").await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Identify one workspace file's format (bytes-first, with evidence).")]
    async fn fmt_detect(
        &self,
        Parameters(arg): Parameters<FmtFileArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let body = json!({"root": arg.root, "path": arg.path});
        match self.post("/v1/convert/detect", &body).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Inspect one workspace file per family (image/PSD/DOCX/XLSX/ZIP/PDF/…).")]
    async fn fmt_inspect(
        &self,
        Parameters(arg): Parameters<FmtFileArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let body = json!({"root": arg.root, "path": arg.path});
        match self.post("/v1/convert/inspect", &body).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Extract plain text from DOCX/Markdown/HTML/text (PDF text is unsupported)."
    )]
    async fn fmt_extract_text(
        &self,
        Parameters(arg): Parameters<FmtFileArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let body = json!({
            "root": arg.root,
            "path": arg.path,
            "max_chars": arg.max_chars,
        });
        match self.post("/v1/convert/extract", &body).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Convert one workspace file to md/txt/html through the sidecar (bounded, audited)."
    )]
    async fn fmt_convert(
        &self,
        Parameters(arg): Parameters<FmtConvertArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let body = json!({"root": arg.root, "path": arg.path, "target": arg.target});
        match self.post("/v1/convert/file", &body).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    // ── computer use (schema revision 22) ─────────────────────────────────────────────────
    // Every tool is a thin `/v1/computer/*` call. The engine owns the driver and the safety
    // policy; this layer validates the closed vocabularies (action names, element paths, key
    // names) before the network so a model gets a field error it can fix, and it never lets a
    // caller pass a raw shell command or an arbitrary virtual key.

    #[tool(
        description = "Report the computer-use driver: platform, capabilities, safety tiers and \
                       the audit log."
    )]
    async fn computer_status(&self) -> Result<CallToolResult, ErrorData> {
        match self.get("/v1/computer/status").await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "List desktop applications: pid, name, window count and elevated/password-manager flags."
    )]
    async fn computer_list_apps(&self) -> Result<CallToolResult, ErrorData> {
        match self.get("/v1/computer/apps").await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "List top-level windows: id, pid, process, title, class, bounds and safety flags."
    )]
    async fn computer_list_windows(&self) -> Result<CallToolResult, ErrorData> {
        match self.get("/v1/computer/windows").await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Take a bounded accessibility-tree snapshot of one window (element ids are \
                       snapshot-scoped)."
    )]
    async fn computer_tree(
        &self,
        Parameters(arg): Parameters<ComputerTreeArg>,
    ) -> Result<CallToolResult, ErrorData> {
        if arg.window <= 0 {
            return Ok(invalid_tool(
                "window",
                "`window` must be a positive window id from computer_list_windows",
            ));
        }
        let body = json!({
            "window": arg.window,
            "max_depth": arg.max_depth,
            "max_nodes": arg.max_nodes,
        });
        match self.post("/v1/computer/tree", &body).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Capture one window as PNG with width, height, SHA-256 and bounds.")]
    async fn computer_screenshot(
        &self,
        Parameters(arg): Parameters<ComputerWindowArg>,
    ) -> Result<CallToolResult, ErrorData> {
        if arg.window <= 0 {
            return Ok(invalid_tool(
                "window",
                "`window` must be a positive window id",
            ));
        }
        let path = format!("/v1/computer/screenshot?window={}", arg.window);
        match self.get(&path).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Run one semantic UI Automation action on one snapshot element \
                       (invoke/toggle/set_value/select/expand/collapse/scroll)."
    )]
    async fn computer_action(
        &self,
        Parameters(arg): Parameters<ComputerActionArg>,
    ) -> Result<CallToolResult, ErrorData> {
        if !COMPUTER_ACTION_KINDS.contains(&arg.action.as_str()) {
            return Ok(invalid_tool(
                "action",
                format!(
                    "`action` must be one of {}; got {:?}",
                    COMPUTER_ACTION_KINDS.join(", "),
                    arg.action
                ),
            ));
        }
        if let Some(message) = computer_element_error(&arg.element) {
            return Ok(invalid_tool("element", message));
        }
        if arg.snapshot.is_empty() || arg.snapshot.len() > 128 {
            return Ok(invalid_tool(
                "snapshot",
                "`snapshot` must be the id returned by computer_tree",
            ));
        }
        let mut body = json!({
            "window": arg.window,
            "snapshot": arg.snapshot,
            "element": arg.element,
            "action": arg.action,
        });
        if arg.action == "set_value" {
            let Some(value) = arg.value else {
                return Ok(invalid_tool(
                    "value",
                    "`set_value` requires a `value` string",
                ));
            };
            body["value"] = json!(value);
        } else if arg.value.is_some() {
            return Ok(invalid_tool("value", "only `set_value` accepts `value`"));
        }
        if arg.action == "scroll" {
            let amounts = [
                "no_amount",
                "small_increment",
                "large_increment",
                "small_decrement",
                "large_decrement",
            ];
            let Some(horizontal) = arg.horizontal else {
                return Ok(invalid_tool(
                    "horizontal",
                    "`scroll` requires `horizontal` and `vertical` amounts (no_amount is valid)",
                ));
            };
            let Some(vertical) = arg.vertical else {
                return Ok(invalid_tool(
                    "vertical",
                    "`scroll` requires `horizontal` and `vertical` amounts (no_amount is valid)",
                ));
            };
            for (field, amount) in [("horizontal", &horizontal), ("vertical", &vertical)] {
                if !amounts.contains(&amount.as_str()) {
                    return Ok(invalid_tool(
                        field,
                        format!("`{field}` must be one of {}", amounts.join(", ")),
                    ));
                }
            }
            body["horizontal"] = json!(horizontal);
            body["vertical"] = json!(vertical);
        } else if arg.horizontal.is_some() || arg.vertical.is_some() {
            return Ok(invalid_tool(
                "horizontal",
                "scroll amounts are only valid for `scroll`",
            ));
        }
        match self.post("/v1/computer/action", &body).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Type text into the foreground target window; requires explicit \
                       consent:true and never steals focus."
    )]
    async fn computer_type(
        &self,
        Parameters(arg): Parameters<ComputerTypeArg>,
    ) -> Result<CallToolResult, ErrorData> {
        if !arg.consent {
            return Ok(refused_tool(
                "computer_consent_required",
                "tier T2 text input requires explicit per-call consent (`consent: true`); the \
                 user must have approved real keyboard input",
            ));
        }
        if arg.text.is_empty() || arg.text.len() > 4096 {
            return Ok(invalid_tool("text", "`text` must be 1..=4096 bytes"));
        }
        if let Some(element) = &arg.element
            && let Some(message) = computer_element_error(element)
        {
            return Ok(invalid_tool("element", message));
        }
        let body = json!({
            "window": arg.window,
            "text": arg.text,
            "element": arg.element,
            "submit": arg.submit,
            "consent": true,
        });
        match self.post("/v1/computer/type", &body).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Press up to 8 bounded keys with shift/control/alt; refuses system \
                       shortcuts; requires consent:true."
    )]
    async fn computer_key(
        &self,
        Parameters(arg): Parameters<ComputerKeyArg>,
    ) -> Result<CallToolResult, ErrorData> {
        if !arg.consent {
            return Ok(refused_tool(
                "computer_consent_required",
                "tier T2 key input requires explicit per-call consent (`consent: true`); the user \
                 must have approved real keyboard input",
            ));
        }
        if let Some(message) = computer_key_error(&arg.modifiers, &arg.keys) {
            if message.contains("system shortcut") {
                return Ok(refused_tool("computer_refused", message));
            }
            return Ok(invalid_tool("keys", message));
        }
        let body = json!({
            "window": arg.window,
            "modifiers": arg.modifiers,
            "keys": arg.keys,
            "consent": true,
        });
        match self.post("/v1/computer/key", &body).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(
        description = "Wait for text, an enabled element or a window title with a bounded \
                       timeout; a timeout is satisfied:false."
    )]
    async fn computer_wait(
        &self,
        Parameters(arg): Parameters<ComputerWaitArg>,
    ) -> Result<CallToolResult, ErrorData> {
        if !["text", "enabled", "window_title"].contains(&arg.kind.as_str()) {
            return Ok(invalid_tool(
                "kind",
                "`kind` must be text, enabled or window_title",
            ));
        }
        if arg.text.is_empty() || arg.text.len() > 512 {
            return Ok(invalid_tool("text", "`text` must be 1..=512 bytes"));
        }
        let body = json!({
            "window": arg.window,
            "kind": arg.kind,
            "text": arg.text,
            "timeout_ms": arg.timeout_ms,
        });
        match self.post("/v1/computer/wait", &body).await {
            Ok(value) => Ok(CallToolResult::structured(value)),
            Err(error) => Ok(self.classify(error)),
        }
    }

    #[tool(description = "Read the append-only computer-use action log (newest first, bounded).")]
    async fn computer_audit(
        &self,
        Parameters(arg): Parameters<ComputerAuditArg>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut path = String::from("/v1/computer/audit");
        let mut separator = '?';
        let mut push = |name: &str, value: String, path: &mut String| {
            path.push(separator);
            separator = '&';
            path.push_str(name);
            path.push('=');
            path.push_str(&value);
        };
        if let Some(window) = arg.window {
            push("window", window.to_string(), &mut path);
        }
        if let Some(limit) = arg.limit {
            push("limit", limit.to_string(), &mut path);
        }
        if let Some(offset) = arg.offset {
            push("offset", offset.to_string(), &mut path);
        }
        match self.get(&path).await {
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
            // Phase B1: the library's read models as resources (the old server served these as
            // resources only; the new routes promote them, and the resources stay for agents).
            Resource::new("library://overview", "Library overview")
                .with_description(
                    "Configured root, catalog digest, entry counts and licence split.",
                )
                .with_mime_type("application/json"),
            Resource::new("library://claims", "Library claims ledger")
                .with_description("The recorded 174-row claims ledger with the re-checked subset.")
                .with_mime_type("application/json"),
            Resource::new("library://formats", "Library format matrix")
                .with_description("The read/write capability matrix (204 rows).")
                .with_mime_type("application/json"),
            Resource::new("library://attribution", "Library attribution")
                .with_description(
                    "Repository rows, NOASSERTION notes and the shipped licence texts.",
                )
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
            ResourceTemplate::new("library-record://{id}", "Library record")
                .with_description("One record: entry, build, risk, limitations, payload digest.")
                .with_mime_type("application/json"),
            ResourceTemplate::new("library-context://{id}", "Library context pack")
                .with_description("The paste-ready context pack Markdown for one record.")
                .with_mime_type("text/plain"),
            ResourceTemplate::new("library-file://{id}/{path}", "Library payload file")
                .with_description("One confined payload text file (≤256 KiB, binary refused).")
                .with_mime_type("text/plain"),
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
        } else if uri == "library://overview"
            || uri == "library://claims"
            || uri == "library://formats"
            || uri == "library://attribution"
        {
            let path = match uri.as_str() {
                "library://overview" => "/v1/library/status",
                "library://claims" => "/v1/library/claims",
                "library://formats" => "/v1/library/formats",
                _ => "/v1/library/attribution",
            };
            match self.client.get(path).await {
                Ok(value) => ResourceContents::text(
                    serde_json::to_string_pretty(&value).unwrap_or_default(),
                    uri,
                ),
                Err(error) => return Err(ErrorData::internal_error(error.to_string(), None)),
            }
        } else if let Some(id) = uri.strip_prefix("library-record://") {
            match self
                .client
                .get(&format!("/v1/library/entries/{}", urlencode(id)))
                .await
            {
                Ok(value) => ResourceContents::text(
                    serde_json::to_string_pretty(&value).unwrap_or_default(),
                    uri,
                ),
                Err(error) => return Err(ErrorData::internal_error(error.to_string(), None)),
            }
        } else if let Some(id) = uri.strip_prefix("library-context://") {
            match self
                .client
                .get(&format!("/v1/library/entries/{}/context", urlencode(id)))
                .await
            {
                Ok(value) => ResourceContents::text(
                    value
                        .get("markdown")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    uri,
                ),
                Err(error) => return Err(ErrorData::internal_error(error.to_string(), None)),
            }
        } else if let Some(rest) = uri.strip_prefix("library-file://") {
            let (id, path) = rest.split_once('/').unwrap_or((rest, ""));
            match self
                .client
                .get(&format!(
                    "/v1/library/entries/{}/file?path={}",
                    urlencode(id),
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
        COMPUTER_ACTION_KINDS, CodedonMcp, INSTRUCTIONS_VERSION, RESOURCE_COUNT, TEMPLATE_COUNT,
        TERMINAL_ARGV_MAX_ITEMS, TOOL_NAMES, UNDECLARED, computer_element_error,
        computer_key_allowed, computer_key_error, declared_tools, focus_result,
        parse_terminal_kind, tool_surface_digest, transcript_metadata, validate_argv,
        validate_geometry, validate_label, workspace_cwd,
    };
    use crate::client::EngineClient;
    use rmcp::ServerHandler as _;
    use serde_json::json;

    #[test]
    fn the_tool_surface_is_declared_and_digest_pinned() {
        let tools = declared_tools();
        assert_eq!(
            tools.len(),
            62,
            "21 core + 11 library (B1) + 5 scaffold/vend/repo (B8.7) + 8 fmt/extras/repo-index \
             (B1b) + 7 terminal control (revision 14) + 10 computer use (revision 22)"
        );
        assert_eq!(TOOL_NAMES.len(), 62);
        let digest = tool_surface_digest();
        assert_eq!(digest.count, 62);
        assert!(digest.digest.starts_with("fnv1a128:"));
        assert_eq!(digest.digest.len(), "fnv1a128:".len() + 32);
        // Every tool has a real description, and every undeclared entry names a reason.
        assert!(tools.values().all(|description| description.len() > 10));
        assert!(UNDECLARED.iter().all(|(_, reason)| !reason.is_empty()));
    }

    #[test]
    fn the_computer_surface_is_declared_as_one_group() {
        for tool in [
            "computer_status",
            "computer_list_apps",
            "computer_list_windows",
            "computer_tree",
            "computer_screenshot",
            "computer_action",
            "computer_type",
            "computer_key",
            "computer_wait",
            "computer_audit",
        ] {
            assert!(TOOL_NAMES.contains(&tool), "{tool} is not declared");
        }
        // The tool-surface digest and the declared list agree.
        let digest = tool_surface_digest();
        assert_eq!(digest.count as usize, TOOL_NAMES.len());
    }

    #[test]
    fn computer_arguments_are_validated_before_they_reach_the_engine() {
        // Element ids are tree paths, never selectors.
        assert!(computer_element_error("0").is_none());
        assert!(computer_element_error("0.2.1").is_none());
        for invalid in ["", ".", "0..1", "0/1", "a", "#button", "0. 1"] {
            assert!(computer_element_error(invalid).is_some(), "{invalid:?}");
        }
        // The key vocabulary is bounded and the system shortcuts are refused.
        assert!(computer_key_allowed("enter"));
        assert!(computer_key_allowed("a"));
        assert!(computer_key_allowed("F12"));
        assert!(!computer_key_allowed("sleep"));
        assert!(!computer_key_allowed("../shutdown"));
        assert!(computer_key_error(&[], &["enter".to_string()]).is_none());
        let blocked = computer_key_error(&["alt".to_string()], &["f4".to_string()])
            .expect("alt+f4 is refused");
        assert!(blocked.contains("system shortcut"), "{blocked}");
        assert!(computer_key_error(&["ctrl".to_string()], &["escape".to_string()]).is_some());
        let unknown = computer_key_error(&[], &["volume_down".to_string()])
            .expect("an unknown key is refused");
        assert!(unknown.contains("bounded key vocabulary"), "{unknown}");
        assert!(computer_key_error(&[], &vec!["a".to_string(); 9]).is_some());
        assert!(
            COMPUTER_ACTION_KINDS.contains(&"set_value"),
            "the action vocabulary is closed"
        );
        assert!(!COMPUTER_ACTION_KINDS.contains(&"click"));
    }

    #[test]
    fn the_terminal_control_surface_is_declared_as_one_group() {
        for tool in [
            "terminal_list",
            "terminal_read",
            "terminal_send",
            "terminal_wait",
            "terminal_create",
            "terminal_split",
            "terminal_rename",
            "terminal_focus",
            "terminal_resize",
            "terminal_close",
            "terminal_transcript",
        ] {
            assert!(TOOL_NAMES.contains(&tool), "{tool} is not declared");
        }
    }

    #[test]
    fn argv_is_validated_before_it_can_reach_the_engine() {
        assert!(validate_argv(None).is_ok(), "omitted argv is the shell");
        assert!(validate_argv(Some(&["pwsh".to_string()])).is_ok());
        let empty: Vec<String> = Vec::new();
        assert!(
            validate_argv(Some(&empty)).is_err(),
            "an empty argv is a caller mistake, not the shell"
        );
        let no_program = vec![String::new(), "x".to_string()];
        assert!(validate_argv(Some(&no_program)).is_err(), "argv[0] empty");
        let nul = vec!["pwsh".to_string(), "a\0b".to_string()];
        assert!(validate_argv(Some(&nul)).is_err(), "NUL is refused");
        let long = vec!["pwsh".to_string(), "a".repeat(4097)];
        assert!(validate_argv(Some(&long)).is_err(), "per-entry cap");
        let many = vec!["pwsh".to_string(); TERMINAL_ARGV_MAX_ITEMS + 1];
        assert!(validate_argv(Some(&many)).is_err(), "entry-count cap");
    }

    #[test]
    fn the_tool_vocabulary_is_the_engine_vocabulary() {
        assert_eq!(parse_terminal_kind(None).expect("ok"), None);
        assert_eq!(
            parse_terminal_kind(Some("agent")).expect("ok"),
            Some("agent")
        );
        assert!(parse_terminal_kind(Some("desktop")).is_err());
        assert!(validate_geometry(Some(0), None).is_err());
        assert!(validate_geometry(Some(1001), None).is_err());
        assert!(validate_geometry(Some(1000), Some(1)).is_ok());
        assert!(validate_label(Some("a".repeat(512).as_str())).is_ok());
        assert!(validate_label(Some("a".repeat(513).as_str())).is_err());
    }

    #[test]
    fn a_cwd_is_confined_to_the_workspace_root() {
        let resolved = workspace_cwd("C:/work/proj", Some("src/nested")).expect("valid");
        assert!(
            resolved.replace('\\', "/").ends_with("proj/src/nested"),
            "the relative path is joined onto the root: {resolved}"
        );
        for root_case in [None, Some("  ")] {
            let root_cwd = workspace_cwd("C:/work/proj", root_case).expect("root");
            assert!(
                root_cwd.replace('\\', "/").ends_with("proj"),
                "an omitted cwd is the workspace root, never the daemon's cwd: {root_cwd}"
            );
        }
        assert!(
            workspace_cwd("C:/work/proj", Some("../outside")).is_err(),
            "`..` is refused by the relative path type"
        );
        assert!(
            workspace_cwd("C:/work/proj", Some("C:/Windows")).is_err(),
            "absolute paths are refused"
        );
    }

    #[test]
    fn focus_never_claims_an_external_process_applied_it() {
        let shaped = focus_result(&json!({
            "session_id": "term-x",
            "focused": true,
            "live": true,
            "applies_to": "shell"
        }));
        assert_eq!(shaped["intent_recorded"], true);
        assert_eq!(shaped["applied"], false);
        assert_eq!(shaped["applies_to"], "shell");
        assert!(
            shaped["note"]
                .as_str()
                .unwrap_or_default()
                .contains("intent")
        );
    }

    #[test]
    fn transcript_metadata_keeps_the_facts_and_drops_the_raw_text() {
        let metadata = transcript_metadata(&json!({
            "session_id": "term-x",
            "incarnation_id": "inc-1",
            "retained_bytes": 12,
            "total_bytes": 12,
            "truncated": false,
            "text": "hello"
        }));
        assert_eq!(metadata["session_id"], "term-x");
        assert_eq!(metadata["retained_bytes"], 12);
        assert!(
            metadata.get("text").is_none(),
            "the raw text belongs in the file, not the answer"
        );
    }

    #[test]
    fn the_digest_is_stable() {
        assert_eq!(tool_surface_digest().digest, tool_surface_digest().digest);
        assert_eq!(INSTRUCTIONS_VERSION, "codedon-mcp/6");
        assert_eq!(RESOURCE_COUNT, 7);
        assert_eq!(TEMPLATE_COUNT, 7);
    }

    #[test]
    fn the_server_advertises_tools_and_resources() {
        let server = CodedonMcp::new(EngineClient::new("127.0.0.1", 1, "token"));
        let info = server.get_info();
        assert!(info.capabilities.tools.is_some());
        assert!(info.capabilities.resources.is_some());
        assert!(server.instructions().contains("codedon-mcp/6"));
        assert!(server.instructions().contains("terminal_*"));
        assert!(server.instructions().contains("computer_*"));
    }
}
