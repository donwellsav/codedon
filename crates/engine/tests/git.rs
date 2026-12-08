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
    ErrorCode, EventsReplayResponse, GitBlameResponse, GitBranchView, GitBranchesResponse,
    GitCheckoutResponse, GitCommitCompareResponse, GitCommitDetailResponse, GitCommitResponse,
    GitConflictAbortResponse, GitConflictActionResponse, GitConflictActionView,
    GitConflictCodeView, GitConflictContinueResponse, GitConflictDataResponse,
    GitConflictOperationView, GitConflictResolveResponse, GitConflictsResponse, GitDiffResponse,
    GitFileEncodingView, GitFileInfoResponse, GitHistoryResponse, GitHunkDecisionResponse,
    GitHunksResponse, GitLineDecisionResponse, GitLogResponse, GitOperationResponse,
    GitOperationStateView, GitOutlineResponse, GitRemoteJobResponse, GitRemoteJobResultResponse,
    GitRemoteOperationView, GitRemoteResponse, GitRemotesResponse, GitRevertResponse,
    GitShowResponse, GitStageResponse, GitStartOperationView, GitStatusResponse,
    GitSubmoduleJobResponse, GitSubmoduleStateView, GitSubmodulesResponse, GitTagCreateResponse,
    GitTagsResponse, GitWorktreeAddResponse, GitWorktreePruneResponse, GitWorktreeRemoveResponse,
    GitWorktreesResponse, JobView, WorkspaceResponse,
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

    /// A request with a longer client deadline: worktree/submodule setup does heavy filesystem work
    /// while the engine's workspace watcher is also reading the repository, so the default 2 s test
    /// deadline is too tight for a first mutation. This is test-infrastructure headroom, not a
    /// relaxed engine deadline (the engine's own request deadline is unchanged and asserted
    /// elsewhere).
    fn send_slow(&self, request: HttpRequest) -> HttpResponse {
        codedond::client::send(
            self.process.port(),
            &authenticated(&self.process.token(), request),
            std::time::Duration::from_secs(15),
        )
        .expect("request")
    }

    fn post_slow(&self, path: &str, body: &serde_json::Value) -> HttpResponse {
        self.send_slow(json_request("POST", path, body))
    }

    fn get_slow(&self, path: &str) -> HttpResponse {
        self.send_slow(HttpRequest::get(path))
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
fn hunks_omit_unmerged_paths_instead_of_failing() {
    let repo = RepoFixture::new();
    git(repo.path(), &["checkout", "-qb", "feature"]);
    repo.write("README.md", "feature\n");
    git(repo.path(), &["commit", "-qam", "feature"]);
    git(repo.path(), &["checkout", "-q", "main"]);
    repo.write("README.md", "main\n");
    git(repo.path(), &["commit", "-qam", "main"]);
    let merge = Command::new("git")
        .arg("-C")
        .arg(repo.path())
        .args(["merge", "feature"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("git merge runs");
    assert!(!merge.status.success(), "the merge must conflict");
    let engine = Engine::start(true, repo);
    let response = engine.get(&format!("/v1/git/hunks?workspace={}", engine.workspace));
    assert_eq!(response.status, 200, "hunks: {}", response.text());
    let listing: GitHunksResponse = response.json().expect("hunks");
    assert!(
        listing
            .files
            .iter()
            .all(|file| file.path.as_str() != "README.md"),
        "the unmerged path belongs to the Merge surface"
    );
}

#[test]
fn compare_revisions_lists_files_and_the_patch() {
    let repo = RepoFixture::new();
    repo.write("src/lib.rs", "pub fn a() {}\npub fn b() {}\n");
    git(repo.path(), &["add", "-A"]);
    git(repo.path(), &["commit", "-qm", "grow"]);
    let engine = Engine::start(true, repo);
    let log = engine.get(&format!(
        "/v1/git/log?workspace={}&limit=10",
        engine.workspace
    ));
    assert_eq!(log.status, 200, "{}", log.text());
    let log: GitLogResponse = log.json().expect("log");
    let newest = &log.commits[0].sha;
    let parent = &log.commits[1].sha;
    let response = engine.get(&format!(
        "/v1/git/compare?workspace={}&from={parent}&to={newest}",
        engine.workspace
    ));
    assert_eq!(response.status, 200, "{}", response.text());
    let compare: GitCommitCompareResponse = response.json().expect("compare");
    assert!(
        compare
            .files
            .iter()
            .any(|file| file.path.as_str() == "src/lib.rs")
    );
    assert!(
        compare
            .patch
            .contains("diff --git a/src/lib.rs b/src/lib.rs")
    );
    assert!(!compare.truncated);
}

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

// ── history, blame and the remote verbs (gap phase git-history, schema revision 29) ─────────

/// The extra authenticated helpers the new routes need, kept out of `Engine`'s B8.1 surface.
fn history_for(engine: &Engine, path: &str, limit: u32) -> GitHistoryResponse {
    let path_filter = if path.is_empty() {
        String::new()
    } else {
        format!("&path={path}")
    };
    let response = engine.get(&format!(
        "/v1/git/history?workspace={}&limit={limit}{path_filter}",
        engine.workspace
    ));
    assert_eq!(response.status, 200, "{}", response.text());
    response.json().expect("history")
}

fn blame_for(engine: &Engine, path: &str) -> GitBlameResponse {
    let response = engine.get(&format!(
        "/v1/git/blame?workspace={}&path={path}",
        engine.workspace
    ));
    assert_eq!(response.status, 200, "{}", response.text());
    response.json().expect("blame")
}

fn commit_detail_for(engine: &Engine, sha: &str) -> GitCommitDetailResponse {
    let response = engine.get(&format!(
        "/v1/git/commit?workspace={}&sha={sha}",
        engine.workspace
    ));
    assert_eq!(response.status, 200, "{}", response.text());
    response.json().expect("commit detail")
}

fn show_for(engine: &Engine, sha: &str, path: &str) -> GitShowResponse {
    let response = engine.get(&format!(
        "/v1/git/show?workspace={}&sha={sha}&path={path}",
        engine.workspace
    ));
    assert_eq!(response.status, 200, "{}", response.text());
    response.json().expect("show")
}

fn remotes_for(engine: &Engine) -> GitRemotesResponse {
    let response = engine.get(&format!("/v1/git/remotes?workspace={}", engine.workspace));
    assert_eq!(response.status, 200, "{}", response.text());
    response.json().expect("remotes")
}

fn branches_for(engine: &Engine) -> GitBranchesResponse {
    let response = engine.get(&format!("/v1/git/branches?workspace={}", engine.workspace));
    assert_eq!(response.status, 200, "{}", response.text());
    response.json().expect("branches")
}

/// Submit one network verb and require the durable-job acceptance (`202` + a queued/running row).
fn submit_remote(engine: &Engine, verb: &str, body: serde_json::Value) -> GitRemoteJobResponse {
    let response = engine.post(&format!("/v1/git/{verb}"), &body);
    assert_eq!(response.status, 202, "{}", response.text());
    let accepted: GitRemoteJobResponse = response.json().expect("remote job response");
    assert!(
        accepted.job.phase == "queued" || accepted.job.phase == "running",
        "the accepted job must not have settled yet: {}",
        accepted.job.phase
    );
    assert_eq!(accepted.job.kind, "git");
    accepted
}

/// Poll the durable row until it reaches a terminal phase.
fn wait_job(engine: &Engine, job: &str, timeout: std::time::Duration) -> JobView {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let response = engine.get(&format!("/v1/jobs/{job}"));
        assert_eq!(response.status, 200, "{}", response.text());
        let row: JobView = response.json().expect("job row");
        if row.phase != "queued" && row.phase != "running" {
            return row;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "job {job} did not settle within {timeout:?}: {row:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

/// The typed result of a settled remote job (`GET /v1/git/remote-jobs/{id}`).
fn remote_result(engine: &Engine, job: &str) -> GitRemoteJobResultResponse {
    let response = engine.get(&format!("/v1/git/remote-jobs/{job}"));
    assert_eq!(response.status, 200, "{}", response.text());
    let result: GitRemoteJobResultResponse = response.json().expect("remote job result");
    assert!(result.settled, "the result route must see the settled job");
    result
}

fn remote_verb_ok(
    engine: &Engine,
    verb: &str,
    operation: GitRemoteOperationView,
) -> GitRemoteResponse {
    let accepted = submit_remote(
        engine,
        verb,
        serde_json::json!({ "workspace": engine.workspace }),
    );
    let row = wait_job(engine, &accepted.job.id, std::time::Duration::from_secs(60));
    assert_eq!(row.phase, "succeeded", "{row:?}");
    let result = remote_result(engine, &accepted.job.id);
    let outcome = result.outcome.expect("a succeeded job has an outcome");
    assert!(result.refusal.is_none());
    assert_eq!(outcome.operation, operation);
    assert!(!outcome.remote.is_empty());
    outcome
}

/// Run a verb expected to fail **while its durable job runs**, and return its typed refusal.
fn remote_verb_refused(
    engine: &Engine,
    verb: &str,
    body: serde_json::Value,
    expected: ErrorCode,
) -> codedon_api::GitRemoteRefusalView {
    let accepted = submit_remote(engine, verb, body);
    let row = wait_job(engine, &accepted.job.id, std::time::Duration::from_secs(60));
    assert_eq!(row.phase, "failed", "{row:?}");
    let result = remote_result(engine, &accepted.job.id);
    assert!(result.outcome.is_none());
    let refusal = result
        .refusal
        .expect("a failed remote job has a typed refusal");
    assert_eq!(refusal.code, expected, "{refusal:?}");
    refusal
}

/// The raw `POST /v1/git/{verb}` (for the preflight refusals, which answer synchronously).
fn remote_verb(engine: &Engine, verb: &str) -> HttpResponse {
    engine.post(
        &format!("/v1/git/{verb}"),
        &serde_json::json!({ "workspace": engine.workspace }),
    )
}

/// A real bare remote path (`git init --bare`).
fn bare_remote() -> tempfile::TempDir {
    let temp = tempfile::TempDir::new().expect("bare remote");
    git(temp.path(), &["init", "-q", "--bare", "-b", "main"]);
    temp
}

/// Poll until the job is running (a slow remote keeps it there).
fn wait_job_running(engine: &Engine, job: &str) -> JobView {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let response = engine.get(&format!("/v1/jobs/{job}"));
        assert_eq!(response.status, 200, "{}", response.text());
        let row: JobView = response.json().expect("job row");
        if row.phase == "running" {
            return row;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "job {job} never started: {row:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn blame_history_and_commit_detail_read_the_repository() {
    let repo = RepoFixture::new();
    let engine = Engine::start(true, repo);
    // A merge gives the history graph two parents and a lane change.
    git(engine.repo.path(), &["checkout", "-q", "-b", "side"]);
    engine.repo.write("side.txt", "side\n");
    git(engine.repo.path(), &["add", "--", "side.txt"]);
    git(engine.repo.path(), &["commit", "-qm", "side work"]);
    git(engine.repo.path(), &["checkout", "-q", "main"]);
    engine.repo.write("main.txt", "main\n");
    git(engine.repo.path(), &["add", "--", "main.txt"]);
    git(engine.repo.path(), &["commit", "-qm", "main work"]);
    git(
        engine.repo.path(),
        &["merge", "-q", "--no-ff", "side", "-m", "merge side"],
    );

    // Blame: one row per line, the fixture's author, and the head commit for the untouched file.
    let blame = blame_for(&engine, "README.md");
    assert_eq!(blame.lines.len(), 80);
    assert_eq!(blame.total_lines, 80);
    assert_eq!(blame.lines[0].line, 1);
    assert_eq!(blame.lines[0].author, "Codedon Test");
    assert!(blame.lines[0].commit.len() >= 40);
    assert!(!blame.truncated);
    assert!(!blame.binary);
    // A missing path and an injection-shaped revision are typed refusals, never 500s.
    let missing = engine.get(&format!(
        "/v1/git/blame?workspace={}&path=README.md&rev=--cached",
        engine.workspace
    ));
    assert_eq!(missing.status, 400, "{}", missing.text());
    assert_eq!(error_code(&missing), ErrorCode::GitInvalidRevision);
    let missing = engine.get(&format!(
        "/v1/git/blame?workspace={}&path=src/missing.rs",
        engine.workspace
    ));
    assert_eq!(missing.status, 404, "{}", missing.text());
    assert_eq!(error_code(&missing), ErrorCode::FileNotFound);

    // History: the merge row has two parents, lanes are computed and edges connect rows.
    let history = history_for(&engine, "", 50);
    assert_eq!(history.branch.as_deref(), Some("main"));
    assert!(history.commits.len() >= 4);
    assert!(history.lanes >= 2);
    assert!(!history.truncated);
    assert_eq!(history.commits[0].subject, "merge side");
    assert_eq!(history.commits[0].parents.len(), 2);
    assert_eq!(history.commits[0].lane, 0);
    assert!(
        history.commits[0]
            .refs
            .iter()
            .any(|decoration| decoration.contains("HEAD"))
    );
    assert!(
        history
            .edges
            .iter()
            .any(|edge| edge.from == 0 && edge.to.is_some())
    );
    // A two-row page is cut and says so.
    let page = history_for(&engine, "", 2);
    assert_eq!(page.commits.len(), 2);
    assert!(page.truncated);
    // A path filter narrows the page.
    let filtered = history_for(&engine, "main.txt", 50);
    assert!(
        filtered
            .commits
            .iter()
            .any(|commit| commit.subject == "main work")
    );
    assert!(
        !filtered
            .commits
            .iter()
            .any(|commit| commit.subject == "side work")
    );

    // Commit detail: identity, body and the merge's changed files.
    let head = &history.commits[0];
    let detail = commit_detail_for(&engine, &head.sha);
    assert_eq!(detail.sha, head.sha);
    assert_eq!(detail.subject, "merge side");
    assert_eq!(detail.parents.len(), 2);
    assert_eq!(detail.author, "Codedon Test");
    assert!(!detail.files_truncated);
    assert_eq!(detail.files_skipped, 0);
    assert!(
        detail
            .files
            .iter()
            .any(|file| file.path.as_str() == "side.txt")
    );

    // One file at a commit: read-only text at the first commit, and a typed missing path.
    let root_commit = history
        .commits
        .iter()
        .find(|commit| commit.parents.is_empty())
        .expect("root commit");
    let shown = show_for(&engine, &root_commit.sha, "README.md");
    assert!(shown.text.contains("line 1"));
    assert!(!shown.binary);
    assert!(!shown.truncated);
    let missing = engine.get(&format!(
        "/v1/git/show?workspace={}&sha={}&path=src/missing.rs",
        engine.workspace, root_commit.sha
    ));
    assert_eq!(missing.status, 404, "{}", missing.text());
    assert_eq!(error_code(&missing), ErrorCode::FileNotFound);
    // A read-only history route needs no trust (the fixture workspace is trusted either way; a
    // prose check that a mutation does need it lives in the B8.1 suite).
    let branches = engine.get(&format!("/v1/git/branches?workspace={}", engine.workspace));
    assert_eq!(branches.status, 200);
}

#[test]
fn remotes_fetch_pull_and_push_round_trip_over_a_real_bare_remote() {
    let bare = bare_remote();
    let remote_path = bare.path().to_string_lossy().to_string();
    let repo = RepoFixture::new();
    git(repo.path(), &["remote", "add", "origin", &remote_path]);
    git(repo.path(), &["push", "-q", "-u", "origin", "main"]);
    let engine = Engine::start(true, repo);

    // The remotes route lists origin with its upstream and no drift.
    let remotes = remotes_for(&engine);
    assert_eq!(remotes.current.as_deref(), Some("main"));
    assert_eq!(remotes.remotes.len(), 1);
    assert_eq!(remotes.remotes[0].name, "origin");
    assert_eq!(remotes.remotes[0].upstream.as_deref(), Some("origin/main"));
    assert_eq!(
        (remotes.remotes[0].ahead, remotes.remotes[0].behind),
        (0, 0)
    );
    assert!(!remotes.remotes[0].tracking.is_empty());

    // A local commit is one ahead; push moves the remote over the real bare repo **as a durable
    // job**: the route answered 202 and the typed outcome is read from the job's result route.
    engine
        .repo
        .write("README.md", "line 1\nline 2\nline 3\nline 4\n");
    git(engine.repo.path(), &["add", "--", "README.md"]);
    git(engine.repo.path(), &["commit", "-qm", "local work"]);
    let ahead = remotes_for(&engine);
    assert_eq!(ahead.remotes[0].ahead, 1);
    let push = remote_verb_ok(&engine, "push", GitRemoteOperationView::Push);
    assert!(push.updated);
    assert!(!push.up_to_date);
    assert_eq!(push.branch.as_deref(), Some("main"));
    assert!(!push.steps.is_empty());
    // The second push is a no-op that never claims an update.
    let push = remote_verb_ok(&engine, "push", GitRemoteOperationView::Push);
    assert!(push.up_to_date);
    assert!(!push.updated);
    // Fetch on a pushed tree is up to date.
    let fetch = remote_verb_ok(&engine, "fetch", GitRemoteOperationView::Fetch);
    assert!(fetch.up_to_date);
    assert!(fetch.branch.is_none());

    // The durable job is a first-class row: it answers the job list by kind and its log holds
    // git's own progress, not a re-rendered summary.
    let jobs = engine.get("/v1/jobs?kind=git&status=all");
    assert_eq!(jobs.status, 200, "{}", jobs.text());
    let listed: codedon_api::JobListResponse = jobs.json().expect("job list");
    assert!(listed.jobs.iter().any(|row| row.kind == "git"));
    let latest = listed
        .jobs
        .iter()
        .find(|row| row.phase == "succeeded" && row.argv.iter().any(|argument| argument == "push"))
        .expect("a settled push job");
    let log = engine.get(&format!("/v1/jobs/{}/log?lines=200", latest.id));
    assert_eq!(log.status, 200, "{}", log.text());
    let chunk: codedon_api::JobLogChunk = log.json().expect("job log");
    assert!(chunk.bytes > 0);
    assert!(
        chunk.data.contains("[stdout]") || chunk.data.contains("[stderr]"),
        "the log is git's own captured output: {}",
        chunk.data
    );

    // The branch listing now carries the remote-tracking rows and upstream drift.
    let branch_list = branches_for(&engine);
    assert_eq!(branch_list.current.as_deref(), Some("main"));
    let main = branch_list
        .locals
        .iter()
        .find(|row| row.name == "main")
        .expect("main row");
    assert_eq!(main.upstream.as_deref(), Some("origin/main"));
    assert!(
        branch_list
            .remotes
            .iter()
            .any(|row| row.name == "origin/main" && row.remote == "origin" && row.branch == "main")
    );

    // A clone of the bare remote is a second workspace; it pulls the pushed commit as a job.
    let clone_dir = tempfile::TempDir::new().expect("clone");
    git(clone_dir.path(), &["clone", "-q", &remote_path, "."]);
    let process = &engine.process;
    let response = api(
        process.port(),
        &process.token(),
        json_request(
            "POST",
            "/v1/workspaces",
            &serde_json::json!({
                "path": AbsolutePath::parse_host(&clone_dir.path().to_string_lossy())
                    .expect("clone path")
                    .as_str(),
                "trust": true,
            }),
        ),
    );
    assert_eq!(response.status, 201, "{}", response.text());
    let clone: WorkspaceResponse = response.json().expect("clone workspace");
    let clone_id = clone.workspace.id.as_str().to_string();

    // A pushes one more commit; the clone pulls it (fast-forward through the real remote).
    engine.repo.write("a.txt", "a\n");
    git(engine.repo.path(), &["add", "--", "a.txt"]);
    git(engine.repo.path(), &["commit", "-qm", "a work"]);
    remote_verb_ok(&engine, "push", GitRemoteOperationView::Push);
    let accepted = submit_remote(
        &engine,
        "pull",
        serde_json::json!({ "workspace": clone_id }),
    );
    let row = wait_job(
        &engine,
        &accepted.job.id,
        std::time::Duration::from_secs(60),
    );
    assert_eq!(row.phase, "succeeded", "{row:?}");
    let pull = remote_result(&engine, &accepted.job.id)
        .outcome
        .expect("pull outcome");
    assert!(pull.updated);
    assert!(!pull.steps.is_empty());
    assert_eq!(
        std::fs::read_to_string(clone_dir.path().join("a.txt")).expect("a.txt"),
        "a\n"
    );
}

#[test]
fn the_remote_verbs_refuse_no_remote_no_upstream_detached_and_diverged() {
    // No remote at all.
    let repo = RepoFixture::new();
    let engine = Engine::start(true, repo);
    let response = remote_verb(&engine, "fetch");
    assert_eq!(response.status, 409, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::GitNoRemote);

    // A configured remote but no upstream: fetch is fine, pull and push are typed refusals.
    let bare = bare_remote();
    let remote_path = bare.path().to_string_lossy().to_string();
    git(
        engine.repo.path(),
        &["remote", "add", "origin", &remote_path],
    );
    let fetch = remote_verb_ok(&engine, "fetch", GitRemoteOperationView::Fetch);
    assert!(fetch.up_to_date);
    let response = remote_verb(&engine, "pull");
    assert_eq!(response.status, 409, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::GitNoUpstream);
    let response = remote_verb(&engine, "push");
    assert_eq!(response.status, 409, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::GitNoUpstream);

    // Detached HEAD: pull/push refuse; fetch is still a read of the remote.
    git(engine.repo.path(), &["push", "-q", "-u", "origin", "main"]);
    git(engine.repo.path(), &["checkout", "-q", "--detach"]);
    let response = remote_verb(&engine, "pull");
    assert_eq!(response.status, 409, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::GitDetachedHead);

    // Divergence: both sides moved. Pull is refused before anything merges; push is refused
    // because it would not be a fast-forward (this engine never forces).
    git(engine.repo.path(), &["checkout", "-q", "main"]);
    let clone_dir = tempfile::TempDir::new().expect("clone");
    git(clone_dir.path(), &["clone", "-q", &remote_path, "."]);
    let process = &engine.process;
    let response = api(
        process.port(),
        &process.token(),
        json_request(
            "POST",
            "/v1/workspaces",
            &serde_json::json!({
                "path": AbsolutePath::parse_host(&clone_dir.path().to_string_lossy())
                    .expect("clone path")
                    .as_str(),
                "trust": true,
            }),
        ),
    );
    assert_eq!(response.status, 201, "{}", response.text());
    let clone: WorkspaceResponse = response.json().expect("clone workspace");
    let clone_id = clone.workspace.id.as_str().to_string();
    // The clone commits locally, the original commits and pushes.
    std::fs::write(clone_dir.path().join("b.txt"), "b\n").expect("b");
    git(clone_dir.path(), &["add", "--", "b.txt"]);
    git(clone_dir.path(), &["commit", "-qm", "b work"]);
    engine.repo.write("a.txt", "a\n");
    git(engine.repo.path(), &["add", "--", "a.txt"]);
    git(engine.repo.path(), &["commit", "-qm", "a work"]);
    remote_verb_ok(&engine, "push", GitRemoteOperationView::Push);
    // The clone fetches (so the tracking ref is current), then pull is a typed divergence.
    let accepted = submit_remote(
        &engine,
        "fetch",
        serde_json::json!({ "workspace": clone_id }),
    );
    let row = wait_job(
        &engine,
        &accepted.job.id,
        std::time::Duration::from_secs(60),
    );
    assert_eq!(row.phase, "succeeded", "{row:?}");
    let response = api(
        process.port(),
        &process.token(),
        json_request(
            "POST",
            "/v1/git/pull",
            &serde_json::json!({ "workspace": clone_id }),
        ),
    );
    assert_eq!(response.status, 409, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::GitDiverged);
    let response = api(
        process.port(),
        &process.token(),
        json_request(
            "POST",
            "/v1/git/push",
            &serde_json::json!({ "workspace": clone_id }),
        ),
    );
    assert_eq!(response.status, 409, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::GitDiverged);
    // The clone's local commit and work tree are untouched by both refusals.
    assert!(clone_dir.path().join("b.txt").exists());
    assert_eq!(
        std::fs::read_to_string(clone_dir.path().join("b.txt")).expect("b.txt"),
        "b\n"
    );

    // An unknown remote name is a typed 400.
    let response = engine.post(
        "/v1/git/fetch",
        &serde_json::json!({ "workspace": engine.workspace, "remote": "upstream" }),
    );
    assert_eq!(response.status, 400, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::GitInvalidRemote);
}

#[test]
fn a_remote_authentication_failure_is_typed_and_prompt_free() {
    // A loopback HTTP server that answers 401 to every request: git cannot authenticate, and the
    // job's argv-only call disables the terminal prompt, so the settled job carries the typed
    // `git_auth_failed` refusal instead of blocking on a credential dialog.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                break;
            };
            let mut buffer = [0_u8; 4096];
            let _ = stream.read(&mut buffer);
            let response = "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"private\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(response.as_bytes());
        }
    });
    let repo = RepoFixture::new();
    git(
        repo.path(),
        &[
            "remote",
            "add",
            "origin",
            &format!("http://127.0.0.1:{port}/private.git"),
        ],
    );
    let engine = Engine::start(true, repo);
    let refusal = remote_verb_refused(
        &engine,
        "fetch",
        serde_json::json!({ "workspace": engine.workspace }),
        ErrorCode::GitAuthFailed,
    );
    // git's own line is kept; no credential value is echoed.
    assert!(refusal.exit_code.is_some());
    assert!(!refusal.message.contains("token="));
    assert!(!refusal.message.contains("password="));

    // The failed job can be retried: a new durable job runs the same argv with the same env.
    let accepted = submit_remote(
        &engine,
        "fetch",
        serde_json::json!({ "workspace": engine.workspace }),
    );
    let failed = wait_job(
        &engine,
        &accepted.job.id,
        std::time::Duration::from_secs(60),
    );
    assert_eq!(failed.phase, "failed");
    let retry = engine.post(
        &format!("/v1/jobs/{}/retry", accepted.job.id),
        &serde_json::json!({}),
    );
    assert_eq!(retry.status, 200, "{}", retry.text());
    let retried: codedon_api::JobRetryResponse = retry.json().expect("retry response");
    let row = wait_job(&engine, &retried.job, std::time::Duration::from_secs(60));
    assert_eq!(row.phase, "failed", "{row:?}");
    assert_eq!(row.retried_from.as_deref(), Some(accepted.job.id.as_str()));
    assert!(
        row.env_names
            .iter()
            .any(|name| name == "GIT_TERMINAL_PROMPT"),
        "the retried job keeps the prompt-free environment: {:?}",
        row.env_names
    );
    let result = remote_result(&engine, &retried.job);
    assert_eq!(
        result
            .refusal
            .expect("the retried job fails the same way")
            .code,
        ErrorCode::GitAuthFailed
    );
}

#[test]
fn a_durable_remote_job_can_be_cancelled_and_never_claims_success() {
    // A loopback listener that accepts the connection and never answers: the fetch stays running
    // until the job is cancelled (the kill reaches the git child tree, not just the leader).
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming() {
            if stream.is_ok() {
                held.push(stream.ok());
            }
        }
    });
    let repo = RepoFixture::new();
    git(
        repo.path(),
        &[
            "remote",
            "add",
            "origin",
            &format!("http://127.0.0.1:{port}/slow.git"),
        ],
    );
    let engine = Engine::start(true, repo);
    let accepted = submit_remote(
        &engine,
        "fetch",
        serde_json::json!({ "workspace": engine.workspace }),
    );
    wait_job_running(&engine, &accepted.job.id);
    let cancel = engine.post(
        &format!("/v1/jobs/{}/cancel", accepted.job.id),
        &serde_json::json!({}),
    );
    assert!(
        cancel.status == 200 || cancel.status == 202,
        "{}",
        cancel.text()
    );
    let row = wait_job(
        &engine,
        &accepted.job.id,
        std::time::Duration::from_secs(30),
    );
    assert_eq!(row.phase, "cancelled", "{row:?}");
    assert!(row.cancel_requested);
    let result = remote_result(&engine, &accepted.job.id);
    assert!(result.outcome.is_none(), "a cancelled job has no outcome");
    assert!(
        result.refusal.is_none(),
        "a cancelled job is not a typed remote refusal"
    );
}

