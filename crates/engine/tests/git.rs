//! The B8.1 real-binary gate: the ten `/v1/git/*` routes against a real repository.
//!
//! Every test spawns the actual `codedond` binary against throw-away data/workspace directories and
//! a real `git init` repository, then drives the routes over a real loopback socket. The argv-only
//! execution, confinement, secret refusal, caps and stale guards are exercised through the wire;
//! the UI-level staging rules are Vitest/Playwright's job.

mod support;

use std::path::Path;
use std::process::Command;

use codedon_api::{
    ErrorCode, EventsReplayResponse, GitBranchView, GitBranchesResponse, GitCheckoutResponse,
    GitCommitResponse, GitDiffResponse, GitFileEncodingView, GitFileInfoResponse,
    GitHunkDecisionResponse, GitHunksResponse, GitLineDecisionResponse, GitLogResponse,
    GitOutlineResponse, GitStageResponse, GitStatusResponse, WorkspaceResponse,
};
use codedon_model::{AbsolutePath, EventType};
use codedond::client::{HttpRequest, HttpResponse};
use support::{EngineProcess, TestDataDir, authenticated, request};

// ── helpers ─────────────────────────────────────────────────────────────────────────────────

fn json_request(method: &str, path: &str, body: &serde_json::Value) -> HttpRequest {
    HttpRequest {
        method: method.to_string(),
        path: path.to_string(),
        headers: vec![("content-type".to_string(), "application/json".to_string())],
        body: serde_json::to_vec(body).expect("json body"),
    }
}

fn api(port: u16, token: &codedond::SecretToken, req: HttpRequest) -> HttpResponse {
    request(port, &authenticated(token, req))
}

