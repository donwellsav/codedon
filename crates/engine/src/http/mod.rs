//! The loopback HTTP transport: application state, the router, and the middleware order.
//!
//! # The security stack, in order
//!
//! Requests traverse these layers outside → inside. The order *is* the security property: every
//! refusal happens before any handler runs, and therefore before any side effect.
//!
//! ```text
//! TraceLayer                 request_id (uuid v7), method, path; headers are never recorded
//! CatchPanicLayer            500 error envelope from a panicking handler (requires panic=unwind)
//! Host guard                 Host ∈ {127.0.0.1:<port>, localhost:<port>} else 403
//!   ── protected routes (everything except GET /v1/health) ──
//! token guard                Authorization: Bearer <32-byte hex token>, constant-time, else 401
//! contract guard             x-codedon-contract: v1 exactly, else 426
//! CsrfLayer                  Origin/Sec-Fetch-Site policy (Go 1.25 scheme), foreign Origin 403
//! TimeoutLayer               total request deadline 30 s (408)
//! DefaultBodyLimit           16 MiB body cap, enforced by the body extractors (413)
//! handler
//! ```
//!
//! `GET /v1/health` is the only unauthenticated route (architecture §2.3) and it still passes the
//! host guard: a DNS-rebound browser must not reach even the liveness endpoint.
//!
//! # Transport decisions taken from the research
//!
//! - bind `127.0.0.1:0`, never `localhost` (which may resolve to `::1`), never `0.0.0.0`;
//! - HTTP/1.1 only, no TLS: the bearer token is the authentication on loopback (research §5.5);
//! - no compression, no WebSocket, no multipart: nothing but JSON and (from step 5) SSE;
//! - two tower-http guards are hand-written (~50 lines each) because upstream has no equivalent:
//!   the Host allow-list (DNS rebinding) and the bearer check (our `SecretToken`, constant-time).

pub mod agents;
/// Phase B8.8 (schema revision 18): the terminal-agent workflow routes (presets, MCP wiring and
/// writer, review/hunks, adapters/install, history/resume and the receipt-bridge draft).
pub mod agents_workflow;
pub mod attention;
pub mod b5;
/// Schema revision 22: the computer-use routes (Inspect activity + `computer_*` MCP tools).
pub mod computer;
pub mod dap;
pub mod documents;
pub mod egress;
pub mod error;
pub mod events;
pub mod extract;
pub mod files;
pub mod git;
/// Schema revision 25: the offline Help routes.
pub mod help;
pub mod index;
pub mod jobs;
#[cfg(feature = "library")]
pub mod library;
pub mod lsp;
pub mod mcp;
pub mod middleware;
/// Schema revision 25: the engine observability routes (`/v1/status`, `/v1/engine`,
/// `/v1/overview`, `/v1/connect`, `/v1/watch`).
pub mod ops;
pub mod projects;
pub mod receipts;
pub mod recent;
pub mod registry;
/// Gap phase reposcrap (schema revision 28): the native repository-scraper routes.
pub mod reposcrap;
pub mod routes;
pub mod stages;
pub mod terminal;
pub mod verifications;
pub mod workflows;
pub mod workspaces;

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

use axum::Router;
use axum::body::Body;
use axum::extract::DefaultBodyLimit;
use axum::http::Request;
use axum::routing::{delete, get, patch, post, put};
use codedon_api::EngineState;
use codedon_model::{AbsolutePath, Timestamp};
use tokio_util::sync::CancellationToken;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::csrf::{CsrfLayer, ProtectionError};
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::Level;

use crate::config::ServeConfig;
use crate::token::SecretToken;

/// Everything a request handler or a guard can observe about this engine run.
#[derive(Debug)]
pub struct AppState {
    /// The resolved data directory (reported by health and `doctor`).
    pub data_dir: AbsolutePath,
    /// The bound loopback port.
    pub port: u16,
    /// The bearer token for this run (rotated every start).
    pub token: Arc<SecretToken>,
    /// When this run started.
    pub started_at: Timestamp,
    /// Monotonic start instant, for `uptime_ms`.
    pub started: Instant,
    /// The domain layer: registry, fs boundary, watcher and event bus (scaffold step 5).
    pub core: Arc<codedon_core::Core>,
    /// The bounded per-buffer editor sessions (scaffold step 7): the state that makes
    /// `conflict_base` decidable and that holds the three-way merge's base text.
    pub documents: Arc<crate::documents::DocumentRegistry>,
    /// One code index per workspace (scaffold step 8): opened lazily, built in the background.
    pub index: Arc<crate::services::IndexService>,
    /// One language-server pool per workspace (scaffold step 8), with the edit-plan store.
    pub lsp: Arc<crate::services::LspService>,
    /// The agent stack's composition root (scaffold step 10): the ACP service, the observer that
    /// persists and publishes, and the stage/transcript roots.
    pub agents: Arc<crate::agents::AgentRuntime>,
    /// The receipt file store (schema revision 6): receipt/1 documents under `<data>/receipts/`.
    pub receipts: Arc<crate::receipts::ReceiptStore>,
    /// Durable verification objects (schema revision 50).
    pub verifications: Arc<crate::verification::VerificationStore>,
    /// Engine-mediated egress control and ledger (schema revision 51).
    pub egress: Arc<crate::egress::EgressService>,
    /// The phase B3 services: durable jobs, check runs, workflow runs/gates and staged workspaces.
    pub b3: Arc<crate::b3::B3Runtime>,
    /// The phase B4 debugger: adapter detection, the live DAP sessions and their persisted
    /// launch/breakpoint/watch configuration.
    pub dap: Arc<crate::dap::DapService>,
    /// Schema revision 22: the computer-use driver instance, its engine-side safety re-check and
    /// the append-only action log. One per engine run; the driver is selected from the environment
    /// (`CODEDON_COMPUTER_DRIVER=fake|off`, otherwise the native platform driver).
    pub computer: Arc<crate::computer::ComputerService>,
    /// The phase B5 services: tasks, tools, convert, the security scan and recipes.
    pub b5: Arc<crate::b5::B5Runtime>,
    /// The phase B8.7 services: project records/builds, clones/repos and scrapbooks.
    pub b8: Arc<crate::b8::WorkflowRuntime>,
    /// Gap phase reposcrap (schema revision 28): the native repository scraper (`add` → `scan` →
    /// extract → `refresh`, plus search/context/list/report). Replaces the old Python worker.
    pub reposcrap: Arc<crate::reposcrap::ReposcrapRuntime>,
    /// The bounded terminal-preset detection cache (phase B8.8 follow-up): one 60 s snapshot so the
    /// launcher does not re-probe `PATH` on every open, with an explicit `refresh` bypass.
    pub preset_cache: crate::http::agents_workflow::PresetCache,
    /// Schema revision 37: the durable attention dismissal set.
    pub attention: Arc<crate::attention::AttentionStore>,
    /// The MCP Streamable HTTP mount (schema revision 6) and its status row.
    pub mcp: crate::http::mcp::McpMount,
    /// The library consumer (phase B1): one open root, the verify cache and the report cache.
    /// Compiled only with the `library` feature; a core-only engine does not mount the routes.
    /// Shared with the B3 workflow `library.verify` route step.
    #[cfg(feature = "library")]
    pub library: Arc<crate::library::LibraryRuntime>,
    /// The write-behind handle the engine uses to persist registry commands. `None` only in unit
    /// tests that construct a state without storage.
    pub writer: Option<codedon_storage::WriteHandle>,
    /// The lifecycle state, as an [`EngineState`] code (see [`AppState::engine_state`]).
    lifecycle: Arc<AtomicU8>,
    /// The shutdown cause, once one has been requested.
    shutdown: Arc<AtomicU8>,
    /// The root cancellation token: cancelling it ends SSE streams and stops accepting.
    pub cancel: CancellationToken,
    /// Whether the test-only routes exist (never in a production launch).
    pub test_hooks: bool,
}