#[test]
fn remote_verbs_require_trust_while_history_reads_do_not() {
    let repo = RepoFixture::new();
    let engine = Engine::start(false, repo);
    // History reads are plain reads.
    let history = history_for(&engine, "", 10);
    assert!(!history.commits.is_empty());
    let blame = blame_for(&engine, "README.md");
    assert_eq!(blame.lines.len(), 80);
    // A network verb mutates refs, so it needs the workspace's trust — before any job is created.
    let response = remote_verb(&engine, "fetch");
    assert_eq!(response.status, 409, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::WorkspaceNotTrusted);
    let jobs = engine.get("/v1/jobs?kind=git&status=all");
    let listed: codedon_api::JobListResponse = jobs.json().expect("job list");
    assert!(
        listed.jobs.is_empty(),
        "a refused request must not create a job"
    );
}

// ── branch management through the routes (gap phase remote jobs & branches) ──────────────────

#[test]
fn branches_can_be_created_renamed_upstreamed_and_deleted_through_the_routes() {
    let bare = bare_remote();
    let remote_path = bare.path().to_string_lossy().to_string();
    let repo = RepoFixture::new();
    git(repo.path(), &["remote", "add", "origin", &remote_path]);
    git(repo.path(), &["push", "-q", "-u", "origin", "main"]);
    let engine = Engine::start(true, repo);

    // Create: the row appears, and the route says which branch is checked out.
    let created = engine.post(
        "/v1/git/branches",
        &serde_json::json!({
            "workspace": engine.workspace,
            "name": "feature/remote-jobs",
            "start_point": "main",
        }),
    );
    assert_eq!(created.status, 200, "{}", created.text());
    let created: codedon_api::GitBranchCreateResponse = created.json().expect("create response");
    assert_eq!(created.branch, "feature/remote-jobs");
    assert_eq!(created.current.as_deref(), Some("main"));
    let list = branches_for(&engine);
    assert!(
        list.locals
            .iter()
            .any(|row| row.name == "feature/remote-jobs")
    );

    // Rename.
    let renamed = engine.post(
        "/v1/git/branches/rename",
        &serde_json::json!({
            "workspace": engine.workspace,
            "from": "feature/remote-jobs",
            "to": "feature/renamed",
        }),
    );
    assert_eq!(renamed.status, 200, "{}", renamed.text());
    let renamed: codedon_api::GitBranchRenameResponse = renamed.json().expect("rename response");
    assert_eq!(renamed.to, "feature/renamed");

    // Upstream set/unset: the ref must exist and the response names it.
    let upstream = engine.post(
        "/v1/git/branches/upstream",
        &serde_json::json!({
            "workspace": engine.workspace,
            "branch": "feature/renamed",
            "upstream": "origin/main",
        }),
    );
    assert_eq!(upstream.status, 200, "{}", upstream.text());
    let upstream: codedon_api::GitBranchUpstreamResponse =
        upstream.json().expect("upstream response");
    assert_eq!(upstream.upstream.as_deref(), Some("origin/main"));
    let listed = branches_for(&engine);
    assert!(
        listed
            .locals
            .iter()
            .any(|row| row.name == "feature/renamed"
                && row.upstream.as_deref() == Some("origin/main"))
    );
    let unset = engine.post(
        "/v1/git/branches/upstream",
        &serde_json::json!({ "workspace": engine.workspace, "branch": "feature/renamed" }),
    );
    assert_eq!(unset.status, 200, "{}", unset.text());
    let unset: codedon_api::GitBranchUpstreamResponse = unset.json().expect("unset response");
    assert!(unset.upstream.is_none());

    // Typed refusals: a missing remote-tracking upstream, an invalid name, the protected current
    // branch, and an existing destination.
    let bad_upstream = engine.post(
        "/v1/git/branches/upstream",
        &serde_json::json!({
            "workspace": engine.workspace,
            "branch": "feature/renamed",
            "upstream": "origin/missing",
        }),
    );
    assert_eq!(bad_upstream.status, 409, "{}", bad_upstream.text());
    assert_eq!(error_code(&bad_upstream), ErrorCode::GitNoUpstream);
    let bad_name = engine.post(
        "/v1/git/branches",
        &serde_json::json!({ "workspace": engine.workspace, "name": "bad branch" }),
    );
    assert_eq!(bad_name.status, 400, "{}", bad_name.text());
    assert_eq!(error_code(&bad_name), ErrorCode::GitInvalidBranch);
    let current = engine.post(
        "/v1/git/branches/delete",
        &serde_json::json!({ "workspace": engine.workspace, "name": "main" }),
    );
    assert_eq!(current.status, 409, "{}", current.text());
    assert_eq!(error_code(&current), ErrorCode::GitBranchCheckedOut);
    let existing = engine.post(
        "/v1/git/branches/rename",
        &serde_json::json!({
            "workspace": engine.workspace,
            "from": "feature/renamed",
            "to": "main",
        }),
    );
    assert_eq!(existing.status, 409, "{}", existing.text());
    assert_eq!(error_code(&existing), ErrorCode::GitBranchExists);

    // An unmerged branch is refused; a merged one deletes, and a remote-tracking ref deletes
    // locally without touching the remote.
    git(engine.repo.path(), &["checkout", "-q", "feature/renamed"]);
    engine.repo.write("unmerged.txt", "unmerged\n");
    git(engine.repo.path(), &["add", "--", "unmerged.txt"]);
    git(engine.repo.path(), &["commit", "-qm", "unmerged work"]);
    git(engine.repo.path(), &["checkout", "-q", "main"]);
    let unmerged = engine.post(
        "/v1/git/branches/delete",
        &serde_json::json!({ "workspace": engine.workspace, "name": "feature/renamed" }),
    );
    assert_eq!(unmerged.status, 409, "{}", unmerged.text());
    assert_eq!(error_code(&unmerged), ErrorCode::GitBranchNotMerged);
    let missing = engine.post(
        "/v1/git/branches/delete",
        &serde_json::json!({ "workspace": engine.workspace, "name": "no-such-branch" }),
    );
    assert_eq!(missing.status, 404, "{}", missing.text());
    assert_eq!(error_code(&missing), ErrorCode::GitBranchNotFound);
    let merged = engine.post(
        "/v1/git/branches",
        &serde_json::json!({ "workspace": engine.workspace, "name": "merged-delete" }),
    );
    assert_eq!(merged.status, 200, "{}", merged.text());
    let deleted = engine.post(
        "/v1/git/branches/delete",
        &serde_json::json!({ "workspace": engine.workspace, "name": "merged-delete" }),
    );
    assert_eq!(deleted.status, 200, "{}", deleted.text());
    let deleted: codedon_api::GitBranchDeleteResponse = deleted.json().expect("delete response");
    assert_eq!(deleted.name, "merged-delete");
    assert!(!deleted.remote_tracking);
    let deleted = engine.post(
        "/v1/git/branches/delete",
        &serde_json::json!({
            "workspace": engine.workspace,
            "name": "origin/main",
            "remote_tracking": true,
        }),
    );
    assert_eq!(deleted.status, 200, "{}", deleted.text());
    let deleted: codedon_api::GitBranchDeleteResponse = deleted.json().expect("delete response");
    assert!(deleted.remote_tracking);
    let list = branches_for(&engine);
    assert!(!list.remotes.iter().any(|row| row.name == "origin/main"));
    // The remote itself still has main (a remote-tracking delete is local).
    git(bare.path(), &["rev-parse", "--verify", "refs/heads/main"]);

    // Mutations need trust: an untrusted workspace refuses before git runs.
    let untrusted_repo = RepoFixture::new();
    let untrusted = Engine::start(false, untrusted_repo);
    let refused = untrusted.post(
        "/v1/git/branches",
        &serde_json::json!({ "workspace": untrusted.workspace, "name": "nope" }),
    );
    assert_eq!(refused.status, 409, "{}", refused.text());
    assert_eq!(error_code(&refused), ErrorCode::WorkspaceNotTrusted);
}

