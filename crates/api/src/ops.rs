//! The engine observability families (schema revision 25): status, engine detail, overview,
//! connect and the watcher index.
//!
//! These routes answer "what is this engine, what can it do, and what state is it in" without
//! asking any other family. They are deliberately **read-only** and **honest**: a count that the
//! engine cannot establish is omitted from the family (status/engine) or explicit `null` with a
//! note (overview); a capability is derived from the mounted route table, never from a promise;
//! and [`ConnectResponse`] carries connection facts only — the bearer token is **never** part of
//! any response shape here ([`ConnectAuthView::token_exposed`] is always `false`).
//!
//! | route | response | source |
//! | --- | --- | --- |
//! | `GET /v1/status` | [`StatusResponse`] | engine state, contract, workspace scope, route capabilities |
//! | `GET /v1/engine` | [`EngineDetailResponse`] | build, process, data directory and the engine's real limits |
//! | `GET /v1/overview` | [`OverviewResponse`] | real counts from the existing families (null when unknown) |
//! | `GET /v1/connect` | [`ConnectResponse`] | loopback/desktop connection facts, never the token |
//! | `GET /v1/watch` | [`WatchResponse`] | watcher state plus the index of the routes that replace the old watch family |
//!
//! The old product exposed `GET /api/status`, `/api/engine`, `/api/overview`, `/api/connect` and a
//! scriptable `/api/watch/*` family. The rebuild keeps the first four as read-only observations and
//! replaces the scriptable watcher with the core watcher plus `GET /v1/events`; [`WatchResponse`]
//! is the index of that replacement and says so explicitly instead of inventing routes.

use serde::{Deserialize, Serialize};

use codedon_model::{AbsolutePath, Timestamp, Workspace};

use crate::contract::ContractInfo;
use crate::health::{EngineInfo, EngineState};

/// The optional workspace scope shared by status, overview and watch.
///
/// A workspace id scopes the families that can carry one (projects, jobs, receipts, watcher roots,
/// the status workspace summary). Families without a workspace dimension stay global and say so
/// through their response shape.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeQuery {
    /// A registered workspace id (`ws-…`). Absent or empty means the global scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
}

impl ScopeQuery {
    /// The workspace id, treating an empty string as absent.
    #[must_use]
    pub fn workspace_id(&self) -> Option<&str> {
        self.workspace.as_deref().filter(|value| !value.is_empty())
    }
}

/// `GET /v1/status` — the engine state, contract, optional workspace scope and the capability
/// summary derived from the mounted route table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusResponse {
    /// Always `true`; refusals are the error envelope.
    pub ok: bool,
    /// The lifecycle state.
    pub state: EngineState,
    /// The contract this engine speaks.
    pub contract: ContractInfo,
    /// Process facts.
    pub engine: EngineInfo,
    /// The scoped workspace, when `?workspace=ws-…` was supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<Workspace>,
    /// Registry counters, when the core answered. Absent (not zero) when it did not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspaces: Option<WorkspaceCountsView>,
    /// What the mounted `/v1` surface can do.
    pub capabilities: CapabilitiesView,
}

/// The registry counters and caps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceCountsView {
    /// Registered workspaces.
    pub registered: u64,
    /// Open workspaces (live watchers).
    pub open: u64,
    /// The registration cap.
    pub max_registered: u64,
    /// The concurrent-open cap.
    pub max_open: u64,
}

/// The capability summary: the route count, the route families and the feature flags the route
/// table actually mounts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilitiesView {
    /// The number of `method path` templates in the contract route table.
    pub routes: u32,
    /// The unique first path segments after `/v1` (sorted), so a family cannot be claimed while
    /// it is absent.
    pub families: Vec<String>,
    /// The families the UI and the MCP surface build on, as booleans derived from `families`.
    pub features: CapabilityFeaturesView,
}

