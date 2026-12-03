//! `/v1/tasks`, `/v1/tools`, `/v1/convert`, `/v1/security`, `/v1/recipes` and the scaffold/vend
//! jobs (schema revision 12, phase B5).
//!
//! Five rules shape these types:
//!
//! * **a root is a registered workspace id.** No request carries a filesystem path; the engine
//!   resolves the id through the core registry (the B5 research §11 rule 2).
//! * **a task run names a task id and argument values, never an argv.** The engine re-detects and
//!   re-validates, so the client cannot submit a command (R-B5-12).
//! * **a tool action is data**: the card's `actions[].id` is what `POST /v1/tools/{id}/run` names,
//!   and each action declares its consent `tier` (`detect`, `read_only`, `mutating`).
//! * **a run is a job**: task/tool/recipe/scaffold/vend responses carry the durable `JobView`, and
//!   the UI reads logs through `/v1/jobs/{id}/log` like every other B3 job.
//! * **findings and conversions never carry secrets**: a scan finding is path/kind/line only, and a
//!   conversion's content is the converted document the user asked for.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::jobs::JobView;

// ── tasks ────────────────────────────────────────────────────────────────────────────────────

/// `GET /v1/tasks` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct TaskListQuery {
    /// The registered root id.
    pub root: String,
    /// Bypass the 30 s detection cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<bool>,
}

/// One detected task. The command is argv only and the cwd is root-relative.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct TaskView {
    /// The stable id (`cargo:test`, `node:build`, `just:lint`, `custom:fmt`, …).
    pub id: String,
    /// The kind/group (`check`, `build`, `test`, `run`, `make`, `just`, `python`, `script`).
    pub kind: String,
    /// The label.
    pub label: String,
    /// The argv, without user arguments.
    pub command: Vec<String>,
    /// The cwd relative to the root (`""` is the root).
    pub cwd: String,
    /// A one-line description (a `just` doc comment, a custom task's description).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// True when the task takes free-form arguments (`just` parameters, a custom `needs_args`).
    pub needs_args: bool,
    /// The files/commands the task was detected from.
    pub detected_from: Vec<String>,
}

/// `GET /v1/tasks` response: the project's tasks, the sources used and the honest warnings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct TaskListResponse {
    /// The root id from the query.
    pub root: String,
    /// The root's kind (`workspace`, `clone`, `project`).
    pub root_kind: String,
    /// The root's display name.
    pub root_name: String,
    /// Every source that contributed (`Cargo.toml`, `package.json`, `justfile`, …).
    pub detected_from: Vec<String>,
    /// The tasks, in presentation order.
    pub tasks: Vec<TaskView>,
    /// Non-fatal detection problems.
    pub warnings: Vec<String>,
    /// When the detection ran.
    pub generated_at: String,
    /// True when the answer came from the 30 s cache.
    pub cached: bool,
}

/// `POST /v1/tasks/run` request. `args` are **argument values**: one argv entry each.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct TaskRunRequest {
    /// The registered root id.
    pub root: String,
    /// The task id from the detection.
    pub task_id: String,
    /// The argument values appended to the task's argv (each is one entry; never a shell string).
    #[serde(default)]
    pub args: Vec<String>,
}

/// `POST /v1/tasks/run` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct TaskStartResponse {
    /// The durable job that runs (or already ran) the task.
    #[cfg_attr(feature = "ts-export", ts(type = "import(\"./JobView\").JobView"))]
    pub job: JobView,
    /// The task that was started (the resolved plan, not a client argv).
    pub task: TaskView,
}

// ── tools ───────────────────────────────────────────────────────────────────────────────────

/// `GET /v1/tools` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct ToolsQuery {
    /// Bypass the 30 s detection cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<bool>,
}

/// A documentation link on a tool card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct ToolDocView {
    /// The title.
    pub title: String,
    /// The URL.
    pub url: String,
}

/// One action a tool exposes. The action set is data: the UI paints it, the engine executes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct ToolActionView {
    /// The action id (`map`, `analyze`, `build`, `install`, `launch`, `stop`, `connect`).
    pub id: String,
    /// The label.
    pub label: String,
    /// The consent tier (`detect`, `read_only`, `mutating`).
    pub tier: String,
    /// True when the action can run now.
    pub enabled: bool,
    /// Why it is disabled, or what the action will do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// True when the action needs an explicit consent grant first (mutating/network).
    pub needs_consent: bool,
}

/// One recorded run of a tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct ToolRunView {
    /// The durable job id.
    pub job: String,
    /// The action id.
    pub action: String,
    /// When the run was accepted.
    pub started_at: String,
    /// When it settled, when it has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    /// The leader exit code, when it settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// True when the run succeeded.
    pub ok: bool,
}