// ── interrupted honesty: a crash mid-verb is never success ──────────────────────────────────

#[test]
fn a_crash_mid_verb_recovers_the_remote_job_as_interrupted() {
    // A listener that holds the connection: the fetch is still running when the engine is killed.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming() {
            held.push(stream.ok());
        }
    });
    let repo = RepoFixture::new();
    git(
        repo.path(),
        &[
            "remote",
            "add",
            "origin",
            &format!("http://127.0.0.1:{port}/slow.git"),
        ],
    );
    let mut engine = Engine::start(true, repo);
    let accepted = submit_remote(
        &engine,
        "fetch",
        serde_json::json!({ "workspace": engine.workspace }),
    );
    wait_job_running(&engine, &accepted.job.id);
    // Hard-kill the engine (no shutdown route): the job row is left running on disk.
    let data = engine.process.take_data_dir();
    let _ = engine.process.child.kill();
    let _ = engine.process.child.wait();
    // Restart against the same data directory: startup reconciliation marks the row interrupted.
    let mut process = EngineProcess::spawn(data, &[], false);
    let port = process.port();
    let token = process.token();
    let row: JobView = api(
        port,
        &token,
        HttpRequest::get(format!("/v1/jobs/{}", accepted.job.id)),
    )
    .json()
    .expect("recovered row");
    assert_eq!(row.phase, "interrupted", "{row:?}");
    let result: GitRemoteJobResultResponse = api(
        port,
        &token,
        HttpRequest::get(format!("/v1/git/remote-jobs/{}", accepted.job.id)),
    )
    .json()
    .expect("interrupted result");
    assert!(result.settled);
    assert!(
        result.outcome.is_none(),
        "an interrupted job claims no outcome"
    );
    assert!(
        result.refusal.is_none(),
        "an interrupted job is not a typed remote refusal"
    );
    process.shutdown_if_running();
}