fn error_code(response: &HttpResponse) -> ErrorCode {
    response
        .api_error()
        .unwrap_or_else(|| panic!("expected an error envelope, got {}", response.text()))
        .code()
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

/// A real repository the tests mutate; its path is registered as the workspace.
struct RepoFixture {
    temp: tempfile::TempDir,
}

impl RepoFixture {
    fn new() -> Self {
        let temp = tempfile::TempDir::new().expect("repo dir");
        let root = temp.path();
        git(root, &["init", "-q", "-b", "main"]);
        git(root, &["config", "user.name", "Codedon Test"]);
        git(root, &["config", "user.email", "test@example.invalid"]);
        git(root, &["config", "core.autocrlf", "false"]);
        std::fs::create_dir_all(root.join("src")).expect("src");
        let mut readme = String::new();
        for index in 1..=80 {
            readme.push_str(&format!("line {index}\n"));
        }
        std::fs::write(root.join("README.md"), readme).expect("readme");
        std::fs::write(root.join("src/lib.rs"), "pub fn a() {}\n").expect("lib");
        git(root, &["add", "--", "README.md", "src/lib.rs"]);
        git(root, &["commit", "-qm", "initial"]);
        Self { temp }
    }

    fn path(&self) -> &Path {
        self.temp.path()
    }

    fn absolute(&self) -> AbsolutePath {
        AbsolutePath::parse_host(&self.temp.path().to_string_lossy()).expect("workspace path")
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

    /// Edit lines 2 and 70 so the unstaged diff has exactly two separated hunks.
    fn two_hunks(&self) {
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
        self.write("README.md", &readme);
    }
}

struct Engine {
    process: EngineProcess,
    repo: RepoFixture,
    workspace: String,
}

impl Engine {
    fn start(trust: bool, repo: RepoFixture) -> Self {
        let process = EngineProcess::start(TestDataDir::new());
        let port = process.port();
        let token = process.token();
        let response = api(
            port,
            &token,
            json_request(
                "POST",
                "/v1/workspaces",
                &serde_json::json!({"path": repo.absolute().as_str(), "trust": trust}),
            ),
        );
        assert_eq!(response.status, 201, "{}", response.text());
        let created: WorkspaceResponse = response.json().expect("workspace response");
        Self {
            process,
            repo,
            workspace: created.workspace.id.as_str().to_string(),
        }
    }

    fn get(&self, path: &str) -> HttpResponse {
        api(
            self.process.port(),
            &self.process.token(),
            HttpRequest::get(path),
        )
    }

    fn post(&self, path: &str, body: &serde_json::Value) -> HttpResponse {
        api(
            self.process.port(),
            &self.process.token(),
            json_request("POST", path, body),
        )
    }

    fn status(&self) -> GitStatusResponse {
        let response = self.get(&format!("/v1/git/status?workspace={}", self.workspace));
        assert_eq!(response.status, 200, "{}", response.text());
        response.json().expect("status")
    }

    fn hunks(&self) -> GitHunksResponse {
        let response = self.get(&format!("/v1/git/hunks?workspace={}", self.workspace));
        assert_eq!(response.status, 200, "{}", response.text());
        response.json().expect("hunks")
    }

    fn diff(&self, path: &str, staged: bool) -> GitDiffResponse {
        let response = self.get(&format!(
            "/v1/git/diff?workspace={}&path={path}&staged={staged}",
            self.workspace
        ));
        assert_eq!(response.status, 200, "{}", response.text());
        response.json().expect("diff")
    }

    fn stage(&self, paths: &[&str]) -> HttpResponse {
        let paths: Vec<serde_json::Value> = paths
            .iter()
            .map(|path| serde_json::json!({ "path": path }))
            .collect();
        self.post(
            "/v1/git/stage",
            &serde_json::json!({ "workspace": self.workspace, "paths": paths }),
        )
    }

    fn unstage(&self, paths: &[&str]) -> HttpResponse {
        let paths: Vec<serde_json::Value> = paths
            .iter()
            .map(|path| serde_json::json!({ "path": path }))
            .collect();
        self.post(
            "/v1/git/unstage",
            &serde_json::json!({ "workspace": self.workspace, "paths": paths }),
        )
    }

    fn decide(
        &self,
        path: &str,
        hunk_id: &str,
        decision: &str,
        base_sha256: Option<&str>,
    ) -> HttpResponse {
        let mut body = serde_json::json!({
            "workspace": self.workspace,
            "path": path,
            "hunk_id": hunk_id,
            "decision": decision,
        });
        if let Some(base) = base_sha256 {
            body["base_sha256"] = serde_json::json!(base);
        }
        self.post("/v1/git/hunks", &body)
    }

    /// `POST /v1/git/lines` with `(hunk_id, line_indices)` selections.
    fn decide_lines(
        &self,
        path: &str,
        staged: bool,
        decision: &str,
        base_sha256: &str,
        selection: &[(&str, &[u32])],
    ) -> HttpResponse {
        let selection: Vec<serde_json::Value> = selection
            .iter()
            .map(|(hunk_id, lines)| serde_json::json!({ "hunk_id": hunk_id, "lines": lines }))
            .collect();
        self.post(
            "/v1/git/lines",
            &serde_json::json!({
                "workspace": self.workspace,
                "path": path,
                "staged": staged,
                "base_sha256": base_sha256,
                "decision": decision,
                "selection": selection,
            }),
        )
    }

    fn info(&self, path: &str) -> GitFileInfoResponse {
        let response = self.get(&format!(
            "/v1/git/info?workspace={}&path={path}",
            self.workspace
        ));
        assert_eq!(response.status, 200, "{}", response.text());
        response.json().expect("info")
    }

    fn outline(&self, path: &str) -> GitOutlineResponse {
        let response = self.get(&format!(
            "/v1/git/outline?workspace={}&path={path}",
            self.workspace
        ));
        assert_eq!(response.status, 200, "{}", response.text());
        response.json().expect("outline")
    }
}

// ── tests ───────────────────────────────────────────────────────────────────────────────────

#[test]
fn status_diff_log_and_branches_read_the_repository() {
    let repo = RepoFixture::new();
    repo.write(
        "README.md",
        &repo
            .read("README.md")
            .replace("line 2\n", "line 2 changed\n"),
    );
    repo.write("src/lib.rs", "pub fn a() {}\npub fn b() {}\n");
    let engine = Engine::start(true, repo);

    let status = engine.status();
    assert_eq!(status.branch.as_deref(), Some("main"));
    assert!(!status.clean);
    assert!(status.files.iter().any(|row| {
        row.path.as_str() == "README.md"
            && !row.staged
            && row.status == codedon_api::git::GitFileStatusView::Modified
    }));
    assert_eq!(status.summary.changed, 2);
    assert_eq!(status.state_sha256.as_str().len(), 64);

    let diff = engine.diff("README.md", false);
    assert!(diff.patch.contains("line 2 changed"));
    assert!(!diff.binary);
    assert!(!diff.truncated);
    assert_eq!(diff.hunks.len(), 1);
    assert_eq!(diff.hunks[0].lines.len(), 6);
    assert_eq!(diff.base_sha256.as_str().len(), 64);

    let log = engine.get(&format!("/v1/git/log?workspace={}", engine.workspace));
    assert_eq!(log.status, 200, "{}", log.text());
    let log: GitLogResponse = log.json().expect("log");
    assert_eq!(log.commits.len(), 1);
    assert_eq!(log.commits[0].subject, "initial");
    assert_eq!(log.commits[0].author, "Codedon Test");

    let branches = engine.get(&format!("/v1/git/branches?workspace={}", engine.workspace));
    assert_eq!(branches.status, 200, "{}", branches.text());
    let branches: GitBranchesResponse = branches.json().expect("branches");
    assert_eq!(branches.current.as_deref(), Some("main"));
    assert!(
        branches
            .locals
            .iter()
            .any(|row| row.name == "main" && row.current)
    );
    let _: Vec<GitBranchView> = branches.locals;
}

#[test]
fn hunks_are_deterministic_and_carry_the_stale_guard() {
    let repo = RepoFixture::new();
    repo.two_hunks();
    let engine = Engine::start(true, repo);

    let first = engine.hunks();
    assert_eq!(first.branch.as_deref(), Some("main"));
    assert_eq!(first.limits.files, 500);
    assert_eq!(first.limits.hunks, 2_000);
    assert_eq!(first.limits.patch_bytes, 524_288);
    assert_eq!(first.attribution.source, "heuristic");
    let readme = first
        .files
        .iter()
        .find(|row| row.path.as_str() == "README.md" && !row.staged)
        .expect("README row");
    assert_eq!(readme.hunks.len(), 2, "two separated edits are two hunks");
    for hunk in &readme.hunks {
        assert_eq!(hunk.id.len(), 40);
        assert!(hunk.header.starts_with("@@"));
    }
    assert_eq!(readme.base_sha256.as_str().len(), 64);
    let second = engine.hunks();
    assert_eq!(first.files, second.files);
    assert_eq!(first.total_hunks, second.total_hunks);
}

#[test]
fn a_hunk_can_be_staged_unstaged_and_discarded() {
    let repo = RepoFixture::new();
    repo.two_hunks();
    let engine = Engine::start(true, repo);

    let listing = engine.hunks();
    let readme = listing
        .files
        .iter()
        .find(|row| row.path.as_str() == "README.md" && !row.staged)
        .expect("README row");
    let base = readme.base_sha256.as_str().to_string();
    let hunk_id = readme.hunks[0].id.clone();
    let staged = engine.decide("README.md", &hunk_id, "stage", Some(&base));
    assert_eq!(staged.status, 200, "{}", staged.text());
    let staged: GitHunkDecisionResponse = staged.json().expect("decision");
    assert!(staged.applied);
    assert!(!staged.already_staged);
    assert_eq!(
        staged.target,
        codedon_api::git::GitDecisionTargetView::Index
    );

    // The index side now exists and the same hunk id is an idempotent no-op.
    let after = engine.hunks();
    let staged_row = after
        .files
        .iter()
        .find(|row| row.path.as_str() == "README.md" && row.staged)
        .expect("staged row");
    assert!(!staged_row.hunks.is_empty());
    let staged_id = staged_row.hunks[0].id.clone();
    let again = engine.decide(
        "README.md",
        &staged_id,
        "stage",
        Some(staged_row.base_sha256.as_str()),
    );
    assert_eq!(again.status, 200, "{}", again.text());
    let again: GitHunkDecisionResponse = again.json().expect("decision");
    assert!(again.already_staged);
    assert!(!again.applied);

    let unstaged = engine.decide(
        "README.md",
        &staged_id,
        "unstage",
        Some(staged_row.base_sha256.as_str()),
    );
    assert_eq!(unstaged.status, 200, "{}", unstaged.text());

    // Discard the second work-tree hunk; the other change survives.
    let listing = engine.hunks();
    let readme = listing
        .files
        .iter()
        .find(|row| row.path.as_str() == "README.md" && !row.staged)
        .expect("README row");
    let hunk_id = readme.hunks[1].id.clone();
    let discarded = engine.decide(
        "README.md",
        &hunk_id,
        "discard",
        Some(readme.base_sha256.as_str()),
    );
    assert_eq!(discarded.status, 200, "{}", discarded.text());
    let content = engine.repo.read("README.md");
    assert!(content.contains("line 2 changed"));
    assert!(!content.contains("line 70 changed"));
}

#[test]
fn stale_and_wrong_side_hunk_decisions_are_typed_refusals() {
    let repo = RepoFixture::new();
    repo.two_hunks();
    let engine = Engine::start(true, repo);
    let listing = engine.hunks();
    let readme = listing
        .files
        .iter()
        .find(|row| row.path.as_str() == "README.md" && !row.staged)
        .expect("README row");
    let hunk_id = readme.hunks[0].id.clone();

    let stale = engine.decide("README.md", &hunk_id, "stage", Some(&"a".repeat(64)));
    assert_eq!(stale.status, 409, "{}", stale.text());
    assert_eq!(error_code(&stale), ErrorCode::GitStale);
    assert!(stale.text().contains("expected"));

    let stale_id = engine.decide("README.md", "deadbeef", "stage", None);
    assert_eq!(stale_id.status, 409, "{}", stale_id.text());
    assert_eq!(error_code(&stale_id), ErrorCode::GitHunkConflict);

    let wrong_side = engine.decide("README.md", &hunk_id, "unstage", None);
    assert_eq!(wrong_side.status, 400, "{}", wrong_side.text());
    assert_eq!(error_code(&wrong_side), ErrorCode::GitInvalidHunk);

    let bad_decision = engine.decide("README.md", &hunk_id, "maybe", None);
    assert_eq!(bad_decision.status, 400, "{}", bad_decision.text());
    assert_eq!(error_code(&bad_decision), ErrorCode::InvalidJson);
}

#[test]
fn stage_unstage_commit_and_checkout_work_end_to_end() {
    let repo = RepoFixture::new();
    let unchanged = repo.read("README.md");
    repo.write(
        "README.md",
        &unchanged.replace("line 2\n", "line 2 committed\n"),
    );
    let engine = Engine::start(true, repo);

    let staged = engine.stage(&["README.md"]);
    assert_eq!(staged.status, 200, "{}", staged.text());
    let staged: GitStageResponse = staged.json().expect("stage");
    assert_eq!(staged.staged.len(), 1);

    let status = engine.status();
    let staged_sha = status.staged_sha256.clone().expect("staged digest");
    let commit = engine.post(
        "/v1/git/commit",
        &serde_json::json!({
            "workspace": engine.workspace,
            "message": "update the readme\n\nwith a body",
            "base_sha256": staged_sha,
        }),
    );
    assert_eq!(commit.status, 200, "{}", commit.text());
    let commit: GitCommitResponse = commit.json().expect("commit");
    assert_eq!(commit.summary, "update the readme");
    assert_eq!(commit.commit.len(), 40);
    assert!(commit.files_changed >= 1);

    // The UI's refresh signal is on the event ring.
    let replay = engine.get("/v1/events/replay?limit=200");
    assert_eq!(replay.status, 200, "{}", replay.text());
    let replay: EventsReplayResponse = replay.json().expect("replay");
    assert!(
        replay
            .events
            .iter()
            .any(|event| event.event_type() == EventType::GitChanged),
        "a successful commit publishes git.changed"
    );

    let unstage = engine.unstage(&["README.md"]);
    // The path is still tracked but no longer changed; git restore is a successful no-op.
    assert_eq!(unstage.status, 200, "{}", unstage.text());

    let checkout = engine.post(
        "/v1/git/checkout",
        &serde_json::json!({"workspace": engine.workspace, "branch": "feature", "create": true}),
    );
    assert_eq!(checkout.status, 200, "{}", checkout.text());
    let checkout: GitCheckoutResponse = checkout.json().expect("checkout");
    assert_eq!(checkout.branch.as_deref(), Some("feature"));
    assert!(checkout.created);
    let branches: GitBranchesResponse = engine
        .get(&format!("/v1/git/branches?workspace={}", engine.workspace))
        .json()
        .expect("branches");
    assert_eq!(branches.current.as_deref(), Some("feature"));
}

#[test]
fn untracked_files_are_staged_and_commit_paths_are_staged_first() {
    let repo = RepoFixture::new();
    repo.write("notes/new.txt", "fresh content\n");
    let engine = Engine::start(true, repo);

    let status = engine.status();
    assert!(
        status.files.iter().any(|row| {
            row.path.as_str() == "notes/new.txt"
                && row.status == codedon_api::git::GitFileStatusView::Untracked
        }),
        "{:?}",
        status.files
    );
    let staged = engine.post(
        "/v1/git/commit",
        &serde_json::json!({
            "workspace": engine.workspace,
            "message": "add a note",
            "paths": [{"path": "notes/new.txt"}],
        }),
    );
    assert_eq!(staged.status, 200, "{}", staged.text());
    let staged: GitCommitResponse = staged.json().expect("commit");
    assert_eq!(staged.summary, "add a note");
    assert!(
        !engine
            .status()
            .files
            .iter()
            .any(|row| row.path.as_str() == "notes/new.txt")
    );
}

#[test]
fn mutations_require_trust_while_reads_are_allowed() {
    let repo = RepoFixture::new();
    repo.write("README.md", "line 1\nline 2 untrusted\nline 3\nline 4\n");
    let engine = Engine::start(false, repo);
    assert_eq!(engine.status().branch.as_deref(), Some("main"));
    let staged = engine.stage(&["README.md"]);
    assert_eq!(staged.status, 409, "{}", staged.text());
    assert_eq!(error_code(&staged), ErrorCode::WorkspaceNotTrusted);
}

#[test]
fn conforming_and_secret_paths_are_refused_before_git_runs() {
    let repo = RepoFixture::new();
    repo.write(".env", "TOKEN=super-secret\n");
    let engine = Engine::start(true, repo);

    let escape = engine.get(&format!(
        "/v1/git/diff?workspace={}&path=../escape.txt",
        engine.workspace
    ));
    assert_eq!(escape.status, 400, "{}", escape.text());
    assert_eq!(error_code(&escape), ErrorCode::InvalidQuery);

    let metadata = engine.get(&format!(
        "/v1/git/diff?workspace={}&path=.git/config",
        engine.workspace
    ));
    assert_eq!(metadata.status, 400, "{}", metadata.text());
    assert_eq!(error_code(&metadata), ErrorCode::GitProtectedPath);

    let secret = engine.get(&format!(
        "/v1/git/diff?workspace={}&path=.env",
        engine.workspace
    ));
    assert_eq!(secret.status, 403, "{}", secret.text());
    assert_eq!(error_code(&secret), ErrorCode::FileSecretRefused);

    let stage_secret = engine.post(
        "/v1/git/stage",
        &serde_json::json!({
            "workspace": engine.workspace,
            "paths": [{"path": ".env"}],
        }),
    );
    assert_eq!(stage_secret.status, 403, "{}", stage_secret.text());
    assert_eq!(error_code(&stage_secret), ErrorCode::FileSecretRefused);
}

#[test]
fn a_plain_folder_is_not_a_git_repository() {
    let temp = tempfile::TempDir::new().expect("plain dir");
    std::fs::write(temp.path().join("README.md"), "plain\n").expect("write");
    let path = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("path");
    let process = EngineProcess::start(TestDataDir::new());
    let response = api(
        process.port(),
        &process.token(),
        json_request(
            "POST",
            "/v1/workspaces",
            &serde_json::json!({"path": path.as_str(), "trust": true}),
        ),
    );
    assert_eq!(response.status, 201, "{}", response.text());
    let created: WorkspaceResponse = response.json().expect("workspace");
    let status = api(
        process.port(),
        &process.token(),
        HttpRequest::get(format!("/v1/git/status?workspace={}", created.workspace.id)),
    );
    assert_eq!(status.status, 400, "{}", status.text());
    assert_eq!(error_code(&status), ErrorCode::GitNotRepository);
}

#[test]
fn commit_refusals_branch_rules_and_path_caps() {
    let repo = RepoFixture::new();
    let engine = Engine::start(true, repo);

    let nothing = engine.post(
        "/v1/git/commit",
        &serde_json::json!({"workspace": engine.workspace, "message": "nothing"}),
    );
    assert_eq!(nothing.status, 409, "{}", nothing.text());
    assert_eq!(error_code(&nothing), ErrorCode::GitNothingToCommit);

    let empty = engine.post(
        "/v1/git/commit",
        &serde_json::json!({"workspace": engine.workspace, "message": "   "}),
    );
    assert_eq!(empty.status, 400, "{}", empty.text());
    assert_eq!(error_code(&empty), ErrorCode::GitEmptyMessage);

    let long = engine.post(
        "/v1/git/commit",
        &serde_json::json!({"workspace": engine.workspace, "message": "x".repeat(20_001)}),
    );
    assert_eq!(long.status, 400, "{}", long.text());
    assert_eq!(error_code(&long), ErrorCode::GitInvalidMessage);

    let missing = engine.post(
        "/v1/git/checkout",
        &serde_json::json!({"workspace": engine.workspace, "branch": "does-not-exist"}),
    );
    assert_eq!(missing.status, 409, "{}", missing.text());
    assert_eq!(error_code(&missing), ErrorCode::GitCheckoutFailed);

    for branch in ["bad branch", "../escape", "-rf", ""] {
        let response = engine.post(
            "/v1/git/checkout",
            &serde_json::json!({"workspace": engine.workspace, "branch": branch}),
        );
        assert_eq!(response.status, 400, "branch {branch}: {}", response.text());
        assert_eq!(error_code(&response), ErrorCode::GitInvalidBranch);
    }

    let too_many: Vec<serde_json::Value> = (0..1_001)
        .map(|index| serde_json::json!({ "path": format!("file-{index}.txt") }))
        .collect();
    let response = engine.post(
        "/v1/git/stage",
        &serde_json::json!({"workspace": engine.workspace, "paths": too_many}),
    );
    assert_eq!(response.status, 400, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::InvalidRequest);

    let empty_paths = engine.post(
        "/v1/git/stage",
        &serde_json::json!({"workspace": engine.workspace, "paths": []}),
    );
    assert_eq!(empty_paths.status, 400, "{}", empty_paths.text());
}

#[test]
fn a_large_patch_is_cut_and_has_no_hunk_actions() {
    let repo = RepoFixture::new();
    // 8,000 changed lines is comfortably over the 512 KiB per-file patch cap.
    let mut big = String::new();
    for index in 0..8_000 {
        big.push_str(&format!("changed line {index} with some padding text\n"));
    }
    repo.write("src/big.txt", &big);
    git(repo.path(), &["add", "--", "src/big.txt"]);
    git(repo.path(), &["commit", "-qm", "big file"]);
    let mut bigger = String::new();
    for index in 0..8_000 {
        bigger.push_str(&format!("different line {index} with some padding text\n"));
    }
    repo.write("src/big.txt", &bigger);
    let engine = Engine::start(true, repo);

    let listing = engine.hunks();
    let row = listing
        .files
        .iter()
        .find(|row| row.path.as_str() == "src/big.txt")
        .expect("big row");
    assert!(row.truncated, "the patch is cut at the 512 KiB cap");
    let response = engine.decide(
        "src/big.txt",
        "whatever",
        "stage",
        Some(row.base_sha256.as_str()),
    );
    assert_eq!(response.status, 413, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::GitPatchTooLarge);
}

// ── gap phase: per-line staging and the SCM inspector ──────────────────────────────────────

/// The index of one changed line in a wire hunk, by kind and exact text.
fn wire_line(
    hunk: &codedon_api::git::GitHunkView,
    kind: codedon_api::git::GitHunkLineKindView,
    text: &str,
) -> u32 {
    hunk.lines
        .iter()
        .enumerate()
        .find(|(_, line)| line.kind == kind && line.text == text)
        .map(|(index, _)| u32::try_from(index).expect("index fits"))
        .unwrap_or_else(|| {
            panic!(
                "hunk has no {kind:?} line {text:?}: {:?}",
                hunk.lines
                    .iter()
                    .map(|line| (line.kind, line.text.as_str()))
                    .collect::<Vec<_>>()
            )
        })
}

/// Every changed-line index in a wire hunk.
fn wire_changed_lines(hunk: &codedon_api::git::GitHunkView) -> Vec<u32> {
    hunk.lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.kind != codedon_api::git::GitHunkLineKindView::Context)
        .map(|(index, _)| u32::try_from(index).expect("index fits"))
        .collect()
}

#[test]
fn selected_lines_stage_unstage_and_discard_through_the_route() {
    let repo = RepoFixture::new();
    repo.two_hunks();
    let engine = Engine::start(true, repo);

    let listing = engine.hunks();
    let readme = listing
        .files
        .iter()
        .find(|row| row.path.as_str() == "README.md" && !row.staged)
        .expect("work-tree row");
    let hunk = &readme.hunks[0];
    let selection = [(
        hunk.id.as_str(),
        &[
            wire_line(
                hunk,
                codedon_api::git::GitHunkLineKindView::Added,
                "line 2 changed",
            ),
            wire_line(
                hunk,
                codedon_api::git::GitHunkLineKindView::Removed,
                "line 2",
            ),
        ][..],
    )];
    let staged = engine.decide_lines(
        "README.md",
        false,
        "stage",
        readme.base_sha256.as_str(),
        &selection,
    );
    assert_eq!(staged.status, 200, "{}", staged.text());
    let staged: GitLineDecisionResponse = staged.json().expect("line decision");
    assert!(staged.applied);
    assert_eq!(staged.lines, 2);
    assert_eq!(
        staged.target,
        codedon_api::git::GitDecisionTargetView::Index
    );
    assert!(
        engine
            .status()
            .files
            .iter()
            .any(|row| row.path.as_str() == "README.md" && row.staged)
    );

    // The unselected line-70 change is still a work-tree hunk only.
    let after = engine.hunks();
    let worktree = after
        .files
        .iter()
        .find(|row| row.path.as_str() == "README.md" && !row.staged)
        .expect("work-tree row");
    assert_eq!(worktree.hunks.len(), 1);
    assert!(
        worktree.hunks[0]
            .lines
            .iter()
            .any(|line| line.text == "line 70 changed")
    );
    let staged_row = after
        .files
        .iter()
        .find(|row| row.path.as_str() == "README.md" && row.staged)
        .expect("staged row");
    let staged_hunk = &staged_row.hunks[0];

    // Unstage exactly the staged lines again.
    let changed = wire_changed_lines(staged_hunk);
    let unstaged = engine.decide_lines(
        "README.md",
        true,
        "unstage",
        staged_row.base_sha256.as_str(),
        &[(staged_hunk.id.as_str(), changed.as_slice())],
    );
    assert_eq!(unstaged.status, 200, "{}", unstaged.text());
    assert!(
        engine
            .status()
            .files
            .iter()
            .all(|row| !(row.path.as_str() == "README.md" && row.staged))
    );

    // Discard only the line-70 hunk's lines: line 2 changed survives in the work tree.
    let listing = engine.hunks();
    let readme = listing
        .files
        .iter()
        .find(|row| row.path.as_str() == "README.md" && !row.staged)
        .expect("work-tree row");
    let hunk_70 = readme
        .hunks
        .iter()
        .find(|hunk| hunk.lines.iter().any(|line| line.text == "line 70 changed"))
        .expect("line-70 hunk");
    let discarded = engine.decide_lines(
        "README.md",
        false,
        "discard",
        readme.base_sha256.as_str(),
        &[(hunk_70.id.as_str(), wire_changed_lines(hunk_70).as_slice())],
    );
    assert_eq!(discarded.status, 200, "{}", discarded.text());
    let content = engine.repo.read("README.md");
    assert!(content.contains("line 2 changed"));
    assert!(!content.contains("line 70 changed"));
}

#[test]
fn line_decisions_refuse_stale_binary_context_and_unsafe_targets() {
    let repo = RepoFixture::new();
    repo.two_hunks();
    let engine = Engine::start(true, repo);
    let listing = engine.hunks();
    let readme = listing
        .files
        .iter()
        .find(|row| row.path.as_str() == "README.md" && !row.staged)
        .expect("work-tree row");
    let hunk = &readme.hunks[0];
    let added = wire_line(
        hunk,
        codedon_api::git::GitHunkLineKindView::Added,
        "line 2 changed",
    );
    let stale = engine.decide_lines(
        "README.md",
        false,
        "stage",
        &"a".repeat(64),
        &[(hunk.id.as_str(), &[added][..])],
    );
    assert_eq!(stale.status, 409, "{}", stale.text());
    assert_eq!(error_code(&stale), ErrorCode::GitStale);

    // A context line is not a decision target.
    let context = hunk
        .lines
        .iter()
        .position(|line| line.kind == codedon_api::git::GitHunkLineKindView::Context)
        .map(|index| u32::try_from(index).expect("index"))
        .expect("context line");
    let refused = engine.decide_lines(
        "README.md",
        false,
        "stage",
        readme.base_sha256.as_str(),
        &[(hunk.id.as_str(), &[context][..])],
    );
    assert_eq!(refused.status, 400, "{}", refused.text());
    assert_eq!(error_code(&refused), ErrorCode::GitInvalidHunk);

    // Wrong side: an unstaged row cannot be unstaged.
    let wrong_side = engine.decide_lines(
        "README.md",
        false,
        "unstage",
        readme.base_sha256.as_str(),
        &[(hunk.id.as_str(), &[added][..])],
    );
    assert_eq!(wrong_side.status, 400, "{}", wrong_side.text());
    assert_eq!(error_code(&wrong_side), ErrorCode::GitInvalidHunk);

    // Secret-shaped and VCS paths are refused before git runs.
    let secret = engine.decide_lines(
        ".env",
        false,
        "stage",
        &"a".repeat(64),
        &[(hunk.id.as_str(), &[added][..])],
    );
    assert_eq!(secret.status, 403, "{}", secret.text());
    assert_eq!(error_code(&secret), ErrorCode::FileSecretRefused);
    let protected = engine.decide_lines(
        ".git/config",
        false,
        "stage",
        &"a".repeat(64),
        &[(hunk.id.as_str(), &[added][..])],
    );
    assert_eq!(protected.status, 400, "{}", protected.text());
    assert_eq!(error_code(&protected), ErrorCode::GitProtectedPath);

    // A binary file has no selectable lines (it is listed with no hunks).
    engine.repo.write("image.bin", "\u{0}\u{1}\u{2}");
    git(engine.repo.path(), &["add", "--", "image.bin"]);
    git(engine.repo.path(), &["commit", "-qm", "binary"]);
    engine.repo.write("image.bin", "\u{0}\u{9}\u{9}");
    let binary = engine.decide_lines(
        "image.bin",
        false,
        "stage",
        &"a".repeat(64),
        &[(hunk.id.as_str(), &[added][..])],
    );
    assert_eq!(binary.status, 415, "{}", binary.text());
    assert_eq!(error_code(&binary), ErrorCode::BinaryFile);
}

#[test]
fn info_and_outline_describe_the_selected_file() {
    let repo = RepoFixture::new();
    let engine = Engine::start(true, repo);
    engine
        .repo
        .write("README.md", "line 1\nline 2 changed\nline 3\n");
    let info = engine.info("README.md");
    assert_eq!(info.path.as_str(), "README.md");
    assert_eq!(info.size, 29);
    assert!(!info.binary);
    assert_eq!(info.encoding, GitFileEncodingView::Utf8);
    assert_eq!(info.language.as_deref(), Some("markdown"));
    assert!(!info.staged.changed);
    assert!(info.unstaged.changed);
    assert_eq!(info.unstaged.added, 1);
    // The fixture README has 80 lines; replacing line 2 and dropping lines 4-80 removes 78.
    assert_eq!(info.unstaged.removed, 78);

    // The outline comes from the tree-sitter fallback and is in document order.
    engine
        .repo
        .write("src/lib.rs", "pub fn a() {}\npub fn b() {}\n");
    let outline = engine.outline("src/lib.rs");
    assert_eq!(outline.source, "tree_sitter");
    assert!(!outline.truncated);
    let names: Vec<(&str, u32)> = outline
        .symbols
        .iter()
        .map(|symbol| (symbol.name.as_str(), symbol.line))
        .collect();
    assert!(names.contains(&("a", 1)), "outline: {names:?}");
    assert!(names.contains(&("b", 2)), "outline: {names:?}");
    assert!(
        outline
            .symbols
            .iter()
            .any(|symbol| symbol.kind == "function")
    );

    // A binary file reports git's verdict and the encoding sniff.
    engine.repo.write("image.bin", "\u{0}\u{1}\u{2}");
    git(engine.repo.path(), &["add", "--", "image.bin"]);
    git(engine.repo.path(), &["commit", "-qm", "binary"]);
    engine.repo.write("image.bin", "\u{0}\u{9}\u{9}");
    let binary = engine.info("image.bin");
    assert!(binary.binary);
    assert_eq!(binary.encoding, GitFileEncodingView::Binary);

    // A file with no change has nothing to inspect.
    engine.repo.write("src/clean.rs", "pub fn clean() {}\n");
    git(engine.repo.path(), &["add", "--", "src/clean.rs"]);
    git(engine.repo.path(), &["commit", "-qm", "clean"]);
    let clean = engine.get(&format!(
        "/v1/git/info?workspace={}&path=src/clean.rs",
        engine.workspace
    ));
    assert_eq!(clean.status, 404, "{}", clean.text());
    assert_eq!(error_code(&clean), ErrorCode::FileNotFound);
}
