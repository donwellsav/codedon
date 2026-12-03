//! The engine API-families gate (`docs/gaps-api-families.md`, schema revision 25).
//!
//! Every test spawns the real `codedond` binary against a throw-away data directory and drives it
//! over a real loopback socket. Nothing is mocked: the assertions are about the JSON the shell, the
//! CLI and an MCP client will actually receive.
//!
//! | test | proves |
//! | --- | --- |
//! | `status_reports_the_live_engine_and_derived_capabilities` | lifecycle/contract/process facts, route-derived capabilities, registry counters |
//! | `a_workspace_scope_is_validated_and_echoed` | `?workspace=` resolves a registration or refuses with the typed 404 |
//! | `engine_reports_build_data_dir_pid_uptime_and_limits` | `/v1/engine` build/process/data-dir facts and the real limit constants |
//! | `overview_counts_agree_with_the_other_family_routes` | every overview count matches its source route (and `null` is honest) |
//! | `help_is_the_embedded_static_catalog` | nine topics, the old offline search, the body asset and the typed 404 |
//! | `connect_never_exposes_the_token` | loopback/desktop facts with no token anywhere in the body |
//! | `watch_reports_the_watcher_and_not_the_old_scriptable_family` | core watcher state plus `scriptable:false`/`subscriptions:supported:false` |
//! | `the_new_routes_are_authenticated` | the families are protected like every non-health route |

mod support;

use std::time::Duration;

use codedon_api::{
    ApiErrorBody, CONTRACT_VERSION, CreateWorkspaceRequest, EngineDetailResponse, EngineState,
    ErrorCode, HelpIndexResponse, HelpTopicResponse, OverviewResponse, ROUTES, SCHEMA_REVISION,
    StatusResponse, WatchResponse, WorkspaceResponse,
};
use codedon_model::AbsolutePath;
use codedond::client::HttpRequest;
use codedond::config::BODY_LIMIT_BYTES;
use support::{EngineProcess, TestDataDir, authenticated, request};

fn engine() -> EngineProcess {
    EngineProcess::start(TestDataDir::new())
}

/// Send one authenticated GET and parse its JSON.
fn get_json<T: serde::de::DeserializeOwned>(
    engine: &EngineProcess,
    path: &str,
) -> (u16, Option<T>) {
    let token = engine.token();
    let response = request(
        engine.port(),
        &authenticated(&token, HttpRequest::get(path)),
    );
    let parsed = response.json::<T>().ok();
    (response.status, parsed)
}

/// POST one authenticated JSON body and parse its JSON.
fn post_json<B: serde::Serialize, T: serde::de::DeserializeOwned>(
    engine: &EngineProcess,
    path: &str,
    body: &B,
) -> (u16, Option<T>) {
    let token = engine.token();
    let http = HttpRequest::post(path)
        .with_header("Content-Type", "application/json")
        .with_body(serde_json::to_vec(body).expect("body json"));
    let response = request(engine.port(), &authenticated(&token, http));
    let parsed = response.json::<T>().ok();
    (response.status, parsed)
}

fn data_dir_text(engine: &EngineProcess) -> String {
    engine.data_dir.path.as_str().to_string()
}

// ── /v1/status ────────────────────────────────────────────────────────────────────────────