// ── tags, worktrees and submodules (gap phase tags/worktrees/submodules) ─────────────────────

#[test]
fn tags_round_trip_through_the_routes() {
    let engine = Engine::start(true, RepoFixture::new());
    let lightweight = engine.post(
        "/v1/git/tags",
        &serde_json::json!({ "workspace": engine.workspace, "name": "v0.1" }),
    );
    assert_eq!(lightweight.status, 200, "{}", lightweight.text());
    let lightweight: GitTagCreateResponse = lightweight.json().expect("lightweight tag");
    assert!(!lightweight.annotated);
    assert_eq!(lightweight.tag.name, "v0.1");
    assert_eq!(lightweight.tag.target.len(), 40);

    let annotated = engine.post(
        "/v1/git/tags",
        &serde_json::json!({
            "workspace": engine.workspace,
            "name": "v0.2",
            "target": "main",
            "message": "release 0.2",
        }),
    );
    assert_eq!(annotated.status, 200, "{}", annotated.text());
    let annotated: GitTagCreateResponse = annotated.json().expect("annotated tag");
    assert!(annotated.annotated);
    assert_eq!(annotated.tag.subject.as_deref(), Some("release 0.2"));

    let listing: GitTagsResponse = engine
        .get_slow(&format!("/v1/git/tags?workspace={}", engine.workspace))
        .json()
        .expect("tag listing");
    let names: Vec<&str> = listing.tags.iter().map(|tag| tag.name.as_str()).collect();
    assert_eq!(names, ["v0.1", "v0.2"]);

    // A real bare remote (local transport, no credential path): the remote listing reveals targets
    // and whether each tag is annotated, never a date.
    let bare = tempfile::TempDir::new().expect("bare remote");
    git(bare.path(), &["init", "-q", "--bare"]);
    let bare_path = bare.path().to_string_lossy().to_string();
    git(engine.repo.path(), &["remote", "add", "origin", &bare_path]);
    git(engine.repo.path(), &["push", "-q", "-u", "origin", "main"]);
    git(engine.repo.path(), &["push", "-q", "--tags", "origin"]);
    let with_remote: GitTagsResponse = engine
        .get_slow(&format!(
            "/v1/git/tags?workspace={}&remote=origin",
            engine.workspace
        ))
        .json()
        .expect("remote tag listing");
    assert_eq!(with_remote.remote.as_deref(), Some("origin"));
    assert_eq!(with_remote.remote_tags.len(), 2);
    assert!(
        with_remote
            .remote_tags
            .iter()
            .find(|tag| tag.name == "v0.2")
            .is_some_and(|tag| tag.annotated)
    );
    assert!(
        with_remote
            .remote_tags
            .iter()
            .find(|tag| tag.name == "v0.1")
            .is_some_and(|tag| !tag.annotated)
    );

    // Typed refusals: an invalid name is 400, a duplicate is 409.
    let invalid = engine.post(
        "/v1/git/tags",
        &serde_json::json!({ "workspace": engine.workspace, "name": "bad name" }),
    );
    assert_eq!(invalid.status, 400, "{}", invalid.text());
    assert_eq!(error_code(&invalid), ErrorCode::GitInvalidTag);
    let duplicate = engine.post(
        "/v1/git/tags",
        &serde_json::json!({ "workspace": engine.workspace, "name": "v0.1" }),
    );
    assert_eq!(duplicate.status, 409, "{}", duplicate.text());
    assert_eq!(error_code(&duplicate), ErrorCode::GitTagExists);

    // Delete is local-only; the remote still has the tag afterwards.
    let deleted = engine.post(
        "/v1/git/tags/delete",
        &serde_json::json!({ "workspace": engine.workspace, "name": "v0.1" }),
    );
    assert_eq!(deleted.status, 200, "{}", deleted.text());
    let result: serde_json::Value = deleted.json().expect("delete response");
    assert_eq!(result["name"], "v0.1");
    let again = engine.post(
        "/v1/git/tags/delete",
        &serde_json::json!({ "workspace": engine.workspace, "name": "v0.1" }),
    );
    assert_eq!(again.status, 404, "{}", again.text());
    assert_eq!(error_code(&again), ErrorCode::GitTagNotFound);
    let still_remote: GitTagsResponse = engine
        .get_slow(&format!(
            "/v1/git/tags?workspace={}&remote=origin",
            engine.workspace
        ))
        .json()
        .expect("remote listing");
    assert_eq!(still_remote.remote_tags.len(), 2);

    // Tag creation needs trust.
    let untrusted = Engine::start(false, RepoFixture::new());
    let refused = untrusted.post(
        "/v1/git/tags",
        &serde_json::json!({ "workspace": untrusted.workspace, "name": "v0.1" }),
    );
    assert_eq!(refused.status, 409, "{}", refused.text());
    assert_eq!(error_code(&refused), ErrorCode::WorkspaceNotTrusted);
}

#[test]
fn worktrees_round_trip_through_the_routes() {
    let engine = Engine::start(true, RepoFixture::new());
    let listing: GitWorktreesResponse = engine
        .get_slow(&format!("/v1/git/worktrees?workspace={}", engine.workspace))
        .json()
        .expect("worktree listing");
    assert!(!listing.root.is_empty());
    assert_eq!(listing.worktrees.len(), 1);
    assert!(listing.worktrees[0].current);
    assert!(listing.worktrees[0].main);
    assert_eq!(listing.worktrees[0].branch.as_deref(), Some("main"));

    let added = engine.post_slow(
        "/v1/git/worktrees",
        &serde_json::json!({
            "workspace": engine.workspace,
            "branch": "feature/wt",
            "create_branch": true,
        }),
    );
    assert_eq!(added.status, 200, "{}", added.text());
    let added: GitWorktreeAddResponse = added.json().expect("added worktree");
    assert_eq!(added.worktree.branch.as_deref(), Some("feature/wt"));
    assert!(!added.worktree.current);
    let normalized = |value: &str| value.replace('\\', "/").to_ascii_lowercase();
    assert!(
        normalized(&added.worktree.path).starts_with(&normalized(&listing.root)),
        "{} is not under {}",
        added.worktree.path,
        listing.root
    );
    assert!(Path::new(&added.worktree.path).is_dir());

    // The same path cannot be added twice (typed 409), and the current worktree cannot be removed.
    let duplicate = engine.post_slow(
        "/v1/git/worktrees",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": "feature-wt",
            "branch": "other",
            "create_branch": true,
        }),
    );
    assert_eq!(duplicate.status, 409, "{}", duplicate.text());
    assert_eq!(error_code(&duplicate), ErrorCode::GitWorktreeExists);
    let current = engine.post_slow(
        "/v1/git/worktrees/remove",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": engine.repo.path().to_string_lossy(),
        }),
    );
    assert_eq!(current.status, 409, "{}", current.text());
    assert_eq!(error_code(&current), ErrorCode::GitWorktreeCurrent);

    // A dirty linked worktree is refused (never forced), then removed once clean.
    std::fs::write(
        Path::new(&added.worktree.path).join("README.md"),
        "dirty in the worktree\n",
    )
    .expect("dirty write");
    let dirty = engine.post_slow(
        "/v1/git/worktrees/remove",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": added.worktree.path,
        }),
    );
    assert_eq!(dirty.status, 409, "{}", dirty.text());
    assert_eq!(error_code(&dirty), ErrorCode::GitWorktreeDirty);
    git(
        Path::new(&added.worktree.path),
        &["checkout", "--", "README.md"],
    );
    let removed = engine.post_slow(
        "/v1/git/worktrees/remove",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": added.worktree.path,
        }),
    );
    assert_eq!(removed.status, 200, "{}", removed.text());
    let removed: GitWorktreeRemoveResponse = removed.json().expect("removed worktree");
    assert_eq!(removed.path, added.worktree.path);
    assert!(!Path::new(&removed.path).exists());

    // Prune reaps the administrative record of a worktree whose directory was deleted.
    let stale = engine.post_slow(
        "/v1/git/worktrees",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": "stale",
            "branch": "stale",
            "create_branch": true,
        }),
    );
    assert_eq!(stale.status, 200, "{}", stale.text());
    let stale: GitWorktreeAddResponse = stale.json().expect("stale worktree");
    std::fs::remove_dir_all(&stale.worktree.path).expect("remove the stale directory");
    let pruned = engine.post_slow(
        "/v1/git/worktrees/prune",
        &serde_json::json!({ "workspace": engine.workspace }),
    );
    assert_eq!(pruned.status, 200, "{}", pruned.text());
    let pruned: GitWorktreePruneResponse = pruned.json().expect("prune response");
    assert!(!pruned.pruned.is_empty(), "{:?}", pruned.pruned);

    // A path outside the configured root is a typed 400 before git runs.
    let escape = engine.post_slow(
        "/v1/git/worktrees",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": "../outside",
            "branch": "escape",
            "create_branch": true,
        }),
    );
    assert_eq!(escape.status, 400, "{}", escape.text());
    assert_eq!(error_code(&escape), ErrorCode::InvalidRequest);
}