/// Feature flags derived from the mounted route families.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityFeaturesView {
    /// `events` — the SSE stream and replay.
    pub events: bool,
    /// `workspaces` — the registry.
    pub workspaces: bool,
    /// `files` — the confined filesystem surface.
    pub files: bool,
    /// `search` — the index/search routes.
    pub search: bool,
    /// `git` — the SCM panel.
    pub git: bool,
    /// `lsp` — the language-server surface.
    pub lsp: bool,
    /// `agents` — ACP sessions and the workflow layer.
    pub agents: bool,
    /// `receipts` — the evidence lifecycle.
    pub receipts: bool,
    /// `jobs` — durable jobs and checks.
    pub jobs: bool,
    /// `workflows` — workflow/2 runs and gates.
    pub workflows: bool,
    /// `stages` — the sandboxed staged workspace.
    pub stages: bool,
    /// `dap` — the debugger.
    pub debug: bool,
    /// `terminal` — the terminal daemon proxy.
    pub terminal: bool,
    /// `computer` — desktop observation/control.
    pub computer: bool,
    /// `mcp` — the Streamable HTTP mount.
    pub mcp: bool,
    /// `projects` — projects, clones and scrapbooks.
    pub projects: bool,
    /// `library` — the library consumer (compiled feature).
    pub library: bool,
    /// `help` — the offline Help catalog.
    pub help: bool,
}

/// `GET /v1/engine` — the build, process, data directory and the engine's real limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineDetailResponse {
    /// Always `true`.
    pub ok: bool,
    /// The lifecycle state.
    pub state: EngineState,
    /// The contract this engine speaks.
    pub contract: ContractInfo,
    /// The `codedond` crate version.
    pub version: String,
    /// Compile-time build facts (never a fabricated commit: `commit` is the build stamp when the
    /// build provides one and explicit `null` otherwise).
    pub build: BuildInfoView,
    /// The resolved data directory.
    pub data_dir: AbsolutePath,
    /// The listening process id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// When the process started.
    pub started_at: Timestamp,
    /// Milliseconds since `started_at`.
    pub uptime_ms: u64,
    /// The engine's request, workspace, job, agent and event limits.
    pub limits: EngineLimitsView,
}

/// Compile-time build facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildInfoView {
    /// The crate name (`codedond`).
    pub package: String,
    /// `debug` or `release`.
    pub profile: String,
    /// The build target operating system (`std::env::consts::OS`).
    pub target_os: String,
    /// The build target architecture (`std::env::consts::ARCH`).
    pub target_arch: String,
    /// The build commit, when the build provided one; otherwise `null` (never a guess).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

/// The engine's real limits, grouped by family.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineLimitsView {
    /// HTTP request limits.
    pub request: RequestLimitsView,
    /// Workspace registration and filesystem caps.
    pub workspace: WorkspaceLimitsView,
    /// Durable-job caps.
    pub jobs: EngineJobLimitsView,
    /// Agent-session caps.
    pub agents: AgentLimitsView,
    /// Event-ring caps.
    pub events: EventLimitsView,
}

/// HTTP request limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestLimitsView {
    /// The default request-body cap in bytes.
    pub body_bytes: u64,
    /// The file-write body cap in bytes.
    pub write_body_bytes: u64,
    /// The document-save body cap in bytes.
    pub document_body_bytes: u64,
    /// The total request-body deadline in milliseconds.
    pub body_deadline_ms: u64,
}

/// Workspace/fs caps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceLimitsView {
    /// Registered workspaces cap.
    pub max_registered: u64,
    /// Concurrent open workspaces cap.
    pub max_open: u64,
    /// Maximum bytes one file write may contain.
    pub fs_write_bytes: u64,
    /// Default read cap when the client does not ask.
    pub fs_read_default_bytes: u64,
    /// Hard read cap a client may raise to.
    pub fs_read_max_bytes: u64,
    /// Default one-level listing cap.
    pub fs_list_default_entries: u64,
    /// Hard one-level listing cap.
    pub fs_list_max_entries: u64,
}

/// Durable-job caps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineJobLimitsView {
    /// Running jobs cap.
    pub max_running: u64,
    /// Running checks cap.
    pub max_running_checks: u64,
    /// One job-list page.
    pub max_page: u64,
    /// Per-job log cap in bytes.
    pub log_cap_bytes: u64,
    /// Retained job rows per workspace.
    pub retention_rows: u64,
    /// Task wall clock in seconds.
    pub task_timeout_s: u64,
    /// Check wall clock in seconds.
    pub check_timeout_s: u64,
}