#[test]
fn status_reports_the_live_engine_and_derived_capabilities() {
    let engine = engine();
    let (status_code, body) = get_json::<StatusResponse>(&engine, "/v1/status");
    assert_eq!(status_code, 200);
    let status = body.expect("status json");
    assert!(status.ok);
    assert_eq!(status.state, EngineState::Ready);
    assert_eq!(status.contract.version, CONTRACT_VERSION);
    assert_eq!(status.contract.schema_revision, SCHEMA_REVISION);
    assert_eq!(status.engine.pid, Some(engine.pid()));
    assert_eq!(status.engine.version, env!("CARGO_PKG_VERSION"));
    assert!(status.engine.uptime_ms > 0);

    // The capability summary is derived from the mounted contract route table, not a literal.
    assert_eq!(
        status.capabilities.routes,
        u32::try_from(ROUTES.len()).expect("route count fits u32")
    );
    for family in ["status", "engine", "overview", "connect", "watch", "help"] {
        assert!(
            status
                .capabilities
                .families
                .iter()
                .any(|value| value == family),
            "the capability families must include {family}: {:?}",
            status.capabilities.families
        );
    }
    assert!(status.capabilities.features.events);
    assert!(status.capabilities.features.help);
    assert!(status.capabilities.features.library);

    // A fresh data directory has no registrations and no open workspaces; the counters are real.
    let workspaces = status.workspaces.expect("core stats");
    assert_eq!(workspaces.registered, 0);
    assert_eq!(workspaces.open, 0);
    assert_eq!(workspaces.max_registered, 64);
    assert!(status.workspace.is_none());
}

#[test]
fn a_workspace_scope_is_validated_and_echoed() {
    let engine = engine();
    let project = tempfile::TempDir::new().expect("workspace dir");
    let request_body = CreateWorkspaceRequest::new(
        AbsolutePath::parse_host(&project.path().to_string_lossy()).expect("absolute path"),
    );
    let (status_code, created) = post_json::<_, WorkspaceResponse>(
        &engine,
        "/v1/workspaces",
        &CreateWorkspaceRequest {
            trust: true,
            ..request_body
        },
    );
    assert_eq!(status_code, 201, "workspace create");
    let workspace = created.expect("workspace response").workspace;

    let path = format!("/v1/status?workspace={}", workspace.id);
    let (status_code, body) = get_json::<StatusResponse>(&engine, &path);
    assert_eq!(status_code, 200);
    let status = body.expect("scoped status json");
    assert_eq!(
        status.workspace.as_ref().map(|scoped| scoped.id.as_str()),
        Some(workspace.id.as_str())
    );

    // An unknown but well-formed workspace id is the typed 404, not an empty scope.
    let unknown = "/v1/status?workspace=ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f7";
    let token = engine.token();
    let response = request(
        engine.port(),
        &authenticated(&token, HttpRequest::get(unknown)),
    );
    assert_eq!(response.status, 404);
    let failure: ApiErrorBody = response.json().expect("error envelope");
    assert_eq!(failure.code(), ErrorCode::WorkspaceNotFound);

    // A malformed id is `invalid_query` (the query extractor's envelope).
    let malformed = "/v1/status?workspace=not-a-workspace-id";
    let response = request(
        engine.port(),
        &authenticated(&token, HttpRequest::get(malformed)),
    );
    assert_eq!(response.status, 400);
    let failure: ApiErrorBody = response.json().expect("error envelope");
    assert_eq!(failure.code(), ErrorCode::InvalidQuery);
}

// ── /v1/engine ───────────────────────────────────────────────────────────────────────────