#[test]
fn submodules_report_unavailable_and_manage_a_real_submodule() {
    let engine = Engine::start(true, RepoFixture::new());
    let empty: GitSubmodulesResponse = engine
        .get_slow(&format!(
            "/v1/git/submodules?workspace={}",
            engine.workspace
        ))
        .json()
        .expect("empty submodule listing");
    assert!(!empty.available);
    assert!(empty.submodules.is_empty());
    let unavailable = engine.post_slow(
        "/v1/git/submodules/init",
        &serde_json::json!({ "workspace": engine.workspace }),
    );
    assert_eq!(unavailable.status, 409, "{}", unavailable.text());
    assert_eq!(error_code(&unavailable), ErrorCode::GitSubmoduleUnavailable);

    // A real submodule over the local file transport (the same pinned git), then its URL/pin state.
    let inner = RepoFixture::new();
    let url = inner.path().to_string_lossy().replace('\\', "/");
    git(
        engine.repo.path(),
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            &url,
            "vendor/thing",
        ],
    );
    git(engine.repo.path(), &["commit", "-qm", "add the submodule"]);
    let listing: GitSubmodulesResponse = engine
        .get_slow(&format!(
            "/v1/git/submodules?workspace={}",
            engine.workspace
        ))
        .json()
        .expect("submodule listing");
    assert!(listing.available);
    assert_eq!(listing.submodules.len(), 1);
    let row = &listing.submodules[0];
    assert_eq!(row.path, "vendor/thing");
    assert_eq!(row.pin.len(), 40);
    assert_eq!(row.state, GitSubmoduleStateView::Initialized);
    assert!(!row.dirty);
    assert!(row.url.is_some());

    // A dirty submodule is reported as modified, not hidden.
    std::fs::write(
        engine.repo.path().join("vendor/thing/README.md"),
        "changed inside the submodule\n",
    )
    .expect("dirty submodule write");
    let dirty: GitSubmodulesResponse = engine
        .get_slow(&format!(
            "/v1/git/submodules?workspace={}",
            engine.workspace
        ))
        .json()
        .expect("dirty submodule listing");
    assert_eq!(dirty.submodules[0].state, GitSubmoduleStateView::Modified);
    assert!(dirty.submodules[0].dirty);
    git(
        &engine.repo.path().join("vendor/thing"),
        &["checkout", "--", "README.md"],
    );

    // An unknown declared path is a typed 404.
    let unknown = engine.post_slow(
        "/v1/git/submodules/init",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": "vendor/absent",
        }),
    );
    assert_eq!(unknown.status, 404, "{}", unknown.text());
    assert_eq!(error_code(&unknown), ErrorCode::GitSubmoduleNotFound);

    // Schema revision 45: each action is a durable B3 job. The route answers 202 with the job,
    // the exact argv is the stored one, and the job settles from git's own run.
    let init = engine.post_slow(
        "/v1/git/submodules/init",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": "vendor/thing",
        }),
    );
    assert_eq!(init.status, 202, "{}", init.text());
    let init: GitSubmoduleJobResponse = init.json().expect("init job response");
    assert_eq!(init.action, codedon_api::GitSubmoduleActionView::Init);
    assert_eq!(init.path.as_deref(), Some("vendor/thing"));
    assert_eq!(init.job.kind, "git");
    assert_eq!(
        init.job.argv,
        vec!["git", "submodule", "init", "--", "vendor/thing"]
    );
    let init_row = wait_job(&engine, &init.job.id, std::time::Duration::from_secs(60));
    assert_eq!(init_row.phase, "succeeded", "{init_row:?}");

    // deinit + update: the update job restores the pin, and its argv is the safe checkout form
    // (`--init --checkout`, never `--force`/`--remote`).
    git(
        engine.repo.path(),
        &["submodule", "deinit", "-f", "--", "vendor/thing"],
    );
    let deinitialized: GitSubmodulesResponse = engine
        .get_slow(&format!(
            "/v1/git/submodules?workspace={}",
            engine.workspace
        ))
        .json()
        .expect("deinitialized listing");
    assert_eq!(
        deinitialized.submodules[0].state,
        GitSubmoduleStateView::Uninitialized
    );
    let updated = engine.post_slow(
        "/v1/git/submodules/update",
        &serde_json::json!({ "workspace": engine.workspace }),
    );
    assert_eq!(updated.status, 202, "{}", updated.text());
    let updated: GitSubmoduleJobResponse = updated.json().expect("update job response");
    assert_eq!(updated.action, codedon_api::GitSubmoduleActionView::Update);
    assert_eq!(
        updated.job.argv,
        vec!["git", "submodule", "update", "--init", "--checkout"]
    );
    assert!(updated.job.argv.iter().all(|arg| arg != "--force"));
    let updated_row = wait_job(&engine, &updated.job.id, std::time::Duration::from_secs(60));
    assert_eq!(updated_row.phase, "succeeded", "{updated_row:?}");
    let restored: GitSubmodulesResponse = engine
        .get_slow(&format!(
            "/v1/git/submodules?workspace={}",
            engine.workspace
        ))
        .json()
        .expect("restored listing");
    assert_eq!(
        restored.submodules[0].state,
        GitSubmoduleStateView::Initialized
    );

    let synced = engine.post_slow(
        "/v1/git/submodules/sync",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": "vendor/thing",
        }),
    );
    assert_eq!(synced.status, 202, "{}", synced.text());
    let synced: GitSubmoduleJobResponse = synced.json().expect("sync job response");
    assert_eq!(synced.action, codedon_api::GitSubmoduleActionView::Sync);
    assert_eq!(
        synced.job.argv,
        vec!["git", "submodule", "sync", "--", "vendor/thing"]
    );
    let synced_row = wait_job(&engine, &synced.job.id, std::time::Duration::from_secs(60));
    assert_eq!(synced_row.phase, "succeeded", "{synced_row:?}");
}

/// A cancelled submodule job is cancelled, never a fake success, and the repository listing is
/// what the repository really contains afterwards (schema revision 45).
#[test]
fn a_submodule_job_is_cancellable_and_the_listing_stays_honest() {
    // A listener that accepts the connection and holds it: `git submodule update` blocks in fetch.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming() {
            held.push(stream.ok());
        }
    });
    let engine = Engine::start(true, RepoFixture::new());
    let inner = RepoFixture::new();
    let url = inner.path().to_string_lossy().replace('\\', "/");
    git(
        engine.repo.path(),
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            &url,
            "vendor/slow",
        ],
    );
    git(engine.repo.path(), &["commit", "-qm", "add the submodule"]);
    git(
        engine.repo.path(),
        &["submodule", "deinit", "-f", "--", "vendor/slow"],
    );
    // Point the submodule's URL at the held endpoint; the update has to fetch it.
    git(
        engine.repo.path(),
        &[
            "config",
            "-f",
            ".gitmodules",
            "submodule.vendor/slow.url",
            &format!("http://127.0.0.1:{port}/slow.git"),
        ],
    );
    git(engine.repo.path(), &["add", "--", ".gitmodules"]);
    git(
        engine.repo.path(),
        &["commit", "-qm", "point the submodule at the slow remote"],
    );

    let accepted = engine.post_slow(
        "/v1/git/submodules/update",
        &serde_json::json!({ "workspace": engine.workspace }),
    );
    assert_eq!(accepted.status, 202, "{}", accepted.text());
    let accepted: GitSubmoduleJobResponse = accepted.json().expect("update job response");
    let running = wait_job_running(&engine, &accepted.job.id);
    assert_eq!(running.phase, "running", "{running:?}");
    let cancelled = engine.post_slow(
        &format!("/v1/jobs/{}/cancel", accepted.job.id),
        &serde_json::json!({}),
    );
    assert_eq!(cancelled.status, 202, "{}", cancelled.text());
    let settled = wait_job(
        &engine,
        &accepted.job.id,
        std::time::Duration::from_secs(60),
    );
    assert_eq!(settled.phase, "cancelled", "{settled:?}");
    assert!(
        settled.exit_code.is_some() || settled.error.is_some(),
        "a cancelled job reports why: {settled:?}"
    );
    // The repository truth is the listing. A cancelled update is not transactional: git may have
    // initialized the submodule before the fetch blocked, and the documented limitation says a
    // cancelled update can leave a partly changed work tree. The requirement is that the cancel
    // never claims success and that the listing reports the real state, whichever it is.
    let listing: GitSubmodulesResponse = engine
        .get_slow(&format!(
            "/v1/git/submodules?workspace={}",
            engine.workspace
        ))
        .json()
        .expect("submodule listing");
    assert!(listing.available);
    assert!(
        matches!(
            listing.submodules[0].state,
            GitSubmoduleStateView::Uninitialized
                | GitSubmoduleStateView::Initialized
                | GitSubmoduleStateView::Modified
        ),
        "the listing must report one of the real states"
    );
    // The job's log is exposed through the existing job routes (the progress surface).
    let log = engine.get_slow(&format!("/v1/jobs/{}/log", accepted.job.id));
    assert_eq!(log.status, 200, "{}", log.text());
}

// ── merge-conflict editor (gap phase merge-conflict editor, schema revision 33) ────────────────

/// Run git without asserting success (a conflict is an expected non-zero exit).
fn git_allow_fail(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("git runs")
}

/// A repository whose `main` and `feature` branches conflict on `src/lib.rs`.
fn merge_conflict_repo() -> RepoFixture {
    let repo = RepoFixture::new();
    repo.write("src/lib.rs", "pub fn ours() {}\n");
    git(repo.path(), &["commit", "-qam", "ours"]);
    git(repo.path(), &["checkout", "-q", "-b", "feature", "HEAD~1"]);
    repo.write("src/lib.rs", "pub fn theirs() {}\n");
    git(repo.path(), &["commit", "-qam", "theirs"]);
    git(repo.path(), &["checkout", "-q", "main"]);
    let merge = git_allow_fail(repo.path(), &["merge", "-q", "feature"]);
    assert!(!merge.status.success(), "the merge must conflict");
    repo
}