/// Agent-session caps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentLimitsView {
    /// Sessions per workspace.
    pub sessions_per_workspace: u64,
    /// The turn clock in seconds.
    pub turn_clock_s: u64,
    /// The pending-permission deadline in seconds.
    pub pending_permission_deadline_s: u64,
    /// The unsent queue cap.
    pub queue_max: u64,
    /// The queued prompt cap in chars.
    pub queued_chars_max: u64,
    /// The direct prompt cap in chars.
    pub direct_chars_max: u64,
    /// The staged-tree file bound.
    pub stage_max_files: u64,
    /// The staged-tree byte bound.
    pub stage_max_bytes: u64,
}

/// Event-ring caps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventLimitsView {
    /// Retained frame slots.
    pub ring_entries: u64,
    /// Retained bytes.
    pub ring_bytes: u64,
    /// The largest serialised frame.
    pub max_frame_bytes: u64,
    /// Concurrent SSE subscribers.
    pub max_subscribers: u64,
}

/// `GET /v1/overview` — real counts across the existing families.
///
/// Every count is `Option<u64>` on purpose: `Some(n)` is a count the engine established, `null` is
/// "not available here" (the library is not configured, the store could not be read, a scan cap
/// was hit) and is never painted as zero. [`Self::notes`] names the reason for each `null`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverviewResponse {
    /// Always `true`.
    pub ok: bool,
    /// The workspace id the counts were scoped to, when one was requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// The counts.
    pub counts: OverviewCountsView,
    /// Why a count is `null` (bounded; one sentence per affected family).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// The overview counts. `null` means "not established", never zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverviewCountsView {
    /// Registered workspaces (global even when a workspace scope is supplied).
    pub workspaces: Option<u64>,
    /// Projects, scoped to the workspace when one was supplied.
    pub projects: Option<u64>,
    /// Retained durable jobs, scoped when one was supplied.
    pub jobs: Option<u64>,
    /// Stored receipts, scoped when one was supplied.
    pub receipts: Option<u64>,
    /// Library entries; `null` when the library is not configured (or not compiled in).
    pub library_entries: Option<u64>,
}

/// `GET /v1/connect` — how a desktop client/agent reaches this engine.
///
/// The bearer token is never part of this shape: [`ConnectAuthView::token_exposed`] is a constant
/// `false` and no field carries the token or its file contents. The token **file name** is a
/// connection fact (a desktop client watches `engine.json` to discover the engine); its contents
/// are not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectResponse {
    /// Always `true`.
    pub ok: bool,
    /// The loopback endpoint.
    pub loopback: LoopbackView,
    /// The authentication facts (never the token).
    pub auth: ConnectAuthView,
    /// The wire contract.
    pub contract: ConnectContractView,
    /// The JSON/SSE transport facts.
    pub transport: ConnectTransportView,
    /// The MCP mount facts.
    pub mcp: ConnectMcpView,
    /// The desktop-shell facts (discovery files and the daemon lifecycle).
    pub desktop: DesktopConnectionView,
}

/// The loopback endpoint facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoopbackView {
    /// The bind host (`127.0.0.1`; never `0.0.0.0`).
    pub host: String,
    /// The bound port.
    pub port: u16,
    /// The URL scheme (`http`; there is no TLS on loopback).
    pub scheme: String,
    /// The base URL.
    pub url: String,
    /// Always `true`: the host guard accepts only loopback names.
    pub loopback_only: bool,
}

/// The authentication facts. The token itself is never exposed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectAuthView {
    /// True for every protected route.
    pub required: bool,
    /// The scheme (`bearer`).
    pub scheme: String,
    /// The header name.
    pub header: String,
    /// Always `false`; the token is held by the shell/CLI, never returned by a route.
    pub token_exposed: bool,
    /// The token rotates on every engine start.
    pub token_rotates_per_start: bool,
}

/// The wire contract facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectContractView {
    /// The wire version.
    pub version: String,
    /// The schema revision.
    pub schema_revision: u32,
    /// The header a client must send.
    pub header: String,
}