#[test]
fn engine_reports_build_data_dir_pid_uptime_and_limits() {
    let engine = engine();
    let (status_code, body) = get_json::<EngineDetailResponse>(&engine, "/v1/engine");
    assert_eq!(status_code, 200);
    let detail = body.expect("engine json");
    assert_eq!(detail.state, EngineState::Ready);
    assert_eq!(detail.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(detail.contract.version, CONTRACT_VERSION);
    assert_eq!(detail.pid, Some(engine.pid()));
    assert_eq!(detail.data_dir.as_str(), data_dir_text(&engine));
    assert!(detail.uptime_ms > 0);

    // Build facts are compile-time facts, not guesses.
    assert_eq!(detail.build.package, "codedond");
    assert_eq!(
        detail.build.profile,
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );
    assert_eq!(detail.build.target_os, std::env::consts::OS);
    assert_eq!(detail.build.target_arch, std::env::consts::ARCH);

    // The limits are the real constants the router and services enforce.
    let request_limits = &detail.limits.request;
    assert_eq!(
        request_limits.body_bytes,
        u64::try_from(BODY_LIMIT_BYTES).expect("body limit")
    );
    assert_eq!(
        request_limits.body_deadline_ms,
        u64::try_from(codedond::config::BODY_DEADLINE.as_millis()).expect("deadline")
    );
    let workspace_limits = &detail.limits.workspace;
    assert_eq!(workspace_limits.max_registered, 64);
    assert_eq!(workspace_limits.max_open, 8);
    assert_eq!(workspace_limits.fs_write_bytes, 1_048_576);
    let jobs = &detail.limits.jobs;
    assert_eq!(jobs.max_running, 4);
    assert_eq!(jobs.max_running_checks, 2);
    assert_eq!(jobs.retention_rows, 200);
    let events = &detail.limits.events;
    assert_eq!(events.ring_entries, 4_096);
    assert_eq!(events.max_subscribers, 8);
    assert_eq!(detail.limits.agents.sessions_per_workspace, 4);
}

// ── /v1/overview ─────────────────────────────────────────────────────────────────────────

#[test]
fn overview_counts_agree_with_the_other_family_routes() {
    let engine = engine();
    let (status_code, body) = get_json::<OverviewResponse>(&engine, "/v1/overview");
    assert_eq!(status_code, 200);
    let overview = body.expect("overview json");
    assert!(overview.ok);
    assert!(overview.workspace.is_none());

    // Workspaces: compare against the workspace list route.
    let (_, workspaces) = get_json::<codedon_api::WorkspaceListResponse>(&engine, "/v1/workspaces");
    let listed = workspaces.expect("workspace list").workspaces.len();
    assert_eq!(
        overview.counts.workspaces,
        Some(u64::try_from(listed).expect("workspace count"))
    );

    // Projects: compare against the project list route (a fresh engine has none; that `0` is real).
    let (_, projects) = get_json::<codedon_api::ProjectListResponse>(&engine, "/v1/projects");
    let projects = projects.expect("project list");
    assert_eq!(overview.counts.projects, Some(u64::from(projects.total)));

    // Jobs: the job list is complete on a fresh engine, so the count is comparable.
    let (_, jobs) = get_json::<codedon_api::JobListResponse>(&engine, "/v1/jobs");
    let jobs = jobs.expect("job list");
    assert!(jobs.next_after.is_none(), "a fresh job list is one page");
    assert_eq!(
        overview.counts.jobs,
        Some(u64::try_from(jobs.jobs.len()).expect("job count"))
    );

    // Receipts: the list route's real counts are the source.
    let (_, receipts) = get_json::<codedon_api::ReceiptListResponse>(&engine, "/v1/receipts");
    let receipts = receipts.expect("receipt list");
    assert_eq!(overview.counts.receipts, Some(receipts.counts.all));

    // Library: either the configured catalogue's real total, or an explicit null + a note. Never 0
    // for "not configured".
    let (_, library) =
        get_json::<codedon_api::LibraryStatusResponse>(&engine, "/v1/library/status");
    let library = library.expect("library status");
    match library.entries {
        Some(entries) if library.configured => {
            assert_eq!(overview.counts.library_entries, Some(entries.total));
        }
        _ => {
            assert_eq!(overview.counts.library_entries, None);
            assert!(
                overview
                    .notes
                    .iter()
                    .any(|note| note.starts_with("library_entries:")),
                "a null library count must say why: {:?}",
                overview.notes
            );
        }
    }

    // A workspace scope filters the scoped families and never invents rows.
    let project = tempfile::TempDir::new().expect("workspace dir");
    let create = CreateWorkspaceRequest::new(
        AbsolutePath::parse_host(&project.path().to_string_lossy()).expect("absolute path"),
    );
    let (status_code, created) =
        post_json::<_, WorkspaceResponse>(&engine, "/v1/workspaces", &create);
    assert_eq!(status_code, 201);
    let workspace = created.expect("workspace response").workspace;
    let (status_code, scoped) =
        get_json::<OverviewResponse>(&engine, &format!("/v1/overview?workspace={}", workspace.id));
    assert_eq!(status_code, 200);
    let scoped = scoped.expect("scoped overview json");
    assert_eq!(scoped.workspace.as_deref(), Some(workspace.id.as_str()));
    assert_eq!(scoped.counts.projects, Some(0));
    assert_eq!(scoped.counts.jobs, Some(0));
    assert_eq!(scoped.counts.receipts, Some(0));
}

// ── /v1/help ─────────────────────────────────────────────────────────────────────────────

#[test]
fn help_is_the_embedded_static_catalog() {
    let engine = engine();
    let (status_code, body) = get_json::<HelpIndexResponse>(&engine, "/v1/help");
    assert_eq!(status_code, 200);
    let index = body.expect("help index json");
    assert!(index.ok);
    assert!(index.query.is_none());
    assert_eq!(index.count, 9);
    let ids: Vec<&str> = index.topics.iter().map(|topic| topic.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "keyboard", "terminal", "agents", "receipts", "library", "projects", "search", "debug",
            "computer",
        ]
    );

    // The old offline filter: terms are case-insensitive and every term must match.
    let (status_code, filtered) = get_json::<HelpIndexResponse>(&engine, "/v1/help?q=DAEMON");
    assert_eq!(status_code, 200);
    let filtered = filtered.expect("filtered help json");
    assert_eq!(filtered.query.as_deref(), Some("DAEMON"));
    assert_eq!(
        usize::try_from(filtered.count).expect("count"),
        filtered.topics.len()
    );
    assert!(filtered.topics.iter().any(|topic| topic.id == "terminal"));

    // One topic: the body comes from the embedded `docs/help/terminal.md` asset.
    let (status_code, topic) = get_json::<HelpTopicResponse>(&engine, "/v1/help/terminal");
    assert_eq!(status_code, 200);
    let topic = topic.expect("help topic json");
    assert_eq!(topic.topic.id, "terminal");
    assert_eq!(topic.source, "docs/help/terminal.md");
    assert!(topic.body.starts_with("# Terminal\n"));
    assert_eq!(
        topic.topic.body_bytes,
        u64::try_from(topic.body.len()).expect("body length")
    );

    // An unknown topic lists the stable ids in the typed 404.
    let token = engine.token();
    let response = request(
        engine.port(),
        &authenticated(&token, HttpRequest::get("/v1/help/not-a-topic")),
    );
    assert_eq!(response.status, 404);
    let failure: ApiErrorBody = response.json().expect("error envelope");
    assert_eq!(failure.code(), ErrorCode::HelpTopicNotFound);
    let topics = failure
        .details()
        .as_ref()
        .and_then(|details| details.get("topics"))
        .and_then(serde_json::Value::as_array)
        .expect("details.topics");
    assert_eq!(topics.len(), 9);
}