/// Run git with stdin and return its trimmed stdout (asserting success).
fn git_text_with_input(dir: &Path, args: &[&str], input: &[u8]) -> String {
    use std::io::Write;
    let mut child = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("git runs");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(input)
        .expect("write stdin");
    let output = child.wait_with_output().expect("git waits");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// Run git with stdin, asserting success.
fn git_with_input(dir: &Path, args: &[&str], input: &[u8]) {
    let _ = git_text_with_input(dir, args, input);
}

/// Stage a symbolic link at `name` (the blob is the target; no link is created on disk).
fn add_symlink(dir: &Path, name: &str, target: &str) {
    let oid = git_text_with_input(dir, &["hash-object", "-w", "--stdin"], target.as_bytes());
    let spec = format!("120000,{oid},{name}");
    git(dir, &["update-index", "--add", "--cacheinfo", &spec]);
}

/// A real symbolic-link merge conflict built with index plumbing.
fn symlink_conflict_repo() -> RepoFixture {
    let repo = RepoFixture::new();
    let root = repo.path();
    add_symlink(root, "link", "target-base");
    git(root, &["commit", "-qm", "base link"]);
    git(root, &["checkout", "-q", "-b", "symfeature"]);
    add_symlink(root, "link", "target-theirs");
    git(root, &["commit", "-qm", "theirs link"]);
    git(root, &["checkout", "-q", "main"]);
    add_symlink(root, "link", "target-ours");
    git(root, &["commit", "-qm", "ours link"]);
    let merge = git_allow_fail(root, &["merge", "-q", "symfeature"]);
    assert!(!merge.status.success(), "the symlink merge must conflict");
    repo
}

/// A text conflict on `notes.txt` with a custom `.gitattributes` marker size.
fn custom_marker_conflict_repo() -> RepoFixture {
    let repo = RepoFixture::new();
    let root = repo.path();
    repo.write(".gitattributes", "notes.txt conflict-marker-size=8\n");
    repo.write("notes.txt", "line 1\nline 2\n");
    git(root, &["add", "--", ".gitattributes", "notes.txt"]);
    git(root, &["commit", "-qm", "attribute base"]);
    git(root, &["checkout", "-q", "-b", "attrfeature"]);
    repo.write("notes.txt", "line 1\ntheirs\n");
    git(root, &["commit", "-qam", "attribute theirs"]);
    git(root, &["checkout", "-q", "main"]);
    repo.write("notes.txt", "line 1\nours\n");
    git(root, &["commit", "-qam", "attribute ours"]);
    let merge = git_allow_fail(root, &["merge", "-q", "attrfeature"]);
    assert!(
        !merge.status.success(),
        "the marker-size merge must conflict"
    );
    repo
}

/// A real `git am -3` conflict on `src/lib.rs`.
fn am_conflict_repo() -> RepoFixture {
    let repo = RepoFixture::new();
    let root = repo.path();
    repo.write("src/lib.rs", "pub fn patched() {}\n");
    git(root, &["commit", "-qam", "patch side"]);
    let patch = git_allow_fail(root, &["format-patch", "-1", "--stdout"]);
    assert!(patch.status.success(), "format-patch");
    let patch_file = tempfile::NamedTempFile::new().expect("patch file");
    std::fs::write(patch_file.path(), &patch.stdout).expect("write patch");
    let patch_path = patch_file.path().to_string_lossy().to_string();
    git(root, &["reset", "-q", "--hard", "HEAD~1"]);
    repo.write("src/lib.rs", "pub fn mainline() {}\n");
    git(root, &["commit", "-qam", "main side"]);
    let am = git_allow_fail(root, &["am", "-3", &patch_path]);
    assert!(!am.status.success(), "the am must stop on a conflict");
    repo
}

/// An add/delete and both-deleted conflict state built with the index plumbing (a real index).
fn add_delete_conflict_repo() -> RepoFixture {
    let repo = RepoFixture::new();
    let root = repo.path();
    let ours = git_text_with_input(root, &["hash-object", "-w", "--stdin"], b"ours\n");
    let theirs = git_text_with_input(root, &["hash-object", "-w", "--stdin"], b"theirs\n");
    git_with_input(
        root,
        &["update-index", "--add", "--index-info"],
        format!("100644 {ours} 2\tau.txt\n").as_bytes(),
    );
    git_with_input(
        root,
        &["update-index", "--add", "--index-info"],
        format!("100644 {theirs} 3\tua.txt\n").as_bytes(),
    );
    let base = git_text_with_input(root, &["hash-object", "-w", "--stdin"], b"base\n");
    git_with_input(
        root,
        &["update-index", "--add", "--index-info"],
        format!("100644 {base} 1\tdd.txt\n").as_bytes(),
    );
    repo
}

/// A repository whose `blob.bin` conflict is binary (the resolve data route refuses it).
fn binary_conflict_repo() -> RepoFixture {
    let repo = RepoFixture::new();
    std::fs::write(repo.path().join("blob.bin"), [0_u8, 1, 2, 0]).expect("base binary");
    git(repo.path(), &["add", "--", "blob.bin"]);
    git(repo.path(), &["commit", "-qm", "binary base"]);
    git(
        repo.path(),
        &["checkout", "-q", "-b", "binfeature", "HEAD~1"],
    );
    std::fs::write(repo.path().join("blob.bin"), [0_u8, 1, 2, 7]).expect("theirs");
    git(repo.path(), &["add", "--", "blob.bin"]);
    git(repo.path(), &["commit", "-qm", "binary theirs"]);
    git(repo.path(), &["checkout", "-q", "main"]);
    std::fs::write(repo.path().join("blob.bin"), [0_u8, 1, 2, 9]).expect("ours");
    git(repo.path(), &["add", "--", "blob.bin"]);
    git(repo.path(), &["commit", "-qm", "binary ours"]);
    let merge = git_allow_fail(repo.path(), &["merge", "-q", "binfeature"]);
    assert!(!merge.status.success(), "the binary merge must conflict");
    repo
}

/// A repository stopped in a rebase conflict on `src/lib.rs`.
fn rebase_conflict_repo() -> RepoFixture {
    let repo = RepoFixture::new();
    repo.write("src/lib.rs", "pub fn side() {}\n");
    git(repo.path(), &["commit", "-qam", "side"]);
    git(repo.path(), &["checkout", "-q", "-b", "working", "HEAD~1"]);
    repo.write("src/lib.rs", "pub fn work() {}\n");
    git(repo.path(), &["commit", "-qam", "work"]);
    let rebase = git_allow_fail(repo.path(), &["rebase", "main"]);
    assert!(!rebase.status.success(), "the rebase must conflict");
    repo
}

fn conflicts_for(engine: &Engine) -> GitConflictsResponse {
    let response = engine.get_slow(&format!("/v1/git/conflicts?workspace={}", engine.workspace));
    assert_eq!(response.status, 200, "{}", response.text());
    response.json().expect("conflicts listing")
}

fn conflict_data_for(engine: &Engine, path: &str) -> HttpResponse {
    engine.get_slow(&format!(
        "/v1/git/conflict?workspace={}&path={path}",
        engine.workspace
    ))
}

#[test]
fn merge_conflicts_are_listed_read_resolved_and_continued_through_the_routes() {
    let engine = Engine::start(true, merge_conflict_repo());
    let listing = conflicts_for(&engine);
    assert_eq!(listing.operation, Some(GitConflictOperationView::Merge));
    assert_eq!(listing.files.len(), 1);
    assert_eq!(listing.files[0].path.as_str(), "src/lib.rs");
    assert_eq!(listing.files[0].code, GitConflictCodeView::BothModified);
    assert_eq!(
        listing.files[0].kind,
        codedon_api::GitConflictKindView::Text
    );
    assert!(listing.files[0].worktree_present);
    assert!(!listing.truncated);

    let response = conflict_data_for(&engine, "src/lib.rs");
    assert_eq!(response.status, 200, "{}", response.text());
    let data: GitConflictDataResponse = response.json().expect("conflict data");
    assert_eq!(data.operation, Some(GitConflictOperationView::Merge));
    let base = data.base.as_ref().expect("base");
    let ours = data.ours.as_ref().expect("ours");
    let theirs = data.theirs.as_ref().expect("theirs");
    assert_eq!(base.text, "pub fn a() {}\n");
    assert_eq!(ours.text, "pub fn ours() {}\n");
    assert_eq!(theirs.text, "pub fn theirs() {}\n");
    assert_eq!((base.stage, ours.stage, theirs.stage), (1, 2, 3));
    let worktree = data.worktree.as_ref().expect("worktree");
    assert!(worktree.has_markers);
    assert_eq!(data.regions.len(), 1);
    assert_eq!(data.regions[0].ours_text, "pub fn ours() {}\n");
    assert_eq!(data.regions[0].theirs_text, "pub fn theirs() {}\n");
    let base_sha = worktree.sha256.as_str().to_string();

    // A resolve without confirm is refused before anything is written.
    let no_confirm = engine.post(
        "/v1/git/conflict/resolve",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": "src/lib.rs",
            "text": "pub fn both() {}\n",
            "base_sha256": base_sha,
        }),
    );
    assert_eq!(no_confirm.status, 400, "{}", no_confirm.text());
    assert_eq!(error_code(&no_confirm), ErrorCode::InvalidRequest);

    // A stale base digest is a typed `git_stale` refusal.
    let stale = engine.post(
        "/v1/git/conflict/resolve",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": "src/lib.rs",
            "text": "pub fn both() {}\n",
            "base_sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "confirm": true,
        }),
    );
    assert_eq!(stale.status, 409, "{}", stale.text());
    assert_eq!(error_code(&stale), ErrorCode::GitStale);

    // The resolution is written through the conditional file write, then staged.
    let resolved = engine.post_slow(
        "/v1/git/conflict/resolve",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": "src/lib.rs",
            "text": "pub fn both() {}\n",
            "base_sha256": base_sha,
            "confirm": true,
        }),
    );
    assert_eq!(resolved.status, 200, "{}", resolved.text());
    let resolved: GitConflictResolveResponse = resolved.json().expect("resolve response");
    assert!(resolved.staged);
    assert_eq!(resolved.remaining, 0);
    assert_eq!(resolved.path.as_str(), "src/lib.rs");
    assert_eq!(engine.repo.read("src/lib.rs"), "pub fn both() {}\n");

    // The merge is still in progress (no conflicts left), so continue finishes it.
    let after = conflicts_for(&engine);
    assert!(after.files.is_empty());
    assert_eq!(after.operation, Some(GitConflictOperationView::Merge));
    let continued = engine.post_slow(
        "/v1/git/conflicts/continue",
        &serde_json::json!({ "workspace": engine.workspace }),
    );
    assert_eq!(continued.status, 200, "{}", continued.text());
    let continued: GitConflictContinueResponse = continued.json().expect("continue response");
    assert_eq!(continued.operation, GitConflictOperationView::Merge);
    assert_eq!(continued.next_operation, None);
    assert_eq!(continued.remaining, 0);
    let status = engine.status();
    assert!(status.clean);
    assert_eq!(status.files.len(), 0);

    // Continuing when no operation is in progress is a typed refusal.
    let nothing = engine.post(
        "/v1/git/conflicts/continue",
        &serde_json::json!({ "workspace": engine.workspace }),
    );
    assert_eq!(nothing.status, 409, "{}", nothing.text());
    assert_eq!(error_code(&nothing), ErrorCode::GitNoOperation);
}