/// One tool card: detection output plus durable state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct ToolView {
    /// The stable tool id (`floorplan`, `rust-anything`, `rea`, `fmtmcp`).
    pub id: String,
    /// The display name.
    pub name: String,
    /// One sentence: what the tool is for.
    pub purpose: String,
    /// The tool's licence (recorded, never `bundled`).
    pub licence: String,
    /// `ready | needs_build | needs_install | installed | unavailable | missing`.
    pub status: String,
    /// `env | installed | configured | missing`.
    pub source: String,
    /// Where it was found (a path or an environment variable, never a secret).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_detail: Option<String>,
    /// The tool's own version, when detection could prove one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The resolved program path, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Detection facts (e.g. `cargo`, `rust_version`, `node`).
    #[serde(default)]
    pub detection: BTreeMap<String, String>,
    /// Upstream documentation links.
    #[serde(default)]
    pub docs: Vec<ToolDocView>,
    /// The action set.
    #[serde(default)]
    pub actions: Vec<ToolActionView>,
    /// Honest notes (why it is missing, what is not bundled, …).
    #[serde(default)]
    pub notes: Vec<String>,
    /// The most recent run for this root, when any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run: Option<ToolRunView>,
    /// Whether the mutating/network tier has been consented to (a grant survives restarts).
    pub consent_granted: bool,
    /// The prompt/sentence the card shows the user.
    pub prompt: String,
}

/// `GET /v1/tools` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct ToolsResponse {
    /// The cards, in a stable order.
    pub tools: Vec<ToolView>,
    /// When detection ran.
    pub generated_at: String,
    /// True when the answer came from the 30 s cache.
    pub cached: bool,
    /// The environment facts detection used (the honest input, not a claim).
    #[serde(default)]
    pub environment: BTreeMap<String, String>,
}

/// `POST /v1/tools/{id}/run` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct ToolRunRequest {
    /// The action id from the card.
    pub action: String,
    /// The registered root the action reads (a tool never receives a path).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    /// The explicit consent token for a mutating action (`"call"`); absent refuses it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
    /// Allow network for an action that can fetch (a recipe run / a Rust Anything build).
    #[serde(default)]
    pub allow_network: bool,
    /// Wait for the job to settle (bounded) before answering.
    #[serde(default)]
    pub wait: bool,
}

/// `POST /v1/tools/{id}/run` response: the durable job, always.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct ToolRunResponse {
    /// The tool id.
    pub tool: String,
    /// The action id.
    pub action: String,
    /// The durable job.
    #[cfg_attr(feature = "ts-export", ts(type = "import(\"./JobView\").JobView"))]
    pub job: JobView,
    /// The normalised result, when the request waited and the job settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(type = "unknown"))]
    pub result: Option<serde_json::Value>,
}

/// `POST /v1/tools/consent` request: grant or revoke the mutating/network tier for one tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct ToolConsentRequest {
    /// The tool id.
    pub tool: String,
    /// `grant` or `revoke`.
    pub action: String,
}

/// `POST /v1/tools/consent` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct ToolConsentResponse {
    /// The tool id.
    pub tool: String,
    /// Whether the mutating tier is granted after this call.
    pub granted: bool,
    /// The tier the grant covers.
    pub tier: String,
}

// ── convert ────────────────────────────────────────────────────────────────────────────────

/// One conversion target the sidecar advertises.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct ConvertTargetView {
    /// The extension (`md`, `txt`, `html`).
    pub id: String,
    /// A one-line description.
    pub label: String,
    /// The input extensions that convert to it.
    pub from: Vec<String>,
}

/// `GET /v1/convert/capabilities` response: the server's own capability document, projected.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct ConvertCapabilitiesResponse {
    /// The sidecar's identity (`fmtmcp`, version).
    #[cfg_attr(feature = "ts-export", ts(type = "unknown"))]
    pub server: serde_json::Value,
    /// The five `fmt_*` tools, as the sidecar declared them.
    pub tools: Vec<String>,
    /// The conversion targets.
    pub targets: Vec<ConvertTargetView>,
    /// The raw capability document (bounded), so a client can show the limits verbatim.
    #[serde(default)]
    #[cfg_attr(feature = "ts-export", ts(type = "unknown"))]
    pub capabilities: serde_json::Value,
    /// True when the sidecar is available.
    pub available: bool,
    /// Why it is unavailable, when it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
}

/// One piece of content the conversion dropped (a note, a comment, an image).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct ConvertDroppedView {
    /// What was dropped (`notes`, `comments`, `images`, …).
    pub kind: String,
    /// Why (a bounded sentence).
    pub reason: String,
}