// ── /v1/connect ──────────────────────────────────────────────────────────────────────────

#[test]
fn connect_never_exposes_the_token() {
    let engine = engine();
    let token = engine.token();
    let response = request(
        engine.port(),
        &authenticated(&token, HttpRequest::get("/v1/connect")),
    );
    assert_eq!(response.status, 200);
    let raw = String::from_utf8_lossy(response.body.as_slice()).to_string();
    assert!(
        !raw.contains(&token.to_hex()),
        "the bearer token must never appear in a connect response"
    );
    let connect: codedon_api::ConnectResponse = response.json().expect("connect json");
    assert!(connect.ok);
    assert_eq!(connect.loopback.host, "127.0.0.1");
    assert_eq!(connect.loopback.port, engine.port());
    assert_eq!(
        connect.loopback.url,
        format!("http://127.0.0.1:{}", engine.port())
    );
    assert!(connect.loopback.loopback_only);
    assert!(connect.auth.required);
    assert_eq!(connect.auth.scheme, "bearer");
    assert!(!connect.auth.token_exposed);
    assert_eq!(connect.contract.version, CONTRACT_VERSION);
    assert_eq!(connect.contract.schema_revision, SCHEMA_REVISION);
    assert!(connect.mcp.auth_required);
    assert_eq!(connect.mcp.status_path, "/v1/mcp");
    assert_eq!(connect.desktop.data_dir.as_str(), data_dir_text(&engine));
    assert_eq!(connect.desktop.record_file, "engine.json");
    assert_eq!(connect.desktop.token_file, "engine.token");
}