#[test]
fn conflict_abort_matches_the_operation_requires_trust_and_refuses_early_continue() {
    let engine = Engine::start(true, merge_conflict_repo());
    // A continue with unresolved files is refused before git runs.
    let unresolved = engine.post(
        "/v1/git/conflicts/continue",
        &serde_json::json!({ "workspace": engine.workspace }),
    );
    assert_eq!(unresolved.status, 409, "{}", unresolved.text());
    assert_eq!(error_code(&unresolved), ErrorCode::GitConflictUnresolved);
    // The request names the wrong operation.
    let mismatch = engine.post(
        "/v1/git/conflicts/abort",
        &serde_json::json!({ "workspace": engine.workspace, "operation": "rebase" }),
    );
    assert_eq!(mismatch.status, 409, "{}", mismatch.text());
    assert_eq!(error_code(&mismatch), ErrorCode::GitOperationMismatch);
    // The matching abort clears the state.
    let aborted = engine.post(
        "/v1/git/conflicts/abort",
        &serde_json::json!({ "workspace": engine.workspace, "operation": "merge" }),
    );
    assert_eq!(aborted.status, 200, "{}", aborted.text());
    let aborted: GitConflictAbortResponse = aborted.json().expect("abort response");
    assert_eq!(aborted.operation, GitConflictOperationView::Merge);
    assert!(aborted.aborted);
    let again = engine.post(
        "/v1/git/conflicts/abort",
        &serde_json::json!({ "workspace": engine.workspace, "operation": "merge" }),
    );
    assert_eq!(again.status, 409, "{}", again.text());
    assert_eq!(error_code(&again), ErrorCode::GitNoOperation);

    // A rebase conflict's abort is the rebase abort, and the operation is named rebase.
    let rebase = Engine::start(true, rebase_conflict_repo());
    let listing = conflicts_for(&rebase);
    assert_eq!(listing.operation, Some(GitConflictOperationView::Rebase));
    let mismatch = rebase.post(
        "/v1/git/conflicts/abort",
        &serde_json::json!({ "workspace": rebase.workspace, "operation": "merge" }),
    );
    assert_eq!(error_code(&mismatch), ErrorCode::GitOperationMismatch);
    let aborted = rebase.post(
        "/v1/git/conflicts/abort",
        &serde_json::json!({ "workspace": rebase.workspace, "operation": "rebase" }),
    );
    assert_eq!(aborted.status, 200, "{}", aborted.text());
    assert_eq!(
        conflicts_for(&rebase).operation,
        None,
        "the rebase state is gone after abort"
    );

    // Resolve is a mutation: an untrusted workspace is refused.
    let untrusted = Engine::start(false, merge_conflict_repo());
    let refused = untrusted.post(
        "/v1/git/conflict/resolve",
        &serde_json::json!({
            "workspace": untrusted.workspace,
            "path": "src/lib.rs",
            "text": "pub fn both() {}\n",
            "base_sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "confirm": true,
        }),
    );
    assert_eq!(refused.status, 409, "{}", refused.text());
    assert_eq!(error_code(&refused), ErrorCode::WorkspaceNotTrusted);
}

#[test]
fn conflict_data_reports_binary_and_malformed_markers_with_typed_refusals() {
    // A binary conflict is data now: the side/copy are reported by size and digest with
    // `binary: true` and no decoded text (the whole-side action route resolves it).
    let engine = Engine::start(true, binary_conflict_repo());
    let binary = conflict_data_for(&engine, "blob.bin");
    assert_eq!(binary.status, 200, "{}", binary.text());
    let binary: GitConflictDataResponse = binary.json().expect("binary data");
    let ours = binary.ours.as_ref().expect("ours");
    assert!(ours.binary && !ours.readable && ours.text.is_empty());
    assert!(
        binary
            .worktree
            .as_ref()
            .is_some_and(|copy| copy.binary && !copy.readable)
    );
    assert!(binary.regions.is_empty());
    assert!(
        binary
            .note
            .as_deref()
            .is_some_and(|note| note.contains("binary"))
    );

    // Malformed (nested) markers are a typed 422, never a guessed region list.
    let engine = Engine::start(true, merge_conflict_repo());
    engine.repo.write(
        "src/lib.rs",
        "<<<<<<< a\none\n<<<<<<< b\ntwo\n=======\nthree\n>>>>>>> b\n=======\nfour\n>>>>>>> a\n",
    );
    let malformed = conflict_data_for(&engine, "src/lib.rs");
    assert_eq!(malformed.status, 422, "{}", malformed.text());
    assert_eq!(error_code(&malformed), ErrorCode::GitConflictMarkers);

    // A path with no unmerged stages is a typed 409.
    let not_conflicted = conflict_data_for(&engine, "README.md");
    assert_eq!(not_conflicted.status, 409, "{}", not_conflicted.text());
    assert_eq!(error_code(&not_conflicted), ErrorCode::GitNotConflicted);

    // A conflicted path that the client names with an escaping path is refused at the boundary.
    let escaped = engine.get_slow(&format!(
        "/v1/git/conflict?workspace={}&path=..%2Foutside",
        engine.workspace
    ));
    assert!(
        escaped.status == 400 || escaped.status == 422,
        "{}",
        escaped.text()
    );
}

#[test]
fn conflict_action_keeps_a_whole_side_or_deletes_a_path_through_the_route() {
    // Binary: keeping a side is a typed confirmation + git checkout --ours|--theirs + stage.
    let engine = Engine::start(true, binary_conflict_repo());
    let no_confirm = engine.post(
        "/v1/git/conflict/action",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": "blob.bin",
            "action": "keep_theirs",
        }),
    );
    assert_eq!(no_confirm.status, 400, "{}", no_confirm.text());
    assert_eq!(error_code(&no_confirm), ErrorCode::InvalidRequest);
    let kept = engine.post(
        "/v1/git/conflict/action",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": "blob.bin",
            "action": "keep_theirs",
            "confirm": true,
        }),
    );
    assert_eq!(kept.status, 200, "{}", kept.text());
    let kept: GitConflictActionResponse = kept.json().expect("action response");
    assert_eq!(kept.action, GitConflictActionView::KeepTheirs);
    assert!(kept.staged && !kept.deleted);
    assert_eq!(kept.remaining, 0);
    assert_eq!(
        std::fs::read(engine.repo.path().join("blob.bin")).expect("bytes"),
        [0, 1, 2, 7]
    );

    // Delete/modify: keeping their side restores their content; delete removes the path.
    let engine = Engine::start(true, merge_conflict_repo());
    let data: GitConflictDataResponse = conflict_data_for(&engine, "src/lib.rs")
        .json()
        .expect("data");
    assert!(data.ours.is_some() && data.theirs.is_some());
    let deleted = engine.post(
        "/v1/git/conflict/action",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": "src/lib.rs",
            "action": "delete",
            "confirm": true,
        }),
    );
    assert_eq!(deleted.status, 200, "{}", deleted.text());
    let deleted: GitConflictActionResponse = deleted.json().expect("delete response");
    assert!(deleted.deleted && deleted.staged);
    assert!(!engine.repo.path().join("src/lib.rs").exists());

    // Add/delete: keeping the present side resolves `AU`/`UA`; the absent side is a typed refusal.
    let engine = Engine::start(true, add_delete_conflict_repo());
    let missing_side = engine.post(
        "/v1/git/conflict/action",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": "au.txt",
            "action": "keep_theirs",
            "confirm": true,
        }),
    );
    assert_eq!(missing_side.status, 422, "{}", missing_side.text());
    assert_eq!(error_code(&missing_side), ErrorCode::GitConflictUnsupported);
    for (path, action) in [("au.txt", "keep_ours"), ("ua.txt", "keep_theirs")] {
        let resolved = engine.post(
            "/v1/git/conflict/action",
            &serde_json::json!({
                "workspace": engine.workspace,
                "path": path,
                "action": action,
                "confirm": true,
            }),
        );
        assert_eq!(resolved.status, 200, "{}", resolved.text());
    }
    let dd = engine.post(
        "/v1/git/conflict/action",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": "dd.txt",
            "action": "delete",
            "confirm": true,
        }),
    );
    assert_eq!(dd.status, 200, "{}", dd.text());
    assert_eq!(conflicts_for(&engine).files.len(), 0);

    // A mutation needs trust.
    let untrusted = Engine::start(false, binary_conflict_repo());
    let refused = untrusted.post(
        "/v1/git/conflict/action",
        &serde_json::json!({
            "workspace": untrusted.workspace,
            "path": "blob.bin",
            "action": "keep_ours",
            "confirm": true,
        }),
    );
    assert_eq!(refused.status, 409, "{}", refused.text());
    assert_eq!(error_code(&refused), ErrorCode::WorkspaceNotTrusted);
}

#[test]
fn symlink_and_custom_marker_conflicts_are_read_and_resolved_through_the_routes() {
    // A symlink conflict is data: the targets are returned without dereferencing the link, and a
    // side can be kept (the index keeps mode 120000).
    let engine = Engine::start(true, symlink_conflict_repo());
    let data: GitConflictDataResponse = conflict_data_for(&engine, "link")
        .json()
        .expect("symlink data");
    assert_eq!(data.kind, codedon_api::GitConflictKindView::Symlink);
    assert_eq!(
        data.ours.as_ref().and_then(|side| side.target.as_deref()),
        Some("target-ours")
    );
    assert_eq!(
        data.theirs.as_ref().and_then(|side| side.target.as_deref()),
        Some("target-theirs")
    );
    assert!(data.worktree.is_none());
    assert!(
        data.note
            .as_deref()
            .is_some_and(|note| note.contains("never dereferenced"))
    );
    let kept = engine.post(
        "/v1/git/conflict/action",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": "link",
            "action": "keep_theirs",
            "confirm": true,
        }),
    );
    assert_eq!(kept.status, 200, "{}", kept.text());
    assert_eq!(conflicts_for(&engine).files.len(), 0);

    // A custom `conflict-marker-size` is detected and its 8-character markers parse.
    let engine = Engine::start(true, custom_marker_conflict_repo());
    let data: GitConflictDataResponse = conflict_data_for(&engine, "notes.txt")
        .json()
        .expect("custom marker data");
    assert_eq!(data.marker_size, 8);
    assert_eq!(data.marker_attribute.as_deref(), Some("8"));
    assert_eq!(data.regions.len(), 1);
    assert_eq!(data.regions[0].theirs_text, "theirs\n");
    let resolution = engine.post(
        "/v1/git/conflict/resolve",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": "notes.txt",
            "text": "line 1\nboth\n",
            "base_sha256": data.worktree.as_ref().expect("worktree").sha256.as_str(),
            "confirm": true,
        }),
    );
    assert_eq!(resolution.status, 200, "{}", resolution.text());
}