/// Why the engine is shutting down. Logged once, and carried in the shutdown event from step 5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShutdownReason {
    /// `POST /v1/shutdown` from the shell or `codedond stop`.
    Api = 1,
    /// `Ctrl-C` (Windows console / macOS SIGINT).
    CtrlC = 2,
    /// `SIGTERM` (macOS only; Windows has no SIGTERM).
    Terminate = 3,
    /// The graceful phase exceeded its deadline and connections were aborted.
    Forced = 4,
}

impl ShutdownReason {
    /// The value used by `engine_stopped` logs and (from step 5) the shutdown event.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Api => "api",
            Self::CtrlC => "ctrl_c",
            Self::Terminate => "sigterm",
            Self::Forced => "forced",
        }
    }

    /// Decode the stored code.
    #[must_use]
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::Api),
            2 => Some(Self::CtrlC),
            3 => Some(Self::Terminate),
            4 => Some(Self::Forced),
            _ => None,
        }
    }
}

const NO_SHUTDOWN: u8 = 0;

fn encode_state(state: EngineState) -> u8 {
    match state {
        EngineState::Starting => 0,
        EngineState::Ready => 1,
        EngineState::Degraded => 2,
        EngineState::Stopping => 3,
    }
}

fn decode_state(code: u8) -> EngineState {
    match code {
        0 => EngineState::Starting,
        2 => EngineState::Degraded,
        3 => EngineState::Stopping,
        _ => EngineState::Ready,
    }
}

impl AppState {
    /// Build the state for one engine run.
    #[must_use]
    pub fn new(
        data_dir: AbsolutePath,
        port: u16,
        token: SecretToken,
        started_at: Timestamp,
        core: Arc<codedon_core::Core>,
        writer: Option<codedon_storage::WriteHandle>,
        test_hooks: bool,
    ) -> Self {
        let documents = Arc::new(crate::documents::DocumentRegistry::new());
        let index = crate::services::IndexService::new(Arc::clone(&core));
        let cancel = CancellationToken::new();
        let token_hex = token.to_hex();
        let agents = crate::agents::AgentRuntime::new(
            Arc::clone(&core),
            &data_dir,
            writer.clone(),
            cancel.clone(),
        );
        let receipts = crate::receipts::ReceiptStore::new(&data_dir, writer.clone());
        let verifications = Arc::new(crate::verification::VerificationStore::new(
            std::path::Path::new(data_dir.as_str()),
        ));
        let egress = Arc::new(crate::egress::EgressService::new(std::path::Path::new(
            data_dir.as_str(),
        )));
        // Phase B1's one open library runtime. It is built once and shared by the `/v1/library`
        // routes, the B5 scaffold/vend paths and the B3 workflow `library.verify` route step, so
        // there is one catalog/verify cache and one open root per engine run.
        #[cfg(feature = "library")]
        let library = Arc::new(crate::library::LibraryRuntime::from_env());
        let b3 = crate::b3::B3Runtime::start(
            Arc::clone(&core),
            writer.clone(),
            Arc::clone(&receipts),
            #[cfg(feature = "library")]
            Some(Arc::clone(&library)),
        );
        // The LSP service is built after the job runner (a safe code-lens runnable becomes a durable
        // job) and after the debugger service (a code-lens debug runnable builds one executable and
        // starts a real DAP session through it; docs/gaps-code-lens-debug.md).
        let dap = crate::dap::DapService::new(Arc::clone(&core), &data_dir);
        let lsp = crate::services::LspService::new(
            Arc::clone(&core),
            Arc::clone(&b3.jobs),
            Arc::clone(&dap),
        );
        // Schema revision 22: one computer-use runtime per engine run (driver + action log).
        let computer = Arc::new(crate::computer::ComputerService::start(&data_dir));
        let b5 = crate::b5::B5Runtime::start(
            Arc::clone(&core),
            Arc::clone(&b3.jobs),
            writer.clone(),
            #[cfg(feature = "library")]
            library.library().ok(),
        );
        let attention = Arc::new(crate::attention::AttentionStore::load(&data_dir));
        let mcp = crate::http::mcp::McpMount::new(port, token_hex, cancel.clone());
        // Phase B8.7: the project/clone/scrapbook orchestration runtime sits above B5 (it reuses
        // its workspace resolution and library handle) and the B3 job runner (every long action is
        // a durable native job).
        let b8 = crate::b8::WorkflowRuntime::start(
            Arc::clone(&core),
            Arc::clone(&b3.jobs),
            Arc::clone(&b5),
        );
        // Gap phase reposcrap (schema revision 28): the native repository scraper's runtime. It
        // owns `<data>/reposcrap` and the search index, and submits every long action as a B3 job.
        let reposcrap = crate::reposcrap::ReposcrapRuntime::start(&core, Arc::clone(&b3.jobs));
        Self {
            data_dir,
            port,
            token: Arc::new(token),
            started_at,
            started: Instant::now(),
            core,
            documents,
            index,
            lsp,
            agents,
            receipts,
            verifications,
            egress,
            b3,
            dap,
            computer,
            b5,
            b8,
            reposcrap,
            attention,
            preset_cache: crate::http::agents_workflow::PresetCache::new(),
            mcp,
            #[cfg(feature = "library")]
            library,
            writer,
            lifecycle: Arc::new(AtomicU8::new(encode_state(EngineState::Starting))),
            shutdown: Arc::new(AtomicU8::new(NO_SHUTDOWN)),
            cancel,
            test_hooks,
        }
    }