// ── /v1/watch ────────────────────────────────────────────────────────────────────────────

#[test]
fn watch_reports_the_watcher_and_not_the_old_scriptable_family() {
    let engine = engine();
    let (status_code, body) = get_json::<WatchResponse>(&engine, "/v1/watch");
    assert_eq!(status_code, 200);
    let watch = body.expect("watch json");
    assert!(watch.ok);
    assert!(watch.available, "the core watcher state must be readable");
    assert_eq!(watch.roots.as_deref().map(<[_]>::len), Some(0));
    assert!(watch.stream.is_some());
    assert!(!watch.subscriptions.supported);
    assert!(!watch.scriptable.start);
    assert!(!watch.scriptable.stop);
    assert!(!watch.scriptable.events);
    assert!(!watch.scriptable.list);

    // Open a workspace: the watcher follows it, and the route reports the real root row.
    let project = tempfile::TempDir::new().expect("workspace dir");
    let create = CreateWorkspaceRequest::new(
        AbsolutePath::parse_host(&project.path().to_string_lossy()).expect("absolute path"),
    );
    let (status_code, created) =
        post_json::<_, WorkspaceResponse>(&engine, "/v1/workspaces", &create);
    assert_eq!(status_code, 201);
    let workspace = created.expect("workspace response").workspace;
    let token = engine.token();
    let open = request(
        engine.port(),
        &authenticated(
            &token,
            HttpRequest::post(format!("/v1/workspaces/{}/open", workspace.id)),
        ),
    );
    assert_eq!(open.status, 200, "workspace open");

    // The watcher registers the root synchronously with the open; poll a short bounded window so
    // an asynchronously delivered first event cannot make the assertion timing-dependent.
    let mut roots = 0;
    for _ in 0..50 {
        let (_, body) = get_json::<WatchResponse>(&engine, "/v1/watch");
        roots = body
            .and_then(|watch| watch.roots)
            .map_or(0, |roots| roots.len());
        if roots == 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        roots, 1,
        "one registered open workspace has one watched root"
    );

    let (_, body) = get_json::<WatchResponse>(&engine, "/v1/watch");
    let watch = body.expect("watch json");
    let root = &watch.roots.expect("watcher roots")[0];
    assert_eq!(root.workspace, workspace.id.as_str());
    assert!(
        matches!(root.status.as_str(), "active" | "degraded" | "failed"),
        "unexpected watcher status {}",
        root.status
    );
    assert!(
        matches!(root.backend.as_str(), "native" | "polling"),
        "unexpected watcher backend {}",
        root.backend
    );

    // Unknown workspace: typed 404, not an empty root list.
    let response = request(
        engine.port(),
        &authenticated(
            &token,
            HttpRequest::get("/v1/watch?workspace=ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f8"),
        ),
    );
    assert_eq!(response.status, 404);
    let failure: ApiErrorBody = response.json().expect("error envelope");
    assert_eq!(failure.code(), ErrorCode::WorkspaceNotFound);
}

// ── authentication ──────────────────────────────────────────────────────────────────────

#[test]
fn the_new_routes_are_authenticated() {
    let engine = engine();
    for path in [
        "/v1/status",
        "/v1/engine",
        "/v1/overview",
        "/v1/connect",
        "/v1/watch",
        "/v1/help",
        "/v1/help/keyboard",
    ] {
        let response = request(engine.port(), &HttpRequest::get(path));
        assert_eq!(response.status, 401, "{path} must require the bearer token");
        let failure: ApiErrorBody = response.json().expect("error envelope");
        assert_eq!(failure.code(), ErrorCode::Unauthorized);
    }
}
