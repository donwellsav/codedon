//! Phase B8.8 real-binary gate: the terminal-agent workflow routes.
//!
//! Every test spawns the actual `codedond` binary against throw-away data/workspace directories and
//! drives the routes over a real loopback socket. The review tests use a real `git init` repository;
//! the install tests run the workspace's `codedon-fake-npm` binary through `CODEDON_NPM` (exactly the
//! argv a real npm would receive, no network); the history/resume test uses the real
//! `codedon-fake-acp` adapter and restarts the engine between the two halves.
//!
//! Honesty notes kept in the assertions: the preset route never launches anything, the receipt
//! draft is never `verified`, and the history sidecar is a view over facts (a malformed/missing file
//! reads as an empty rail, never an error).

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use codedon_api::{
    AgentAdaptersResponse, AgentConfigResponse, AgentHistoryResponse, AgentInstallResponse,
    AgentMcpResponse, AgentPresetsResponse, AgentReceiptDraftResponse, AgentReviewResponse,
    AgentSessionHistoryResponse, AgentSessionResponse, AgentSessionsResponse, ErrorCode,
    GitHunksResponse, HealthResponse,
};
use codedon_model::AbsolutePath;
use codedond::client::{HttpRequest, HttpResponse};
use serde_json::{Value, json};
use support::{EngineProcess, TestDataDir, authenticated, request as send_request};

// ── helpers ─────────────────────────────────────────────────────────────────────────────────

/// A workspace binary built next to `codedond` (`target/debug/<name>`).
fn workspace_bin(name: &str) -> PathBuf {
    let executable = std::env::current_exe().expect("test executable");
    let directory = executable
        .parent()
        .and_then(Path::parent)
        .expect("target/debug");
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    let path = directory.join(file);
    assert!(
        path.is_file(),
        "{} is missing; run `cargo test --workspace` (not this test alone) so the workspace binaries \
         are built",
        path.display()
    );
    path
}

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

struct Folder {
    temp: tempfile::TempDir,
    path: AbsolutePath,
}

impl Folder {
    fn new() -> Self {
        let temp = tempfile::TempDir::new().expect("workspace dir");
        let path = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("absolute path");
        Self { temp, path }
    }

    fn native(&self) -> &Path {
        self.temp.path()
    }

    fn write(&self, relative: &str, content: &str) {
        let path = self.temp.path().join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("parent");
        }
        std::fs::write(path, content).expect("write");
    }

    fn read(&self, relative: &str) -> String {
        std::fs::read_to_string(self.temp.path().join(relative)).expect("read")
    }

    fn is_git_repo(&mut self) {
        git(self.native(), &["init", "-q", "-b", "main"]);
        git(self.native(), &["config", "user.name", "Codedon Test"]);
        git(
            self.native(),
            &["config", "user.email", "test@example.invalid"],
        );
        git(self.native(), &["config", "core.autocrlf", "false"]);
        let mut readme = String::new();
        for index in 1..=80 {
            readme.push_str(&format!("line {index}\n"));
        }
        self.write("README.md", &readme);
        self.write("src/lib.rs", "pub fn a() {}\n");
        git(self.native(), &["add", "--", "README.md", "src/lib.rs"]);
        git(self.native(), &["commit", "-qm", "initial"]);
    }
}

struct Engine {
    process: EngineProcess,
    workspace: Folder,
    workspace_id: String,
}

impl Engine {
    fn start(workspace: Folder, extra_env: &[(&str, &str)]) -> Self {
        let data = TestDataDir::new();
        let process = EngineProcess::spawn(data, extra_env, false);
        let mut this = Self {
            process,
            workspace,
            workspace_id: String::new(),
        };
        this.workspace_id = this.register_workspace();
        this
    }

    fn register_workspace(&self) -> String {
        let response = self.post(
            "/v1/workspaces",
            &json!({"path": self.workspace.path.as_str(), "trust": true}),
        );
        assert_eq!(response.status, 201, "{}", response.text());
        let created: codedon_api::WorkspaceResponse = response.json().expect("workspace");
        created.workspace.id.as_str().to_string()
    }

    fn token(&self) -> codedond::SecretToken {
        self.process.token()
    }

    fn port(&self) -> u16 {
        self.process.port()
    }

    fn api(&self, request: HttpRequest) -> HttpResponse {
        let token = self.token();
        send_request(self.port(), &authenticated(&token, request))
    }