    /// The current lifecycle state.
    #[must_use]
    pub fn engine_state(&self) -> EngineState {
        decode_state(self.lifecycle.load(Ordering::SeqCst))
    }

    /// Set the lifecycle state.
    pub fn set_engine_state(&self, state: EngineState) {
        self.lifecycle.store(encode_state(state), Ordering::SeqCst);
    }

    /// Milliseconds since the engine started (saturating, never panics).
    #[must_use]
    pub fn uptime_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// The shutdown cause, or `None` while running.
    #[must_use]
    pub fn shutdown_reason(&self) -> Option<ShutdownReason> {
        ShutdownReason::from_code(self.shutdown.load(Ordering::SeqCst))
    }

    /// Request shutdown: record the first cause, mark `stopping`, cancel the root token.
    pub fn request_shutdown(&self, reason: ShutdownReason) {
        let _ = self.shutdown.compare_exchange(
            NO_SHUTDOWN,
            reason as u8,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
        self.set_engine_state(EngineState::Stopping);
        self.reposcrap.shutdown();
        self.cancel.cancel();
    }
}

/// Build the `/v1` router for one engine run.
///
/// Two protected groups share the host/token/contract/CSRF/body guards:
///
/// - the ordinary JSON routes, inside the 30 s `TimeoutLayer`;
/// - `GET /v1/events` **outside** the timeout layer (research §9.5: a request deadline would kill
///   the SSE stream), still authenticated and contract-headered.
///
/// The test-only routes are added only when [`AppState::test_hooks`] is set; in a production launch
/// they do not exist and their paths fall through to the authenticated 404.
pub fn build_router(state: Arc<AppState>, config: &ServeConfig) -> Router {
    let mut protected: Router<Arc<AppState>> = Router::new()
        .route(routes::SHUTDOWN_PATH, post(routes::shutdown))
        // ── engine observability (schema revision 25) ──────────────────────────────────
        // Read-only status/engine/overview/connect/watch and the offline Help catalog. All are
        // token+contract protected like every route except `/v1/health`.
        .route(ops::STATUS_PATH, get(ops::status))
        .route(ops::ENGINE_PATH, get(ops::engine))
        .route(ops::OVERVIEW_PATH, get(ops::overview))
        .route(ops::CONNECT_PATH, get(ops::connect))
        .route(ops::WATCH_PATH, get(ops::watch))
        .route(help::HELP_PATH, get(help::index))
        .route(help::HELP_TOPIC_PATH, get(help::topic))
        // ── workspaces (scaffold step 5) ────────────────────────────────────────────────
        .route(
            workspaces::WORKSPACES_PATH,
            get(workspaces::list).post(workspaces::create),
        )
        .route(workspaces::WORKSPACE_PATH, get(workspaces::get))
        .route(workspaces::WORKSPACE_OPEN_PATH, post(workspaces::open))
        .route(workspaces::WORKSPACE_CLOSE_PATH, post(workspaces::close))
        .route(workspaces::WORKSPACE_TRUST_PATH, post(workspaces::trust))
        // ── files ──────────────────────────────────────────────────────────────────────
        .route(files::FILES_PATH, get(files::list))
        .route(files::FILES_STAT_PATH, get(files::stat))
        .route(files::FILES_READ_PATH, get(files::read))
        .route(
            files::FILES_WRITE_PATH,
            put(files::write).layer(DefaultBodyLimit::max(crate::config::WRITE_BODY_LIMIT_BYTES)),
        )
        .route(files::FILES_RENAME_PATH, post(files::rename))
        // Phase B8.3/B8.4: the Explorer's mutation verbs and the two plans (replace dry run,
        // rename_batch preview) — both refuse to write unless the request says to.
        .route(files::FILES_MKDIR_PATH, post(files::mkdir))
        .route(files::FILES_DELETE_PATH, post(files::delete))
        .route(files::FILES_REPLACE_PATH, post(files::replace))
        .route(files::FILES_RENAME_BATCH_PATH, post(files::rename_batch))
        .route(files::FILES_FIND_PATH, get(files::find))
        // ── git (schema revision 15, phase B8.1): the SCM panel ─────────────────────────
        .route(git::GIT_STATUS_PATH, get(git::status))
        .route(git::GIT_DIFF_PATH, get(git::diff))
        .route(git::GIT_COMPARE_PATH, get(git::compare))
        .route(git::GIT_HUNKS_PATH, get(git::hunks).post(git::decide_hunk))
        .route(git::GIT_STAGE_PATH, post(git::stage))
        .route(git::GIT_UNSTAGE_PATH, post(git::unstage))
        .route(git::GIT_COMMIT_PATH, post(git::commit))
        .route(git::GIT_CHECKOUT_PATH, post(git::checkout))
        .route(git::GIT_LOG_PATH, get(git::log))
        .route(git::GIT_BRANCHES_PATH, get(git::branches))
        // ── git inspector + line decisions (schema revision 27, the SCM gap phase) ─────
        .route(git::GIT_INFO_PATH, get(git::info))
        .route(git::GIT_LINE_DECISION_PATH, post(git::decide_lines))
        .route(git::GIT_OUTLINE_PATH, get(git::outline))
        .route(git::GIT_BLAME_PATH, get(git::blame))
        .route(git::GIT_HISTORY_PATH, get(git::history))
        .route(git::GIT_COMMIT_DETAIL_PATH, get(git::commit_detail))
        .route(git::GIT_SHOW_PATH, get(git::show))
        .route(git::GIT_REMOTES_PATH, get(git::remotes))
        .route(git::GIT_FETCH_PATH, post(git::fetch))
        .route(git::GIT_PULL_PATH, post(git::pull))
        .route(git::GIT_PUSH_PATH, post(git::push))
        // ── git branch management and durable remote-job results (schema revision 31) ────────
        .route(git::GIT_BRANCH_CREATE_PATH, post(git::branch_create))
        .route(git::GIT_BRANCH_RENAME_PATH, post(git::branch_rename))
        .route(git::GIT_BRANCH_DELETE_PATH, post(git::branch_delete))
        .route(git::GIT_BRANCH_UPSTREAM_PATH, post(git::branch_upstream))
        .route(git::GIT_REMOTE_JOB_PATH, get(git::remote_job))
        // ── tags, worktrees and submodules (gap phase tags/worktrees/submodules) ──────────────
        .route(git::GIT_TAGS_PATH, get(git::tags).post(git::tag_create))
        .route(git::GIT_TAG_DELETE_PATH, post(git::tag_delete))
        .route(
            git::GIT_WORKTREES_PATH,
            get(git::worktrees).post(git::worktree_add),
        )
        .route(git::GIT_WORKTREE_REMOVE_PATH, post(git::worktree_remove))
        .route(git::GIT_WORKTREE_PRUNE_PATH, post(git::worktree_prune))
        .route(git::GIT_SUBMODULES_PATH, get(git::submodules))
        .route(git::GIT_SUBMODULE_INIT_PATH, post(git::submodule_init))
        .route(git::GIT_SUBMODULE_UPDATE_PATH, post(git::submodule_update))
        .route(git::GIT_SUBMODULE_SYNC_PATH, post(git::submodule_sync))
        // ── merge-conflict editor (gap phase merge-conflict editor) ──────────────────────────
        .route(git::GIT_CONFLICTS_PATH, get(git::conflicts))
        .route(git::GIT_CONFLICT_PATH, get(git::conflict_data))
        .route(git::GIT_CONFLICT_RESOLVE_PATH, post(git::conflict_resolve))
        .route(git::GIT_CONFLICT_ACTION_PATH, post(git::conflict_action))
        .route(git::GIT_CONFLICT_ABORT_PATH, post(git::conflict_abort))
        .route(
            git::GIT_CONFLICT_CONTINUE_PATH,
            post(git::conflict_continue),
        )
        // ── history operations (schema revision 43) ─────────────────────────────────────────
        .route(git::GIT_OPERATION_PATH, post(git::operation))
        .route(git::GIT_REVERT_PATH, post(git::revert))
        // ── documents (scaffold step 7): the editor seam ───────────────────────────────
        // The save route gets its own, larger body limit: the request carries the decoded text of a
        // T2 document (up to 64 MiB) as JSON, and the default 16 MiB limit would refuse it before
        // the handler could enforce the tier cap (research E61).
        .route(documents::DOCUMENT_OPEN_PATH, post(documents::open))
        .route(
            documents::DOCUMENT_SAVE_PATH,
            put(documents::save).layer(DefaultBodyLimit::max(
                crate::config::DOCUMENT_BODY_LIMIT_BYTES,
            )),
        )
        .route(documents::DOCUMENT_MERGE_PATH, post(documents::merge))
        .route(documents::DOCUMENT_CLOSE_PATH, post(documents::close))
        .route(documents::DOCUMENT_CONVERT_PATH, post(documents::convert))
        .route(documents::DOCUMENT_WINDOW_PATH, get(documents::window))
        // ── recent files (schema revision 13, phase B6): the quick-open/Home feed ────────
        .route(recent::RECENT_FILES_PATH, get(recent::files))
        // ── events: the JSON replay is an ordinary request; the stream is not ──────────
        .route(events::EVENTS_REPLAY_PATH, get(events::replay))
        // ── index and search (scaffold step 8, schema revision 5) ──────────────────────
        .route(index::INDEX_STATUS_PATH, get(index::status))
        .route(index::INDEX_REBUILD_PATH, post(index::rebuild))
        .route(index::SEARCH_CONTENT_PATH, post(index::content))
        .route(index::SEARCH_SYMBOLS_PATH, get(index::symbols))
        .route(index::SEARCH_PATHS_PATH, get(index::paths))
        // ── lsp (scaffold step 8, schema revision 5): a server pool per workspace ───────
        .route(lsp::LSP_SERVERS_PATH, get(lsp::servers))
        .route(lsp::LSP_RESTART_PATH, post(lsp::restart))
        .route(lsp::LSP_REQUEST_PATH, post(lsp::request))
        .route(lsp::LSP_DID_OPEN_PATH, post(lsp::did_open))
        .route(lsp::LSP_DID_CHANGE_PATH, post(lsp::did_change))
        .route(lsp::LSP_DID_CLOSE_PATH, post(lsp::did_close))
        .route(lsp::LSP_EDIT_PREVIEW_PATH, post(lsp::edit_preview))
        .route(lsp::LSP_EDIT_APPLY_PATH, post(lsp::edit_apply))
        // Phase B8.5 follow-up: the LSP depth overlays and the config/import surface.
        .route(
            lsp::LSP_WORKSPACE_SYMBOLS_PATH,
            post(lsp::workspace_symbols),
        )
        .route(lsp::LSP_INLAY_HINTS_PATH, post(lsp::inlay_hints))
        .route(lsp::LSP_SEMANTIC_TOKENS_PATH, post(lsp::semantic_tokens))
        .route(lsp::LSP_CONFIG_PATH, get(lsp::config).put(lsp::set_config))
        .route(lsp::LSP_CONFIG_IMPORT_PATH, post(lsp::import_config))
        .route(lsp::LSP_CONFIG_DETECT_PATH, post(lsp::detect))
        .route(lsp::LSP_CODE_LENSES_PATH, post(lsp::code_lenses))
        .route(lsp::LSP_EXECUTE_COMMAND_PATH, post(lsp::execute_command))
        .route(lsp::LSP_PULL_DIAGNOSTICS_PATH, post(lsp::pull_diagnostics))
        // Schema revision 44: the code-lens Debug action is a durable B3 build job plus an
        // engine-held mapping that starts the DAP session when the build settles.
        .route(lsp::LSP_DEBUG_LENS_START_PATH, post(lsp::debug_lens_start))
        .route(lsp::LSP_DEBUG_LENS_STATUS_PATH, get(lsp::debug_lens_status))
        // ── durable attention (schema revision 37) ───────────────────────────────────────
        .route("/v1/attention", get(attention::list))
        .route("/v1/attention/dismiss", post(attention::dismiss))
        // ── agents (schema revision 6, scaffold step 10) ─────────────────────────────────
        .route(
            agents::AGENT_SESSIONS_PATH,
            get(agents::sessions).post(agents::start),
        )
        .route(
            agents::AGENT_SESSION_PATH,
            get(agents::get).delete(agents::close),
        )
        .route(agents::AGENT_CHECKPOINT_PATH, get(agents::checkpoint))
        .route(
            agents::AGENT_CHECKPOINT_UNDO_PATH,
            post(agents::checkpoint_undo),
        )
        .route(agents::AGENT_RESTART_PATH, post(agents::restart))
        .route(
            agents::AGENT_POLICY_REPLAY_PATH,
            post(agents::policy_replay),
        )
        .route(agents::AGENT_PROMPTS_PATH, post(agents::prompts))
        .route(
            agents::AGENT_PLAN_PATH,
            get(agents::plan_get).put(agents::plan_write),
        )
        .route(agents::AGENT_PLAN_APPROVE_PATH, post(agents::plan_approve))
        .route(agents::AGENT_PLAN_START_PATH, post(agents::plan_start))
        .route(agents::AGENT_CANCEL_PATH, post(agents::cancel))
        .route(agents::AGENT_EVENTS_PATH, get(agents::events))
        .route(agents::AGENT_TURN_EVIDENCE_PATH, get(agents::turn_evidence))
        .route(
            agents::AGENT_QUEUE_PATH,
            get(agents::queue).delete(agents::queue_clear),
        )
        .route(
            agents::AGENT_QUEUE_ITEM_PATH,
            patch(agents::queue_edit).delete(agents::queue_remove),
        )
        .route(
            agents::AGENT_QUEUE_REORDER_PATH,
            post(agents::queue_reorder),
        )
        .route(agents::AGENT_QUEUE_RETRY_PATH, post(agents::queue_retry))
        .route(
            agents::AGENT_PERMISSIONS_PATH,
            get(agents::permissions).post(agents::answer_permission),
        )
        .route(agents::AGENT_DIFF_PATH, get(agents::diff))
        .route(agents::AGENT_APPLY_PATH, post(agents::apply))
        .route(agents::AGENT_DISCARD_PATH, post(agents::discard))
        .route(agents::AGENT_HARNESSES_PATH, get(agents::harnesses))
        .route(agents::AGENT_PROBE_PATH, get(agents::probe))
        .route(agents::AGENT_TIERS_PATH, get(agents::tiers))
        .route(agents::AGENT_LIMITS_PATH, get(agents::limits))
        // ── agents terminal-launch + review workflow (schema revision 18, phase B8.8) ───────────
        .route(
            agents_workflow::AGENT_PRESETS_PATH,
            get(agents_workflow::presets),
        )
        .route(agents_workflow::AGENT_MCP_PATH, get(agents_workflow::mcp))
        .route(
            agents_workflow::AGENT_CONFIG_PATH,
            post(agents_workflow::config),
        )
        .route(
            agents_workflow::AGENT_REVIEW_PATH,
            get(agents_workflow::review),
        )
        .route(
            agents_workflow::AGENT_REVIEW_HUNKS_PATH,
            get(agents_workflow::review_hunks).post(agents_workflow::decide_review_hunk),
        )
        .route(
            agents_workflow::AGENT_ADAPTERS_PATH,
            get(agents_workflow::adapters),
        )
        .route(
            agents_workflow::AGENT_ADAPTER_INSTALL_PATH,
            post(agents_workflow::install_adapter),
        )
        .route(
            agents_workflow::AGENT_HISTORY_PATH,
            get(agents_workflow::history),
        )
        .route(
            agents_workflow::AGENT_SESSION_HISTORY_PATH,
            get(agents_workflow::session_history),
        )
        .route(
            agents_workflow::AGENT_SESSION_RESUME_PATH,
            post(agents_workflow::resume_session),
        )
        .route(
            agents_workflow::AGENT_RECEIPT_DRAFT_PATH,
            post(agents_workflow::receipt_draft),
        )
        // ── receipts (schema revision 9, phase B2): the evidence lifecycle ───────────────
        .route(
            receipts::RECEIPTS_PATH,
            get(receipts::list).post(receipts::create),
        )
        .route(
            receipts::KEYS_PATH,
            get(receipts::keys_list).post(receipts::keys_generate),
        )
        .route(receipts::KEY_TRUST_PATH, post(receipts::keys_trust))
        .route(receipts::KEY_PATH, delete(receipts::keys_remove))
        .route(receipts::NOTES_PATH, get(receipts::notes_status))
        .route(receipts::NOTES_FETCH_PATH, post(receipts::notes_fetch))
        .route(receipts::NOTES_PUSH_PATH, post(receipts::notes_push))
        .route(
            receipts::RECEIPT_PATH,
            get(receipts::get).delete(receipts::delete),
        )
        .route(receipts::RECEIPT_COLLECT_PATH, post(receipts::collect))
        .route(receipts::RECEIPT_RECHECK_PATH, post(receipts::recheck))
        .route(receipts::RECEIPT_VERIFY_PATH, post(receipts::verify))
        .route(
            verifications::VERIFICATIONS_PATH,
            get(verifications::list).post(verifications::run),
        )
        .route(verifications::VERIFICATION_PATH, get(verifications::get))
        .route(
            verifications::VERIFICATION_ATTACH_PATH,
            post(verifications::attach),
        )
        .route(
            egress::EGRESS_PATH,
            get(egress::status).put(egress::set_mode),
        )
        .route(egress::EGRESS_LEDGER_PATH, get(egress::ledger))
        .route(receipts::RECEIPT_EXPORT_PATH, post(receipts::export))
        .route(receipts::RECEIPT_SIGN_PATH, post(receipts::sign))
        .route(
            receipts::RECEIPT_ATTACHMENTS_PATH,
            get(receipts::attachments_get).post(receipts::attachments_post),
        )
        // ── mcp (schema revision 6): the mount, its status row and the measured verify ──
        .route(mcp::MCP_PATH, get(mcp::status).post(mcp::rpc))
        .route(mcp::MCP_VERIFY_PATH, post(mcp::verify))
        // ── phase B3 (schema revision 10): jobs, checks, workflows, stages ─────────────
        .route(jobs::JOBS_PATH, get(jobs::list))
        .route(jobs::JOB_PATH, get(jobs::get))
        .route(jobs::JOB_CANCEL_PATH, post(jobs::cancel))
        .route(jobs::JOB_RETRY_PATH, post(jobs::retry))
        .route(jobs::JOB_LOG_PATH, get(jobs::log))
        .route(
            jobs::CHECKS_PATH,
            get(jobs::list_checks).post(jobs::start_check),
        )
        .route(jobs::CHECK_PATH, get(jobs::get_check))
        .route(workflows::WORKFLOWS_PATH, get(workflows::list))
        .route(workflows::WORKFLOW_RUNS_PATH, get(workflows::runs))
        .route(workflows::WORKFLOW_RUN_PATH, post(workflows::run))
        .route(workflows::WORKFLOW_RUN_DETAIL_PATH, get(workflows::get_run))
        .route(
            workflows::WORKFLOW_RUN_CANCEL_PATH,
            post(workflows::cancel_run),
        )
        .route(
            workflows::WORKFLOW_RUN_RESUME_PATH,
            post(workflows::resume_run),
        )
        .route(workflows::WORKFLOW_GATE_PATH, post(workflows::decide_gate))
        .route(stages::STAGES_PATH, get(stages::list).post(stages::create))
        .route(stages::STAGE_PATH, get(stages::get).delete(stages::delete))
        .route(stages::STAGE_DIFF_PATH, get(stages::diff))
        .route(stages::STAGE_APPLY_PATH, post(stages::apply))
        .route(stages::STAGE_DISCARD_PATH, post(stages::discard))
        .route(stages::STAGE_REFRESH_PATH, post(stages::refresh))
        .route(stages::STAGE_PROBE_PATH, post(stages::probe))
        // ── phase B4c (schema revision 21): the attach process browser ─────────────────
        .route(dap::DAP_PROCESSES_PATH, get(dap::processes))
        // ── phase B4 (schema revision 11): the debugger ─────────────────────────────────
        .route(dap::DAP_ADAPTERS_PATH, get(dap::adapters))
        .route(dap::DAP_CONFIG_PATH, get(dap::config).put(dap::set_config))
        .route(dap::DAP_SESSIONS_PATH, get(dap::sessions).post(dap::create))
        .route(dap::DAP_SESSION_PATH, get(dap::get).delete(dap::close))
        .route(dap::DAP_BREAKPOINTS_PATH, post(dap::breakpoints))
        .route(dap::DAP_THREADS_PATH, get(dap::threads))
        .route(dap::DAP_STACK_PATH, get(dap::stack))
        .route(dap::DAP_SCOPES_PATH, get(dap::scopes))
        .route(dap::DAP_EVALUATE_PATH, post(dap::evaluate))
        .route(dap::DAP_STEP_PATH, post(dap::step))
        .route(dap::DAP_RESTART_PATH, post(dap::restart))
        .route(dap::DAP_SOURCE_PATH, post(dap::source))
        // ── phase B4b (schema revision 19): debugger depth ───────────────────────────────
        .route(dap::DAP_CONFIG_IMPORT_PATH, post(dap::import_config))
        // ── schema revision 45: compound launch configurations ───────────────────────────
        .route(dap::DAP_COMPOUND_START_PATH, post(dap::start_compound))
        .route(
            dap::DAP_VARIABLES_PATH,
            get(dap::variables).post(dap::set_variable),
        )
        .route(
            dap::DAP_EXCEPTION_BREAKPOINTS_PATH,
            post(dap::exception_breakpoints),
        )
        .route(
            dap::DAP_FUNCTION_BREAKPOINTS_PATH,
            post(dap::function_breakpoints),
        )
        // ── gaps-dap-source (schema revision 26): source-pane editing depth ─────────────
        .route(dap::DAP_INLINE_VALUES_PATH, post(dap::inline_values))
        .route(dap::DAP_RUN_TO_CURSOR_PATH, post(dap::run_to_cursor))
        // ── phase B5 (schema revision 12): tasks, tools, convert, scan, recipes ────────
        .route(b5::TASKS_PATH, get(b5::tasks))
        .route(b5::TASK_RUN_PATH, post(b5::run_task))
        .route(b5::TOOLS_PATH, get(b5::tools))
        .route(b5::TOOLS_CONSENT_PATH, post(b5::consent))
        .route(b5::TOOL_PATH, get(b5::tool))
        .route(b5::TOOL_RUN_PATH, post(b5::run_tool))
        .route(b5::CONVERT_CAPABILITIES_PATH, get(b5::convert_capabilities))
        .route(b5::CONVERT_PATH, post(b5::convert))
        // Phase B1b (schema revision 20): the rest of the fmtmcp family, so the MCP server can
        // declare `fmt_*` instead of refusing it.
        .route(b5::CONVERT_DETECT_PATH, post(b5::convert_detect))
        .route(b5::CONVERT_INSPECT_PATH, post(b5::convert_inspect))
        .route(b5::CONVERT_EXTRACT_PATH, post(b5::convert_extract))
        .route(b5::CONVERT_FILE_PATH, post(b5::convert_file))
        .route(
            b5::SECURITY_SCAN_PATH,
            get(b5::scan_get).post(b5::scan_post),
        )
        .route(b5::RECIPES_PATH, get(b5::recipes))
        .route(b5::RECIPE_PATH, get(b5::recipe))
        .route(b5::RECIPE_RUN_PATH, post(b5::run_recipe))
        // ── terminal (schema revision 7): the bounded proxy to codedon-terminald ────────
        .route(terminal::TERMINAL_SESSIONS_PATH, get(terminal::list))
        // Schema revision 14 (phase B8.2): the control verbs an out-of-process agent needs to own a
        // session the shell also uses. Same daemon client, no second terminal implementation.
        .route(terminal::TERMINAL_CREATE_PATH, post(terminal::create))
        .route(terminal::TERMINAL_SCREEN_PATH, get(terminal::screen))
        .route(terminal::TERMINAL_INPUT_PATH, post(terminal::input))
        .route(terminal::TERMINAL_WAIT_PATH, post(terminal::wait))
        .route(terminal::TERMINAL_SPLIT_PATH, post(terminal::split))
        .route(terminal::TERMINAL_RENAME_PATH, post(terminal::rename))
        .route(terminal::TERMINAL_FOCUS_PATH, post(terminal::focus))
        .route(terminal::TERMINAL_RESIZE_PATH, post(terminal::resize))
        .route(
            terminal::TERMINAL_TRANSCRIPT_PATH,
            get(terminal::transcript),
        )
        .route(terminal::TERMINAL_SESSION_PATH, delete(terminal::close))
        // ── computer use (schema revision 22): the Inspect activity + `computer_*` MCP tools ──
        // The driver is the `codedon-computer` crate; the engine re-checks target policy, requires
        // per-call consent for T2 and appends every mutation to `<data>/computer-audit.jsonl`.
        .route(computer::STATUS_PATH, get(computer::status))
        .route(computer::APPS_PATH, get(computer::apps))
        .route(computer::WINDOWS_PATH, get(computer::windows))
        .route(computer::TREE_PATH, post(computer::tree))
        .route(computer::SCREENSHOT_PATH, get(computer::screenshot))
        .route(computer::ACTION_PATH, post(computer::action))
        .route(computer::TYPE_PATH, post(computer::type_text))
        .route(computer::KEY_PATH, post(computer::key))
        .route(computer::WAIT_PATH, post(computer::wait))
        .route(computer::AUDIT_PATH, get(computer::audit));

    // ── library (schema revision 8, phase B1): the consumer's read surface + two write paths ──
    #[cfg(feature = "library")]
    {
        use axum::routing::get as library_get;
        protected = protected
            .route(library::LIBRARY_STATUS_PATH, library_get(library::status))
            .route(library::LIBRARY_ENTRIES_PATH, library_get(library::entries))
            .route(library::LIBRARY_ENTRY_PATH, library_get(library::entry))
            .route(library::LIBRARY_FILE_PATH, library_get(library::file))
            .route(library::LIBRARY_CONTEXT_PATH, library_get(library::context))
            .route(
                library::LIBRARY_EVIDENCE_PATH,
                library_get(library::evidence),
            )
            .route(library::LIBRARY_EXTRAS_PATH, library_get(library::extras))
            .route(library::LIBRARY_EXTRA_PATH, library_get(library::extra))
            .route(library::LIBRARY_PLAN_PATH, library_get(library::plan))
            .route(library::LIBRARY_BUNDLES_PATH, library_get(library::bundles))
            .route(library::LIBRARY_FORMATS_PATH, library_get(library::formats))
            .route(library::LIBRARY_CLAIMS_PATH, library_get(library::claims))
            .route(
                library::LIBRARY_ATTRIBUTION_PATH,
                library_get(library::attribution),
            )
            .route(library::LIBRARY_REPORT_PATH, library_get(library::report))
            .route(
                library::LIBRARY_REPORT_PDF_PATH,
                library_get(library::report_pdf),
            )
            .route(
                library::LIBRARY_REPORT_HTML_PATH,
                library_get(library::report_html),
            )
            .route(
                library::LIBRARY_REPORT_MD_PATH,
                library_get(library::report_md),
            )
            .route(library::LIBRARY_COPY_PATH, post(library::copy))
            .route(
                library::LIBRARY_LICENCE_BUNDLE_PATH,
                post(library::licence_bundle),
            )
            .route(library::LIBRARY_VERIFY_PATH, post(library::verify))
            .route(b5::LIBRARY_SCAFFOLD_PATH, post(b5::scaffold))
            .route(b5::LIBRARY_VEND_PATH, post(b5::vend));
    }

    // ── phase B8.7 (schema revision 17): projects, clones/repos and scrapbooks ─────────────
    protected = protected
        .route(
            projects::PROJECTS_PATH,
            get(projects::list_projects).post(projects::create_project),
        )
        .route(
            projects::PROJECT_PATH,
            get(projects::get_project).delete(projects::delete_project),
        )
        .route(
            projects::PROJECT_REBUILD_PATH,
            post(projects::rebuild_project),
        )
        .route(
            projects::PROJECT_UPDATE_PATH,
            post(projects::update_project),
        )
        .route(
            projects::PROJECT_SPEC_PATH,
            get(projects::get_project_spec).post(projects::set_project_spec),
        )
        .route(
            projects::PROJECT_DOWNLOAD_PATH,
            get(projects::download_project),
        )
        .route(projects::PROJECT_BUNDLE_PATH, get(projects::project_bundle))
        .route(
            projects::PROJECT_LICENCE_BUNDLE_PATH,
            post(projects::project_licence_bundle),
        )
        .route(projects::REPOS_PATH, post(projects::import_repo))
        // Phase B1b (schema revision 20): the native repository scraper.
        .route(
            projects::REPO_INDEX_PATH,
            get(projects::list_repo_indexes).post(projects::create_repo_index),
        )
        .route(
            projects::REPO_INDEX_ID_PATH,
            get(projects::get_repo_index).delete(projects::delete_repo_index),
        )
        // Gap phase reposcrap (schema revision 28): the native four-phase repository scraper.
        .route(
            reposcrap::SCRAP_PATH,
            get(reposcrap::list).post(reposcrap::add),
        )
        .route(reposcrap::SCRAP_SEARCH_PATH, get(reposcrap::search))
        .route(
            reposcrap::SCRAP_BOOK_PATH,
            get(reposcrap::get).delete(reposcrap::delete),
        )
        .route(reposcrap::SCRAP_SCAN_PATH, post(reposcrap::scan))
        .route(reposcrap::SCRAP_EXTRACT_PATH, post(reposcrap::extract))
        .route(reposcrap::SCRAP_REFRESH_PATH, post(reposcrap::refresh))
        .route(reposcrap::SCRAP_REINDEX_PATH, post(reposcrap::reindex))
        .route(reposcrap::SCRAP_CHECK_PATH, post(reposcrap::check))
        .route(reposcrap::SCRAP_WATCH_PATH, post(reposcrap::watch))
        .route(reposcrap::SCRAP_CONTEXT_PATH, get(reposcrap::context))
        .route(reposcrap::SCRAP_REPORT_MD_PATH, get(reposcrap::report_md))
        .route(reposcrap::SCRAP_REPORT_PDF_PATH, get(reposcrap::report_pdf))
        .route(
            projects::CLONES_PATH,
            get(projects::list_clones).post(projects::create_clone),
        )
        .route(projects::CLONE_PATH, delete(projects::delete_clone))
        .route(projects::CLONE_PULL_PATH, post(projects::pull_clone))
        .route(
            projects::CLONE_CHECKOUT_PATH,
            post(projects::checkout_clone),
        )
        .route(
            projects::SCRAPBOOKS_PATH,
            get(projects::list_scrapbooks).post(projects::create_scrapbook),
        )
        .route(
            projects::SCRAPBOOK_PATH,
            get(projects::get_scrapbook).delete(projects::delete_scrapbook),
        )
        .route(projects::SCRAPBOOK_ADD_PATH, post(projects::add_scrapbook))
        .route(
            projects::SCRAPBOOK_IMPORT_PATH,
            post(projects::import_scrapbook),
        )
        .route(
            projects::SCRAPBOOK_REMOVE_PATH,
            post(projects::remove_scrapbook),
        )
        .route(
            projects::SCRAPBOOK_REPORT_MD_PATH,
            get(projects::scrapbook_report_md),
        )
        .route(
            projects::SCRAPBOOK_REPORT_PDF_PATH,
            get(projects::scrapbook_report_pdf),
        )
        .route(
            projects::SCRAPBOOK_BUNDLE_PATH,
            get(projects::scrapbook_bundle),
        );

    if state.test_hooks {
        protected = protected
            .route(routes::TEST_EFFECT_PATH, post(routes::test_effect))
            .route(routes::TEST_HOLD_PATH, get(routes::test_hold))
            .route(routes::TEST_PANIC_PATH, get(routes::test_panic));
    }

    let protected = protected
        // Innermost: the body guards, inside csrf (brief order: csrf before the body limits).
        .layer(DefaultBodyLimit::max(config.body_limit_bytes))
        .layer(TimeoutLayer::with_status_code(
            axum::http::StatusCode::REQUEST_TIMEOUT,
            config.body_deadline,
        ))
        .layer(CsrfLayer::new().with_rejection_response(
            |_error: ProtectionError| -> axum::response::Response {
                middleware::cross_origin_rejection()
            },
        ))
        .layer(axum::middleware::from_fn(middleware::contract_guard))
        .layer(axum::middleware::from_fn_with_state(
            Arc::clone(&state),
            middleware::token_guard,
        ));

    // The SSE stream: same guards, **no** TimeoutLayer. Keep-alive is 15 s and the stream ends
    // when the root cancellation token fires (shutdown), which is what lets graceful shutdown
    // drain instead of waiting forever.
    let streaming = Router::new()
        .route(events::EVENTS_PATH, get(events::stream))
        .layer(DefaultBodyLimit::max(config.body_limit_bytes))
        .layer(CsrfLayer::new().with_rejection_response(
            |_error: ProtectionError| -> axum::response::Response {
                middleware::cross_origin_rejection()
            },
        ))
        .layer(axum::middleware::from_fn(middleware::contract_guard))
        .layer(axum::middleware::from_fn_with_state(
            Arc::clone(&state),
            middleware::token_guard,
        ));

    let public: Router<Arc<AppState>> =
        Router::new().route(routes::HEALTH_PATH, get(routes::health));

    public
        .merge(protected)
        .merge(streaming)
        .fallback(error::not_found)
        .method_not_allowed_fallback(error::method_not_allowed)
        .layer(axum::middleware::from_fn_with_state(
            Arc::clone(&state),
            middleware::host_guard,
        ))
        .layer(CatchPanicLayer::custom(middleware::panic_response))
        // The tracing layer: one span per request with a time-ordered id (uuid v7) and an `info`
        // completion line. Header capture is off (TraceLayer's default), so the `Authorization`
        // header can never appear in a log line (research §10.1, risk Q9).
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(|request: &Request<Body>| {
                    let request_id = uuid::Uuid::now_v7();
                    tracing::info_span!(
                        "request",
                        request_id = %request_id,
                        method = %request.method(),
                        path = %request.uri().path(),
                    )
                })
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::{AppState, ShutdownReason};
    use codedon_api::EngineState;
    use codedon_model::{AbsolutePath, Timestamp};

    fn state() -> AppState {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let data_dir =
            AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("absolute path");
        let started_at = Timestamp::parse("2026-12-02T11:22:33.123Z").expect("timestamp");
        // The state's core needs a tokio runtime for its watcher pump; this helper is only used by
        // the `#[tokio::test]`s below.
        let core =
            codedon_core::Core::start(codedon_core::CoreConfig::new(data_dir.clone(), started_at))
                .expect("core");
        AppState::new(
            data_dir,
            1234,
            crate::token::SecretToken::generate().expect("token"),
            started_at,
            core,
            None,
            false,
        )
    }

    #[tokio::test]
    async fn lifecycle_starts_starting_and_becomes_stopping_on_shutdown() {
        let state = state();
        assert_eq!(state.engine_state(), EngineState::Starting);
        state.set_engine_state(EngineState::Ready);
        assert_eq!(state.engine_state(), EngineState::Ready);
        assert_eq!(state.shutdown_reason(), None);

        state.request_shutdown(ShutdownReason::Api);
        assert_eq!(state.engine_state(), EngineState::Stopping);
        assert_eq!(state.shutdown_reason(), Some(ShutdownReason::Api));
        assert!(state.cancel.is_cancelled());

        // The first cause wins: a later Ctrl-C does not overwrite an API shutdown.
        state.request_shutdown(ShutdownReason::CtrlC);
        assert_eq!(state.shutdown_reason(), Some(ShutdownReason::Api));
    }

    #[tokio::test]
    async fn shutdown_reasons_round_trip_their_codes() {
        for reason in [
            ShutdownReason::Api,
            ShutdownReason::CtrlC,
            ShutdownReason::Terminate,
            ShutdownReason::Forced,
        ] {
            assert_eq!(ShutdownReason::from_code(reason as u8), Some(reason));
            assert!(!reason.as_str().is_empty());
        }
        assert_eq!(ShutdownReason::from_code(0), None);
        assert_eq!(ShutdownReason::from_code(9), None);
    }
}