#[test]
fn git_am_is_detected_aborted_and_continued_through_the_routes() {
    let engine = Engine::start(true, am_conflict_repo());
    let listing = conflicts_for(&engine);
    assert_eq!(listing.operation, Some(GitConflictOperationView::Am));
    assert_eq!(listing.files.len(), 1);
    // A merge abort request is a typed mismatch; the am abort is accepted.
    let mismatch = engine.post(
        "/v1/git/conflicts/abort",
        &serde_json::json!({ "workspace": engine.workspace, "operation": "merge" }),
    );
    assert_eq!(mismatch.status, 409, "{}", mismatch.text());
    assert_eq!(error_code(&mismatch), ErrorCode::GitOperationMismatch);
    let aborted = engine.post(
        "/v1/git/conflicts/abort",
        &serde_json::json!({ "workspace": engine.workspace, "operation": "am" }),
    );
    assert_eq!(aborted.status, 200, "{}", aborted.text());
    let aborted: GitConflictAbortResponse = aborted.json().expect("abort response");
    assert_eq!(aborted.operation, GitConflictOperationView::Am);
    assert_eq!(conflicts_for(&engine).operation, None);

    // Continue: an unresolved file is refused; resolving it then continuing applies the patch.
    let engine = Engine::start(true, am_conflict_repo());
    let unresolved = engine.post(
        "/v1/git/conflicts/continue",
        &serde_json::json!({ "workspace": engine.workspace }),
    );
    assert_eq!(unresolved.status, 409, "{}", unresolved.text());
    assert_eq!(error_code(&unresolved), ErrorCode::GitConflictUnresolved);
    let data: GitConflictDataResponse = conflict_data_for(&engine, "src/lib.rs")
        .json()
        .expect("am data");
    assert!(data.theirs.is_some());
    let kept = engine.post(
        "/v1/git/conflict/action",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": "src/lib.rs",
            "action": "keep_theirs",
            "confirm": true,
        }),
    );
    assert_eq!(kept.status, 200, "{}", kept.text());
    let continued = engine.post_slow(
        "/v1/git/conflicts/continue",
        &serde_json::json!({ "workspace": engine.workspace }),
    );
    assert_eq!(continued.status, 200, "{}", continued.text());
    let continued: GitConflictContinueResponse = continued.json().expect("continue response");
    assert_eq!(continued.operation, GitConflictOperationView::Am);
    assert_eq!(continued.next_operation, None);
    assert_eq!(continued.remaining, 0);
    assert_eq!(conflicts_for(&engine).operation, None);
    assert_eq!(engine.repo.read("src/lib.rs"), "pub fn patched() {}\n");
}

// ── history operations (schema revision 43): start verbs and revert ──────────────────────────

/// Trimmed stdout of one git command (asserting success).
fn git_stdout(dir: &Path, args: &[&str]) -> String {
    let output = git_allow_fail(dir, args);
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// `main` plus a `feature` branch that only adds to `src/lib.rs` (a clean, fast-forward merge).
fn merge_repo() -> RepoFixture {
    let repo = RepoFixture::new();
    git(repo.path(), &["checkout", "-q", "-b", "feature"]);
    repo.write("src/lib.rs", "pub fn a() {}\npub fn feature() {}\n");
    git(repo.path(), &["commit", "-qam", "feature work"]);
    git(repo.path(), &["checkout", "-q", "main"]);
    repo
}

/// `main` and `feature` both rewrite `src/lib.rs`, with `main` checked out and nothing in progress.
fn start_conflict_repo() -> RepoFixture {
    let repo = RepoFixture::new();
    repo.write("src/lib.rs", "pub fn ours() {}\n");
    git(repo.path(), &["commit", "-qam", "ours"]);
    git(repo.path(), &["checkout", "-q", "-b", "feature", "HEAD~1"]);
    repo.write("src/lib.rs", "pub fn theirs() {}\n");
    git(repo.path(), &["commit", "-qam", "theirs"]);
    git(repo.path(), &["checkout", "-q", "main"]);
    repo
}

/// Two commits rewriting the same `src/lib.rs` line: reverting `HEAD~1` conflicts with `HEAD`.
fn revert_repo() -> RepoFixture {
    let repo = RepoFixture::new();
    repo.write("src/lib.rs", "pub fn second() {}\n");
    git(repo.path(), &["commit", "-qam", "second"]);
    repo.write("src/lib.rs", "pub fn third() {}\n");
    git(repo.path(), &["commit", "-qam", "third"]);
    repo
}

#[test]
fn a_start_operation_completes_in_app_and_reports_the_new_head() {
    let engine = Engine::start(true, merge_repo());
    let before = git_stdout(engine.repo.path(), &["rev-parse", "HEAD"]);
    let response = engine.post_slow(
        "/v1/git/operation",
        &serde_json::json!({
            "workspace": engine.workspace,
            "kind": "merge",
            "target": "feature",
        }),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let response: GitOperationResponse = response.json().expect("operation response");
    assert_eq!(response.kind, GitStartOperationView::Merge);
    assert_eq!(response.state, GitOperationStateView::Completed);
    assert_eq!(response.in_progress, None);
    assert_eq!(response.conflicts, 0);
    let head = response.head.expect("the new head");
    assert_ne!(head, before);
    assert_eq!(head, git_stdout(engine.repo.path(), &["rev-parse", "HEAD"]));
    assert_eq!(conflicts_for(&engine).operation, None);
    // A git.changed event was published for the UI's refetch rule.
    let events: EventsReplayResponse = engine
        .get("/v1/events/replay?limit=200")
        .json()
        .expect("events");
    assert!(
        events
            .events
            .iter()
            .any(|event| event.event_type() == EventType::GitChanged),
        "the operation must publish git.changed"
    );
}

#[test]
fn a_conflicted_start_is_a_typed_success_and_the_editor_continues_it() {
    let engine = Engine::start(true, start_conflict_repo());
    let response = engine.post_slow(
        "/v1/git/operation",
        &serde_json::json!({
            "workspace": engine.workspace,
            "kind": "merge",
            "target": "feature",
        }),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let response: GitOperationResponse = response.json().expect("operation response");
    assert_eq!(response.kind, GitStartOperationView::Merge);
    assert_eq!(response.state, GitOperationStateView::Conflicted);
    assert_eq!(response.head, None);
    assert_eq!(
        response.in_progress,
        Some(GitConflictOperationView::Merge),
        "the response names the operation the editor must resolve"
    );
    assert!(response.conflicts >= 1);
    let listing = conflicts_for(&engine);
    assert_eq!(listing.operation, Some(GitConflictOperationView::Merge));
    assert!(!listing.files.is_empty());

    // The ordinary conflict routes resolve and finish the same operation.
    let kept = engine.post(
        "/v1/git/conflict/action",
        &serde_json::json!({
            "workspace": engine.workspace,
            "path": "src/lib.rs",
            "action": "keep_ours",
            "confirm": true,
        }),
    );
    assert_eq!(kept.status, 200, "{}", kept.text());
    let continued = engine.post_slow(
        "/v1/git/conflicts/continue",
        &serde_json::json!({ "workspace": engine.workspace }),
    );
    assert_eq!(continued.status, 200, "{}", continued.text());
    let continued: GitConflictContinueResponse = continued.json().expect("continue response");
    assert_eq!(continued.operation, GitConflictOperationView::Merge);
    assert_eq!(continued.next_operation, None);
    assert_eq!(conflicts_for(&engine).operation, None);
}

#[test]
fn revert_creates_a_commit_and_a_revert_conflict_is_typed_and_abortable() {
    // A clean revert lands a new commit.
    let engine = Engine::start(true, revert_repo());
    let before = git_stdout(engine.repo.path(), &["rev-parse", "HEAD"]);
    let response = engine.post_slow(
        "/v1/git/revert",
        &serde_json::json!({ "workspace": engine.workspace, "commit": "HEAD" }),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let response: GitRevertResponse = response.json().expect("revert response");
    assert_eq!(response.state, GitOperationStateView::Completed);
    assert_eq!(response.in_progress, None);
    assert_eq!(response.conflicts, 0);
    let head = response.head.expect("the revert commit");
    assert_ne!(head, before);
    assert_eq!(head, git_stdout(engine.repo.path(), &["rev-parse", "HEAD"]));
    assert!(git_stdout(engine.repo.path(), &["log", "-1", "--format=%s"]).starts_with("Revert "));

    // Reverting the older commit conflicts; the in-progress operation is `revert`.
    let engine = Engine::start(true, revert_repo());
    let before = git_stdout(engine.repo.path(), &["rev-parse", "HEAD"]);
    let response = engine.post_slow(
        "/v1/git/revert",
        &serde_json::json!({ "workspace": engine.workspace, "commit": "HEAD~1" }),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let response: GitRevertResponse = response.json().expect("revert response");
    assert_eq!(response.state, GitOperationStateView::Conflicted);
    assert_eq!(response.head, None);
    assert_eq!(response.in_progress, Some(GitConflictOperationView::Revert));
    assert!(response.conflicts >= 1);
    let listing = conflicts_for(&engine);
    assert_eq!(listing.operation, Some(GitConflictOperationView::Revert));
    let aborted = engine.post(
        "/v1/git/conflicts/abort",
        &serde_json::json!({ "workspace": engine.workspace, "operation": "revert" }),
    );
    assert_eq!(aborted.status, 200, "{}", aborted.text());
    let aborted: GitConflictAbortResponse = aborted.json().expect("abort response");
    assert_eq!(aborted.operation, GitConflictOperationView::Revert);
    assert_eq!(conflicts_for(&engine).operation, None);
    assert_eq!(
        git_stdout(engine.repo.path(), &["rev-parse", "HEAD"]),
        before
    );
}

#[test]
fn operation_and_revert_validate_the_revision_require_trust_and_refuse_a_second_start() {
    let engine = Engine::start(true, merge_repo());
    for target in ["-x", "no-such-branch", "HEAD..feature"] {
        let invalid = engine.post(
            "/v1/git/operation",
            &serde_json::json!({
                "workspace": engine.workspace,
                "kind": "merge",
                "target": target,
            }),
        );
        assert_eq!(invalid.status, 400, "{}", invalid.text());
        assert_eq!(error_code(&invalid), ErrorCode::GitInvalidRevision);
        let revert = engine.post(
            "/v1/git/revert",
            &serde_json::json!({ "workspace": engine.workspace, "commit": target }),
        );
        assert_eq!(revert.status, 400, "{}", revert.text());
        assert_eq!(error_code(&revert), ErrorCode::GitInvalidRevision);
    }

    // Both mutations need trust, like every other write path.
    let untrusted = Engine::start(false, merge_repo());
    let refused = untrusted.post(
        "/v1/git/operation",
        &serde_json::json!({
            "workspace": untrusted.workspace,
            "kind": "merge",
            "target": "feature",
        }),
    );
    assert_eq!(refused.status, 409, "{}", refused.text());
    assert_eq!(error_code(&refused), ErrorCode::WorkspaceNotTrusted);
    let refused = untrusted.post(
        "/v1/git/revert",
        &serde_json::json!({ "workspace": untrusted.workspace, "commit": "HEAD" }),
    );
    assert_eq!(refused.status, 409, "{}", refused.text());
    assert_eq!(error_code(&refused), ErrorCode::WorkspaceNotTrusted);

    // A second start while another operation is in progress is a typed `invalid_request`.
    let engine = Engine::start(true, rebase_conflict_repo());
    let second = engine.post(
        "/v1/git/operation",
        &serde_json::json!({
            "workspace": engine.workspace,
            "kind": "merge",
            "target": "main",
        }),
    );
    assert_eq!(second.status, 400, "{}", second.text());
    assert_eq!(error_code(&second), ErrorCode::InvalidRequest);
}