/// The JSON/SSE transport facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectTransportView {
    /// The HTTP protocol (`HTTP/1.1`; no HTTP/2, no WebSocket).
    pub protocol: String,
    /// The JSON content type.
    pub content_type: String,
    /// The SSE stream path.
    pub events_path: String,
    /// The JSON replay path.
    pub replay_path: String,
}

/// The MCP mount facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectMcpView {
    /// The authenticated Streamable HTTP endpoint.
    pub http_endpoint: String,
    /// The status row path.
    pub status_path: String,
    /// True: the MCP mount sits inside the authenticated router.
    pub auth_required: bool,
    /// The declared tool count.
    pub tools: u32,
    /// The declared resource count.
    pub resources: u32,
    /// The declared template count.
    pub templates: u32,
    /// The tool-surface digest.
    pub tool_digest: String,
}

/// The desktop-shell facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopConnectionView {
    /// The desktop shell (`codedon` Tauri shell).
    pub shell: String,
    /// The bridge the webview uses (`tauri` typed commands; the token stays in Rust).
    pub bridge: String,
    /// The engine data directory.
    pub data_dir: AbsolutePath,
    /// The discovery file name inside the data directory.
    pub record_file: String,
    /// The bearer-token file name inside the data directory (the contents are never exposed).
    pub token_file: String,
    /// True: the engine outlives the window and is stopped over authenticated HTTP.
    pub daemon: bool,
}

/// `GET /v1/watch` — watcher state plus the index of the routes that replace the old scriptable
/// watch family.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WatchResponse {
    /// Always `true`.
    pub ok: bool,
    /// False when the core watcher state could not be read; every state field is then `null`.
    pub available: bool,
    /// Why the state is unavailable, when it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The watched roots, scoped when `?workspace=ws-…` was supplied.
    pub roots: Option<Vec<WatchRootView>>,
    /// Watcher gap counters.
    pub gaps: Option<WatchGapCountersView>,
    /// The event-stream state (the subscription mechanism that replaced watch events).
    pub stream: Option<WatchStreamView>,
    /// Subscriptions (the old family's long-poll events; the SSE stream is the replacement).
    pub subscriptions: WatchSubscriptionView,
    /// The old scriptable routes and whether they exist here (they do not).
    pub scriptable: WatchScriptableView,
}

/// One watched root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WatchRootView {
    /// The workspace id.
    pub workspace: String,
    /// The root path.
    pub root: String,
    /// The backend (`native` or `polling`).
    pub backend: String,
    /// The status (`active`, `degraded` or `failed`).
    pub status: String,
    /// Why a degraded/failed root is degraded/failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The files the rescan baseline tracks.
    pub snapshot_entries: u64,
}

/// The watcher gap counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WatchGapCountersView {
    /// Gaps published because a backend reported a lapse.
    pub rescan_gaps: u64,
    /// Gaps published because the bounded channel overflowed.
    pub overflow_gaps: u64,
    /// Batches discarded by the overflow path.
    pub dropped_batches: u64,
    /// Rescans performed.
    pub rescans: u64,
}

/// The event-stream state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WatchStreamView {
    /// Live SSE subscribers.
    pub subscribers: u64,
    /// The subscriber cap.
    pub max_subscribers: u64,
    /// Retained frames.
    pub ring_entries: u64,
    /// Retained frame bytes.
    pub ring_bytes: u64,
    /// The newest retained sequence (0 when empty).
    pub newest_seq: u64,
    /// Frames evicted since the engine started.
    pub evicted: u64,
}

/// The subscription mechanism: the SSE stream, not the old watch long-poll.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WatchSubscriptionView {
    /// False: there is no `POST /v1/watch/start` subscription family.
    pub supported: bool,
    /// The replacement (`GET /v1/events` plus `GET /v1/events/replay`).
    pub mechanism: String,
    /// The honest note shown next to the unsupported state.
    pub note: String,
}