    fn get(&self, path: &str) -> HttpResponse {
        self.api(HttpRequest::get(path))
    }

    fn post(&self, path: &str, body: &Value) -> HttpResponse {
        self.api(
            HttpRequest::post(path)
                .with_header("Content-Type", "application/json")
                .with_body(serde_json::to_vec(body).expect("body")),
        )
    }
}

fn error_code(response: &HttpResponse) -> ErrorCode {
    response
        .api_error()
        .unwrap_or_else(|| panic!("expected an error envelope, got {}", response.text()))
        .code()
}

/// Write `harnesses.json` pointing `claude-code` at the fake adapter.
fn write_harnesses(data: &TestDataDir, mode: &str) {
    let fake = workspace_bin("codedon-fake-acp");
    let harnesses = json!([
        {
            "id": "claude-code",
            "kind": "acp",
            "command": [fake.display().to_string(), "--mode", mode],
            "capabilities": {
                "loadSession": true, "resume": true, "mcpConfig": true, "subagents": true
            }
        }
    ]);
    std::fs::write(
        data.native().join("harnesses.json"),
        serde_json::to_vec_pretty(&harnesses).expect("harnesses json"),
    )
    .expect("write harnesses.json");
}

fn wait_idle(engine: &Engine, session: &str) -> AgentSessionResponse {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let response = engine.get(&format!("/v1/agents/sessions/{session}"));
        assert_eq!(response.status, 200, "{}", response.text());
        let view: AgentSessionResponse = response.json().expect("session");
        let settled = matches!(view.session.state, codedon_model::AgentSessionState::Idle)
            && view
                .session
                .turn
                .as_ref()
                .is_some_and(|turn| turn.stop_reason.is_some());
        if settled || Instant::now() > deadline {
            return view;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

// ── presets and MCP wiring ─────────────────────────────────────────────────────────────────

#[test]
fn the_preset_catalogue_lists_eight_rows_and_never_launches_one() {
    let workspace = Folder::new();
    // A PATH with no agent CLI: the rows must stay listed with detected:false.
    let empty = tempfile::TempDir::new().expect("empty path");
    let path = empty.path().to_str().expect("utf-8").to_string();
    let mut engine = Engine::start(workspace, &[("PATH", &path)]);
    let response = engine.get("/v1/agents/presets");
    assert_eq!(response.status, 200, "{}", response.text());
    let presets: AgentPresetsResponse = response.json().expect("presets");
    assert_eq!(presets.presets.len(), 8);
    assert_eq!(
        presets
            .presets
            .iter()
            .map(|preset| preset.id.as_str())
            .collect::<Vec<_>>(),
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
    for preset in &presets.presets {
        if preset.id == "custom" {
            assert!(preset.program.is_empty());
        } else {
            assert!(!preset.detected, "{} should not be detected", preset.id);
            assert_eq!(preset.path, None);
            assert!(!preset.version_timeout);
        }
    }
    // Documented MCP/resume rules, not guesses.
    let aider = presets
        .presets
        .iter()
        .find(|row| row.id == "aider")
        .unwrap();
    assert!(!aider.mcp.supported);
    let codex = presets
        .presets
        .iter()
        .find(|row| row.id == "codex")
        .unwrap();
    assert_eq!(codex.mcp.scope, "global");
    assert_eq!(codex.resume.argv, vec!["resume".to_string()]);
    let gemini = presets
        .presets
        .iter()
        .find(|row| row.id == "gemini")
        .unwrap();
    assert_eq!(gemini.resume.mode, "none");
    // Route mounting only: nothing was spawned, so the workspace folder has no new files.
    assert!(!engine.workspace.native().join(".mcp.json").exists());
    engine.process.shutdown_if_running();
}

#[test]
fn mcp_wiring_renders_project_global_and_toml_snippets() {
    let workspace = Folder::new();
    let mut engine = Engine::start(workspace, &[]);
    let response = engine.get("/v1/agents/mcp");
    assert_eq!(response.status, 200, "{}", response.text());
    let mcp: AgentMcpResponse = response.json().expect("mcp");
    assert!(!mcp.server.program.is_empty());
    assert_eq!(
        mcp.server.env.get("CODEDON_ENGINE_URL").map(String::as_str),
        Some(format!("http://127.0.0.1:{}", engine.port()).as_str())
    );
    assert!(
        mcp.server
            .env
            .get("CODEDON_ENGINE_TOKEN_FILE")
            .is_some_and(|path| path.ends_with("engine.token"))
    );
    // The token itself is never in the snippet.
    let joined = mcp
        .snippets
        .iter()
        .map(|snippet| snippet.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!joined.contains(engine.token().to_hex().as_str()));
    let claude = mcp
        .snippets
        .iter()
        .find(|snippet| snippet.preset == "claude" && snippet.scope == "project")
        .expect("claude project snippet");
    assert!(claude.written);
    assert_eq!(claude.path.as_deref(), Some(".mcp.json"));
    assert!(claude.content.contains("\"mcpServers\""));
    let codex = mcp
        .snippets
        .iter()
        .find(|snippet| snippet.preset == "codex")
        .expect("codex snippet");
    assert_eq!(codex.format, "toml");
    assert!(codex.content.contains("[mcp_servers.codedon]"));
    assert!(!codex.written);
    assert!(
        mcp.snippets
            .iter()
            .any(|snippet| snippet.preset == "generic")
    );
    engine.process.shutdown_if_running();
}

// ── the config writer ─────────────────────────────────────────────────────────────────────

#[test]
fn the_config_writer_merges_keeps_a_backup_and_refuses_bad_input() {
    let workspace = Folder::new();
    let mut engine = Engine::start(workspace, &[]);
    let workspace_id = engine.workspace_id.clone();
    // Existing config with another server and an unknown top-level key.
    engine.workspace.write(
        ".mcp.json",
        "{\n  \"mcpServers\": {\"other\": {\"command\": \"other\"}},\n  \"keepMe\": 7\n}",
    );
    // Without overwrite: refused, bytes untouched.
    let response = engine.post(
        "/v1/agents/config",
        &json!({
            "preset": "claude",
            "workspace": workspace_id,
            "scope": "project",
            "confirm": "write",
            "overwrite": false,
        }),
    );
    assert_eq!(response.status, 400, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::InvalidRequest);
    let before = engine.workspace.read(".mcp.json");
    assert!(before.contains("other"));
    // With overwrite: merged, backup kept.
    let response = engine.post(
        "/v1/agents/config",
        &json!({
            "preset": "claude",
            "workspace": workspace_id,
            "scope": "project",
            "confirm": "write",
            "overwrite": true,
        }),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let written: AgentConfigResponse = response.json().expect("config");
    assert!(written.written);
    assert!(written.merged);
    assert!(!written.unchanged);
    assert_eq!(written.format, "json");
    let after = engine.workspace.read(".mcp.json");
    let parsed: Value = serde_json::from_str(&after).expect("json");
    assert_eq!(parsed["keepMe"], 7);
    assert_eq!(parsed["mcpServers"]["other"]["command"], "other");
    assert!(parsed["mcpServers"]["codedon"]["command"].is_string());
    let backup = written.backup.expect("backup path");
    assert!(backup.contains(".bak-"), "{backup}");
    assert_eq!(
        std::fs::read_to_string(&backup).expect("backup"),
        before,
        "the backup keeps the previous bytes"
    );
    // An unparseable existing file is refused rather than clobbered.
    engine.workspace.write(".mcp.json", "{not json");
    let response = engine.post(
        "/v1/agents/config",
        &json!({
            "preset": "claude",
            "workspace": workspace_id,
            "confirm": "write",
            "overwrite": true,
        }),
    );
    assert_eq!(response.status, 400, "{}", response.text());
    assert_eq!(engine.workspace.read(".mcp.json"), "{not json");
    // A global-only preset returns the snippet and writes nothing.
    let response = engine.post(
        "/v1/agents/config",
        &json!({
            "preset": "codex",
            "workspace": workspace_id,
            "confirm": "write",
            "overwrite": true,
        }),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let snippet: AgentConfigResponse = response.json().expect("snippet");
    assert!(!snippet.written);
    assert_eq!(snippet.scope, "snippet");
    assert!(snippet.content.contains("[mcp_servers.codedon]"));
    // aider has no MCP client at all.
    let response = engine.post(
        "/v1/agents/config",
        &json!({"preset": "aider", "workspace": workspace_id, "confirm": "write"}),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let snippet: AgentConfigResponse = response.json().expect("snippet");
    assert!(!snippet.written);
    assert!(snippet.content.contains("mcpServers"));
    // The write audits `agent.config` through the engine's Tier-0 audit log (asserted by the
    // storage gate; this test proves the route's behaviour, not the audit sink).

    engine.process.shutdown_if_running();
}

// ── review and hunks ──────────────────────────────────────────────────────────────────────

#[test]
fn review_snapshot_and_hunk_accept_revert_run_against_a_real_repository() {
    let mut workspace = Folder::new();
    workspace.is_git_repo();
    let mut engine = Engine::start(workspace, &[]);
    let workspace_id = engine.workspace_id.clone();
    let mut readme = String::new();
    for index in 1..=80 {
        if index == 2 {
            readme.push_str("line 2 changed\n");
        } else if index == 70 {
            readme.push_str("line 70 changed\n");
        } else {
            readme.push_str(&format!("line {index}\n"));
        }
    }
    engine.workspace.write("README.md", &readme);
    let response = engine.get(&format!("/v1/agents/review?workspace={workspace_id}"));
    assert_eq!(response.status, 200, "{}", response.text());
    let review: AgentReviewResponse = response.json().expect("review");
    assert_eq!(review.summary.total, 1);
    assert_eq!(review.summary.insertions, 2);
    assert_eq!(review.summary.deletions, 2);
    assert_eq!(review.summary.branch.as_deref(), Some("main"));
    assert_eq!(review.rows.len(), 1);
    assert_eq!(review.rows[0].path.as_str(), "README.md");
    assert!(review.attribution_note.contains("hint, not proof"));
    // Hunk listing shares the git parser and ids.
    let response = engine.get(&format!("/v1/agents/review/hunks?workspace={workspace_id}"));
    assert_eq!(response.status, 200, "{}", response.text());
    let hunks: GitHunksResponse = response.json().expect("hunks");
    let worktree = hunks
        .files
        .iter()
        .find(|file| !file.staged && file.path.as_str() == "README.md")
        .expect("README worktree row");
    assert_eq!(worktree.hunks.len(), 2);
    let first = worktree.hunks[0].id.clone();
    // accept = stage
    let response = engine.post(
        "/v1/agents/review/hunks",
        &json!({
            "workspace": workspace_id,
            "path": "README.md",
            "hunk_id": first,
            "decision": "stage",
        }),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let decision: codedon_api::GitHunkDecisionResponse = response.json().expect("decision");
    assert!(decision.applied);
    assert_eq!(decision.target, codedon_api::GitDecisionTargetView::Index);
    // The index now has a staged row; the other worktree hunk can be reverted.
    let response = engine.get(&format!("/v1/agents/review/hunks?workspace={workspace_id}"));
    let hunks: GitHunksResponse = response.json().expect("hunks");
    let staged = hunks
        .files
        .iter()
        .find(|file| file.staged && file.path.as_str() == "README.md")
        .expect("README index row");
    assert_eq!(staged.hunks.len(), 1);
    let worktree = hunks
        .files
        .iter()
        .find(|file| !file.staged && file.path.as_str() == "README.md")
        .expect("README worktree row");
    assert_eq!(worktree.hunks.len(), 1);
    let revert = worktree.hunks[0].id.clone();
    let response = engine.post(
        "/v1/agents/review/hunks",
        &json!({
            "workspace": workspace_id,
            "path": "README.md",
            "hunk_id": revert,
            "decision": "discard",
        }),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let decision: codedon_api::GitHunkDecisionResponse = response.json().expect("decision");
    assert_eq!(
        decision.target,
        codedon_api::GitDecisionTargetView::Worktree
    );
    // `unstage` is not a review decision.
    let response = engine.post(
        "/v1/agents/review/hunks",
        &json!({
            "workspace": workspace_id,
            "path": "README.md",
            "hunk_id": revert,
            "decision": "unstage",
        }),
    );
    assert_eq!(response.status, 400, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::InvalidRequest);
    engine.process.shutdown_if_running();
}

// ── adapter install ─────────────────────────────────────────────────────────────────────

#[test]
fn adapter_install_runs_the_pinned_argv_through_the_fake_npm() {
    let workspace = Folder::new();
    let fake_npm = workspace_bin("codedon-fake-npm");
    let argv_file = tempfile::NamedTempFile::new().expect("argv file");
    let argv_path = argv_file.path().to_str().expect("utf-8").to_string();
    let mut engine = Engine::start(
        workspace,
        &[
            ("CODEDON_NPM", fake_npm.to_str().expect("utf-8")),
            ("CODEDON_FAKE_NPM_ARGV_FILE", &argv_path),
        ],
    );
    let workspace_id = engine.workspace_id.clone();
    let response = engine.get(&format!("/v1/agents/adapters?workspace={workspace_id}"));
    assert_eq!(response.status, 200, "{}", response.text());
    let adapters: AgentAdaptersResponse = response.json().expect("adapters");
    assert_eq!(adapters.adapters.len(), 2);
    assert!(adapters.npm);
    assert!(adapters.install_dir.ends_with("tools/acp"));
    assert!(adapters.adapters.iter().all(|row| !row.installed));
    // Install codex-acp.
    let response = engine.post(
        "/v1/agents/adapters/install",
        &json!({"adapter": "codex-acp", "workspace": workspace_id}),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let install: AgentInstallResponse = response.json().expect("install");
    assert!(install.installed);
    assert_eq!(install.exit_code, Some(0));
    assert!(
        install
            .path
            .as_deref()
            .is_some_and(|path| path.ends_with("codex-acp.cmd") || path.ends_with("codex-acp"))
    );
    assert_eq!(
        install.command[0].as_str(),
        fake_npm.to_str().expect("utf-8")
    );
    assert!(install.command.contains(&"--save-exact".to_string()));
    assert!(
        install
            .command
            .contains(&"@zed-industries/codex-acp@0.16.0".to_string())
    );
    // The fake npm recorded exactly the argv the engine built.
    let recorded: Vec<String> =
        serde_json::from_str(&std::fs::read_to_string(&argv_path).expect("argv file"))
            .expect("json");
    assert_eq!(recorded, install.command[1..].to_vec());
    // A second install is `agent_adapter_ready`.
    let response = engine.post(
        "/v1/agents/adapters/install",
        &json!({"adapter": "codex-acp", "workspace": workspace_id}),
    );
    assert_eq!(response.status, 409, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::AgentAdapterReady);
    // Unknown pin.
    let response = engine.post(
        "/v1/agents/adapters/install",
        &json!({"adapter": "nope", "workspace": workspace_id}),
    );
    assert_eq!(response.status, 404, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::AgentUnknownAdapter);
    // The status route sees the installed binary.
    let response = engine.get(&format!("/v1/agents/adapters?workspace={workspace_id}"));
    let adapters: AgentAdaptersResponse = response.json().expect("adapters");
    let codex = adapters
        .adapters
        .iter()
        .find(|row| row.id == "codex-acp")
        .expect("codex row");
    assert!(codex.installed);
    engine.process.shutdown_if_running();
}

#[test]
fn a_failed_install_reports_install_failed_with_a_bounded_tail() {
    let workspace = Folder::new();
    let fake_npm = workspace_bin("codedon-fake-npm");
    let mut engine = Engine::start(
        workspace,
        &[
            ("CODEDON_NPM", fake_npm.to_str().expect("utf-8")),
            ("CODEDON_FAKE_NPM_FAIL", "1"),
        ],
    );
    let workspace_id = engine.workspace_id.clone();
    let response = engine.post(
        "/v1/agents/adapters/install",
        &json!({"adapter": "claude-code-acp", "workspace": workspace_id}),
    );
    assert_eq!(response.status, 502, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::AgentInstallFailed);
    assert!(response.text().contains("E404"), "{}", response.text());
    engine.process.shutdown_if_running();
}

// ── history and resume across a restart ──────────────────────────────────────────────────

#[test]
fn history_and_resume_survive_an_engine_restart() {
    let workspace = Folder::new();
    let data = TestDataDir::new();
    write_harnesses(&data, "normal");
    let mut engine = Engine {
        process: EngineProcess::spawn(data, &[], false),
        workspace,
        workspace_id: String::new(),
    };
    let workspace_id = engine.register_workspace();
    let response = engine.post(
        "/v1/agents/sessions",
        &json!({
            "harness": "claude-code",
            "workspace": workspace_id,
            "policy": "read-only",
            "staged": false,
        }),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let started: AgentSessionResponse = response.json().expect("session");
    let session = started.session.id.clone();
    let response = engine.post(
        &format!("/v1/agents/sessions/{session}/prompts"),
        &json!({"text": "say hello", "queue": false}),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let settled = wait_idle(&engine, &session);
    assert_eq!(settled.session.id, session);
    // The history sidecar exists before the restart.
    let history: AgentHistoryResponse = engine
        .get(&format!("/v1/agents/history?workspace={workspace_id}"))
        .json()
        .expect("history");
    assert!(history.live >= 1);
    let row = history
        .rows
        .iter()
        .find(|row| row.session == session)
        .expect("history row");
    assert_eq!(row.harness, "claude-code");
    assert_eq!(row.policy, "read-only");
    assert!(row.acp_session.is_some());
    assert!(row.turns >= 1);
    // Shut down and restart on the same data directory. The workspace folder must outlive the
    // process, because the resumed session launches with it as cwd.
    engine.process.shutdown_if_running();
    let data = engine.process.take_data_dir();
    let workspace = std::mem::replace(&mut engine.workspace, Folder::new());
    drop(engine);
    let mut engine = Engine {
        process: EngineProcess::spawn(data, &[], false),
        workspace,
        workspace_id: String::new(),
    };
    // The registry persists; the same workspace id is still registered.
    let health: HealthResponse = engine.get("/v1/health").json().expect("health");
    assert_eq!(health.contract.schema_revision, 19);
    let history: AgentHistoryResponse = engine
        .get(&format!("/v1/agents/history?workspace={workspace_id}"))
        .json()
        .expect("history");
    assert_eq!(history.live, 0, "the process is gone after the restart");
    let row = history
        .rows
        .iter()
        .find(|row| row.session == session)
        .expect("persisted row");
    assert!(row.resumable);
    assert!(row.acp_session.is_some());
    // Its transcript is readable.
    let response = engine.get(&format!("/v1/agents/sessions/{session}/history"));
    assert_eq!(response.status, 200, "{}", response.text());
    let transcript: AgentSessionHistoryResponse = response.json().expect("history");
    assert!(!transcript.live);
    assert!(!transcript.events.is_empty());
    // Resume with session/load: a fresh engine session against the persisted conversation.
    let response = engine.post(
        &format!("/v1/agents/sessions/{session}/resume"),
        &json!({"mode": "load"}),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let resumed: AgentSessionResponse = response.json().expect("resume");
    assert_ne!(resumed.session.id, session);
    assert_eq!(resumed.session.resume_mode.as_deref(), Some("load"));
    // Replay is refused with the documented load_unsupported code (prompt texts are not stored).
    let response = engine.post(
        &format!("/v1/agents/sessions/{session}/resume"),
        &json!({"mode": "replay"}),
    );
    assert_eq!(response.status, 409, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::AgentLoadUnsupported);
    // An unknown session is a typed 404.
    let response = engine.get("/v1/agents/sessions/sess-00000000000000000000000000000000/history");
    assert_eq!(response.status, 404, "{}", response.text());
    engine.process.shutdown_if_running();
}

// ── receipt draft ───────────────────────────────────────────────────────────────────────

#[test]
fn the_receipt_draft_is_a_draft_over_the_bounded_output() {
    let workspace = Folder::new();
    let mut engine = Engine::start(workspace, &[]);
    let workspace_id = engine.workspace_id.clone();
    let response = engine.post(
        "/v1/agents/receipt-draft",
        &json!({
            "workspace": workspace_id,
            "command": "claude --resume",
            "cwd": "C:/ws",
            "exit_code": 3,
            "output": "agent output\n",
            "started_at": "2026-12-02T12:00:00.000Z",
        }),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let draft: AgentReceiptDraftResponse = response.json().expect("draft");
    assert_eq!(draft.draft.status, "draft");
    assert!(!draft.draft.verified);
    assert_eq!(draft.draft.exit_code, 3);
    assert_eq!(draft.draft.output_bytes, 13);
    assert_eq!(draft.draft.output_sha256.len(), 64);
    assert!(draft.draft.note.contains("not a receipt"));
    // An empty command is refused.
    let response = engine.post(
        "/v1/agents/receipt-draft",
        &json!({"workspace": workspace_id, "command": " ", "exit_code": 0}),
    );
    assert_eq!(response.status, 400, "{}", response.text());
    engine.process.shutdown_if_running();
}

/// The sessions route still answers after the new routes are mounted (a smoke guard that the
/// additive block did not shadow the step-10 family).
#[test]
fn the_step_ten_agent_family_still_answers() {
    let workspace = Folder::new();
    let mut engine = Engine::start(workspace, &[]);
    let response = engine.get("/v1/agents/sessions");
    assert_eq!(response.status, 200, "{}", response.text());
    let sessions: AgentSessionsResponse = response.json().expect("sessions");
    assert_eq!(sessions.limit, 4);
    engine.process.shutdown_if_running();
}