/// `POST /v1/convert` request: a document's bytes for a format conversion.
///
/// This is **not** `/v1/documents/convert` (encoding conversion): the changelog states the
/// distinction in one sentence and the two type families never mix (R-B5-10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct ConvertRequest {
    /// The registered root the file is read in / written under.
    pub root: String,
    /// A **bare file name** matching the old rule (`report.docx`); never a path.
    pub filename: String,
    /// The target format (`md`, `txt`, `html`).
    pub target: String,
    /// The file bytes, base64. The decoded size is capped at 5 MiB.
    pub content_base64: String,
}

/// `POST /v1/convert` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct ConvertResponse {
    /// True when the conversion produced content.
    pub ok: bool,
    /// The target format.
    pub target: String,
    /// The output file name (`report.md`).
    pub filename: String,
    /// The converted text.
    pub content: String,
    /// Content the conversion dropped, with reasons.
    #[serde(default)]
    pub dropped: Vec<ConvertDroppedView>,
    /// The sidecar's own conversion report.
    #[serde(default)]
    #[cfg_attr(feature = "ts-export", ts(type = "unknown"))]
    pub report: serde_json::Value,
    /// Bytes of converted content.
    pub bytes: u64,
    /// The sidecar's version.
    pub server_version: String,
}

// ── security scan ──────────────────────────────────────────────────────────────────────────

/// `GET /v1/security/scan` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct SecurityScanQuery {
    /// The registered root id.
    pub root: String,
}

/// `POST /v1/security/scan` request (the additive form of the same operation).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct SecurityScanRequest {
    /// The registered root id.
    pub root: String,
}

/// One credential-shaped finding. **The matched text is never part of this record.**
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct SecurityFindingView {
    /// The workspace-relative path.
    pub path: String,
    /// `content` or `filename`.
    pub kind: String,
    /// The 1-based line (0 for a filename class).
    pub line: u32,
    /// The stable classifier rule id.
    pub rule: String,
}

/// One file the scan skipped, with the reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct SecuritySkippedView {
    /// The workspace-relative path.
    pub path: String,
    /// `binary`, `too_large`, or `unreadable`.
    pub reason: String,
}

/// `GET|POST /v1/security/scan` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct SecurityScanResponse {
    /// The root id.
    pub root: String,
    /// The findings, path/line sorted.
    pub findings: Vec<SecurityFindingView>,
    /// The finding count (the cap may truncate the list; `truncated` says so).
    pub total: u32,
    /// Files read.
    pub scanned_files: u32,
    /// Files skipped, with reasons (bounded list).
    #[serde(default)]
    pub skipped: Vec<SecuritySkippedView>,
    /// Skipped files beyond the row cap.
    pub skipped_total: u32,
    /// True when a cap stopped the scan early.
    pub truncated: bool,
    /// When the scan ran.
    pub scanned_at: String,
    /// The sentence the UI shows verbatim.
    pub notice: String,
}

// ── recipes ────────────────────────────────────────────────────────────────────────────────

/// `GET /v1/recipes` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct RecipeListQuery {
    /// Re-read the library root's recipe directories.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<bool>,
}

/// A recipe's last evidence run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct RecipeRunView {
    /// The job id.
    pub job: String,
    /// The recipe id.
    pub recipe: String,
    /// The run's exit code, when it settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// How long it took, when it settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// When it ran.
    pub ran_at: String,
    /// True when network was allowed (the evidence records it).
    pub allow_network: bool,
    /// The `recipe-evidence/1` document path, when the run produced one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_path: Option<String>,
}

/// One recipe crate discovered under the library root's `recipes/` directory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct RecipeView {
    /// The directory name (`psd-roundtrip`, …).
    pub id: String,
    /// The README's first heading, when readable.
    pub title: String,
    /// The scrap the recipe vendors, when its provenance names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scrap_id: Option<String>,
    /// The closure members recorded in the recipe's provenance.
    #[serde(default)]
    pub closure: Vec<String>,
    /// The README's first paragraph, bounded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The recorded SPDX licence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    /// The last evidence run, when one exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run: Option<RecipeRunView>,
}

/// `GET /v1/recipes` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct RecipeListResponse {
    /// The recipes (empty when no library root is configured; the note says why).
    pub recipes: Vec<RecipeView>,
    /// Whether a library root is configured.
    pub root_configured: bool,
    /// The honest empty-state sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// When the list was read.
    pub generated_at: String,
}

/// `POST /v1/recipes/{id}/run` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct RecipeRunRequest {
    /// Wait (bounded) for the job to settle.
    #[serde(default)]
    pub wait: bool,
    /// Allow the build network access (off by default; recorded in the evidence).
    #[serde(default)]
    pub allow_network: bool,
    /// The explicit consent token for a mutating action (`"call"`); absent refuses it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// `POST /v1/recipes/{id}/run` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct RecipeRunResponse {
    /// The recipe.
    pub recipe: RecipeView,
    /// The durable job.
    #[cfg_attr(feature = "ts-export", ts(type = "import(\"./JobView\").JobView"))]
    pub job: JobView,
    /// The evidence path, when the job settled and produced one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_path: Option<String>,
}