/// The old scriptable watch routes and whether this engine mounts them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WatchScriptableView {
    /// `POST /api/watch/start` — not mounted.
    pub start: bool,
    /// `POST /api/watch/stop` — not mounted.
    pub stop: bool,
    /// `GET /api/watch/events` — replaced by the SSE stream.
    pub events: bool,
    /// `GET /api/watch/list` — replaced by this route.
    pub list: bool,
    /// The honest note shown next to the unsupported state.
    pub note: String,
}

#[cfg(test)]
mod tests {
    use super::{
        BuildInfoView, CapabilitiesView, CapabilityFeaturesView, ConnectAuthView, ConnectResponse,
        EngineDetailResponse, LoopbackView, OverviewCountsView, OverviewResponse, ScopeQuery,
        StatusResponse, WatchResponse,
    };
    use crate::contract::ContractInfo;
    use crate::health::{EngineInfo, EngineState};
    use codedon_model::{AbsolutePath, Timestamp};

    fn engine() -> EngineInfo {
        EngineInfo {
            version: "0.1.0".to_string(),
            pid: Some(4242),
            started_at: Timestamp::parse("2026-12-02T11:41:42.000Z").expect("time"),
            uptime_ms: 1_500,
        }
    }

    #[test]
    fn a_scope_query_treats_empty_as_absent() {
        let empty = ScopeQuery {
            workspace: Some(String::new()),
        };
        assert_eq!(empty.workspace_id(), None);
        let scoped = ScopeQuery {
            workspace: Some("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string()),
        };
        assert_eq!(
            scoped.workspace_id(),
            Some("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6")
        );
    }

    #[test]
    fn status_round_trips_and_carries_the_contract() {
        let status = StatusResponse {
            ok: true,
            state: EngineState::Ready,
            contract: ContractInfo::current(),
            engine: engine(),
            workspace: None,
            workspaces: None,
            capabilities: CapabilitiesView {
                routes: 259,
                families: vec!["health".to_string()],
                features: CapabilityFeaturesView {
                    events: true,
                    workspaces: true,
                    files: true,
                    search: true,
                    git: true,
                    lsp: true,
                    agents: true,
                    receipts: true,
                    jobs: true,
                    workflows: true,
                    stages: true,
                    debug: true,
                    terminal: true,
                    computer: true,
                    mcp: true,
                    projects: true,
                    library: true,
                    help: true,
                },
            },
        };
        let json = serde_json::to_string(&status).expect("json");
        assert!(!json.contains("\"workspace\":"));
        let parsed: StatusResponse = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, status);
    }

    #[test]
    fn overview_counts_are_explicit_null_when_unknown() {
        let overview = OverviewResponse {
            ok: true,
            workspace: None,
            counts: OverviewCountsView {
                workspaces: Some(1),
                projects: Some(0),
                jobs: None,
                receipts: Some(0),
                library_entries: None,
            },
            notes: vec!["jobs: the row scan cap was reached".to_string()],
        };
        let json = serde_json::to_string(&overview).expect("json");
        assert!(json.contains("\"jobs\":null"));
        assert!(json.contains("\"library_entries\":null"));
        assert!(json.contains("\"projects\":0"));
        let parsed: OverviewResponse = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, overview);
    }

    #[test]
    fn the_engine_detail_has_the_process_and_build_facts() {
        let detail = EngineDetailResponse {
            ok: true,
            state: EngineState::Ready,
            contract: ContractInfo::current(),
            version: "0.1.0".to_string(),
            build: BuildInfoView {
                package: "codedond".to_string(),
                profile: "debug".to_string(),
                target_os: "windows".to_string(),
                target_arch: "x86_64".to_string(),
                commit: None,
            },
            data_dir: AbsolutePath::parse(r"C:\Users\Dev\AppData\Local\codedon").expect("path"),
            pid: Some(4242),
            started_at: Timestamp::parse("2026-12-02T11:41:42.000Z").expect("time"),
            uptime_ms: 1_500,
            limits: crate::ops::EngineLimitsView {
                request: crate::ops::RequestLimitsView {
                    body_bytes: 16_777_216,
                    write_body_bytes: 4_194_304,
                    document_body_bytes: 100_663_296,
                    body_deadline_ms: 30_000,
                },
                workspace: crate::ops::WorkspaceLimitsView {
                    max_registered: 64,
                    max_open: 8,
                    fs_write_bytes: 1_048_576,
                    fs_read_default_bytes: 1_048_576,
                    fs_read_max_bytes: 4_194_304,
                    fs_list_default_entries: 1_000,
                    fs_list_max_entries: 5_000,
                },
                jobs: crate::ops::EngineJobLimitsView {
                    max_running: 4,
                    max_running_checks: 2,
                    max_page: 500,
                    log_cap_bytes: 500_000,
                    retention_rows: 200,
                    task_timeout_s: 1_800,
                    check_timeout_s: 600,
                },
                agents: crate::ops::AgentLimitsView {
                    sessions_per_workspace: 4,
                    turn_clock_s: 1_800,
                    pending_permission_deadline_s: 600,
                    queue_max: 50,
                    queued_chars_max: 32_000,
                    direct_chars_max: 100_000,
                    stage_max_files: 50_000,
                    stage_max_bytes: 209_715_200,
                },
                events: crate::ops::EventLimitsView {
                    ring_entries: 4_096,
                    ring_bytes: 33_554_432,
                    max_frame_bytes: 65_536,
                    max_subscribers: 8,
                },
            },
        };
        let json = serde_json::to_string(&detail).expect("json");
        assert!(json.contains("\"pid\":4242"));
        assert!(!json.contains("commit"));
        let parsed: EngineDetailResponse = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, detail);
    }

    #[test]
    fn connect_never_serialises_a_token() {
        let connect = ConnectResponse {
            ok: true,
            loopback: LoopbackView {
                host: "127.0.0.1".to_string(),
                port: 53535,
                scheme: "http".to_string(),
                url: "http://127.0.0.1:53535".to_string(),
                loopback_only: true,
            },
            auth: ConnectAuthView {
                required: true,
                scheme: "bearer".to_string(),
                header: "authorization".to_string(),
                token_exposed: false,
                token_rotates_per_start: true,
            },
            contract: crate::ops::ConnectContractView {
                version: "v1".to_string(),
                schema_revision: 25,
                header: "x-codedon-contract".to_string(),
            },
            transport: crate::ops::ConnectTransportView {
                protocol: "HTTP/1.1".to_string(),
                content_type: "application/json".to_string(),
                events_path: "/v1/events".to_string(),
                replay_path: "/v1/events/replay".to_string(),
            },
            mcp: crate::ops::ConnectMcpView {
                http_endpoint: "http://127.0.0.1:53535/v1/mcp".to_string(),
                status_path: "/v1/mcp".to_string(),
                auth_required: true,
                tools: 62,
                resources: 7,
                templates: 7,
                tool_digest: "fnv1a128:00000000000000000000000000000000".to_string(),
            },
            desktop: crate::ops::DesktopConnectionView {
                shell: "codedon".to_string(),
                bridge: "tauri".to_string(),
                data_dir: AbsolutePath::parse(r"C:\Users\Dev\AppData\Local\codedon").expect("path"),
                record_file: "engine.json".to_string(),
                token_file: "engine.token".to_string(),
                daemon: true,
            },
        };
        let json = serde_json::to_string(&connect).expect("json");
        assert!(json.contains("\"token_exposed\":false"));
        assert!(!json.contains("\"token\":"));
        let parsed: ConnectResponse = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, connect);
    }

    #[test]
    fn watch_reports_the_unsupported_scriptable_family() {
        let watch = WatchResponse {
            ok: true,
            available: false,
            detail: Some("core stats unavailable".to_string()),
            roots: None,
            gaps: None,
            stream: None,
            subscriptions: crate::ops::WatchSubscriptionView {
                supported: false,
                mechanism: "/v1/events".to_string(),
                note: "the SSE stream is the subscription mechanism".to_string(),
            },
            scriptable: crate::ops::WatchScriptableView {
                start: false,
                stop: false,
                events: false,
                list: false,
                note: "the old watch family is replaced by /v1/events".to_string(),
            },
        };
        let json = serde_json::to_string(&watch).expect("json");
        assert!(json.contains("\"available\":false"));
        let parsed: WatchResponse = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, watch);
    }
}