/// `GET /v1/recipes/{id}` response: the recipe card plus its README.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct RecipeDetailResponse {
    /// The recipe.
    pub recipe: RecipeView,
    /// The README text, bounded.
    pub readme: String,
    /// The `recipe.json`/`vendor/` provenance members, when readable.
    #[serde(default)]
    pub provenance: Vec<String>,
}

// ── scaffold / vend ───────────────────────────────────────────────────────────────────────

/// `POST /v1/library/scaffold` request: assemble a project from 1–24 picks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct ScaffoldRequest {
    /// The registered workspace the project is written **under** (staged, then applied).
    pub root: String,
    /// A directory name under the root (`my-project`), never a path.
    pub project: String,
    /// The scrap ids, in catalog order (1–24).
    pub picks: Vec<String>,
    /// The project name (default: the directory name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Emit `.github/workflows/ci.yml`.
    #[serde(default)]
    pub ci: bool,
    /// Run `cargo check -p app` as a follow-up job step.
    #[serde(default)]
    pub check: bool,
    /// Replace an existing non-empty destination.
    #[serde(default)]
    pub force: bool,
    /// Keep the check offline (`--offline`); the default.
    #[serde(default = "default_true")]
    pub offline: bool,
    /// Wait (bounded) for the job to settle.
    #[serde(default)]
    pub wait: bool,
    /// The explicit consent token (`"call"`); absent refuses the mutating action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

fn default_true() -> bool {
    true
}

/// `POST /v1/library/scaffold` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct ScaffoldResponse {
    /// The durable job.
    #[cfg_attr(feature = "ts-export", ts(type = "import(\"./JobView\").JobView"))]
    pub job: JobView,
    /// The scaffold's result document, when the job settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(type = "unknown"))]
    pub outcome: Option<serde_json::Value>,
}

/// `POST /v1/library/entries/{id}/vend` request: vendor one entry plus its closure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct VendRequest {
    /// The registered workspace the vend is written **under**.
    pub root: String,
    /// A directory name under the root.
    pub dest: String,
    /// Replace an existing non-empty destination.
    #[serde(default)]
    pub force: bool,
    /// Wait (bounded) for the job to settle.
    #[serde(default)]
    pub wait: bool,
    /// The explicit consent token (`"call"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// `POST /v1/library/entries/{id}/vend` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(export))]
#[serde(deny_unknown_fields)]
pub struct VendResponse {
    /// The durable job.
    #[cfg_attr(feature = "ts-export", ts(type = "import(\"./JobView\").JobView"))]
    pub job: JobView,
    /// The vend's result document, when the job settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(type = "unknown"))]
    pub outcome: Option<serde_json::Value>,
}

// ── the fmtmcp sidecar tools (schema revision 20, phase B1b) ────────────────────────────────
//
// B5 wired only `fmt_capabilities` and `fmt_convert` (the two routes the old engine proxied). The
// sidecar itself declares five tools; B1b surfaces the other three (`fmt_detect`, `fmt_inspect`,
// `fmt_extract_text`) plus a path-based conversion, so the MCP server can declare the whole `fmt_*`
// family instead of refusing it. Every route reads one file **inside a registered workspace**.
//
// These four types are not TS-exported: no screen uses them (the MCP server is the consumer), and
// an export would add generated files the drift gate does not track.

/// `POST /v1/convert/detect`, `/v1/convert/inspect` and `/v1/convert/extract` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConvertFileRequest {
    /// The registered root the file is read inside.
    pub root: String,
    /// The file path, relative to the registered root.
    pub path: String,
    /// `fmt_extract_text` only: the maximum characters to return (the sidecar's cap applies).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_chars: Option<u64>,
}

/// One sidecar tool's result (the tool's own JSON document, bounded by the host caps).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConvertToolResponse {
    /// The sidecar tool that answered (`fmt_detect` / `fmt_inspect` / `fmt_extract_text`).
    pub tool: String,
    /// The workspace-relative path the tool read.
    pub path: String,
    /// The tool's own result document when it returned JSON; `null` for a plain-text result.
    pub result: serde_json::Value,
    /// The tool's text output (bounded by the host caps).
    pub text: String,
    /// True when a host cap truncated `text`.
    pub truncated: bool,
}

/// `POST /v1/convert/file` — convert one workspace file by path (the MCP `fmt_convert` tool).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConvertFileTargetRequest {
    /// The registered root the file is read inside.
    pub root: String,
    /// The file path, relative to the registered root.
    pub path: String,
    /// The target format (`md`, `txt`, `html`).
    pub target: String,
}
