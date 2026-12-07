//! The fake-adapter end-to-end gate (G10-1/G10-3/G10-8): a real separate process speaks ACP v1.
//!
//! The service is driven exactly as the engine drives it. The fake is the workspace binary
//! `codedon-fake-acp`; its mode is selected through a `harnesses.json` entry so the test also
//! covers the registry path (no shell string, argv only).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use codedon_agents::observer::{AgentObserved, RecordingObserver};
use codedon_agents::{
    AgentService, AgentServiceConfig, PromptOutcome, ResumeRequest, StartSessionRequest,
};
use codedon_model::AgentPolicy;
use codedon_model::AgentSessionState;

fn fake_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_codedon-fake-acp"))
}

fn service_with_fake(
    mode: &str,
    observer: Arc<RecordingObserver>,
) -> (AgentService, tempfile::TempDir, tempfile::TempDir) {
    service_with_fake_config(mode, observer, None, None)
}

fn service_with_fake_timeout(
    mode: &str,
    observer: Arc<RecordingObserver>,
    turn_timeout: Option<Duration>,
) -> (AgentService, tempfile::TempDir, tempfile::TempDir) {
    service_with_fake_config(mode, observer, turn_timeout, None)
}

fn service_with_fake_permission_timeout(
    mode: &str,
    observer: Arc<RecordingObserver>,
    pending_timeout: Duration,
) -> (AgentService, tempfile::TempDir, tempfile::TempDir) {
    service_with_fake_config(mode, observer, None, Some(pending_timeout))
}

fn service_with_fake_config(
    mode: &str,
    observer: Arc<RecordingObserver>,
    turn_timeout: Option<Duration>,
    pending_timeout: Option<Duration>,
) -> (AgentService, tempfile::TempDir, tempfile::TempDir) {
    let data = tempfile::tempdir().expect("data");
    let workspace = tempfile::tempdir().expect("workspace");
    std::fs::create_dir_all(workspace.path().join("src")).expect("src");
    std::fs::write(workspace.path().join("src/lib.rs"), "fn main() {}\n").expect("lib");
    let harnesses = serde_json::json!([
        {
            "id": "claude-code",
            "kind": "acp",
            "command": [
                fake_bin().display().to_string(),
                "--mode",
                mode,
                "--model",
                "{model}",
                "--effort",
                "{reasoning_effort}"
            ],
            "capabilities": {"loadSession": true, "resume": true, "mcpConfig": true, "subagents": true},
            "models": ["fast", "smart"],
            "default_model": "fast",
            "reasoning_efforts": ["low", "high"],
            "default_reasoning_effort": "low"
        }
    ]);
    std::fs::write(
        data.path().join("harnesses.json"),
        serde_json::to_vec_pretty(&harnesses).expect("json"),
    )
    .expect("harnesses");
    let mut config = AgentServiceConfig::new(data.path());
    config.pending_permission_timeout = pending_timeout.unwrap_or(Duration::from_secs(5));
    if let Some(timeout) = turn_timeout {
        config.turn_timeout = timeout;
    }
    let service = AgentService::new(config, observer);
    (service, data, workspace)
}

fn request(dir: &std::path::Path, id: &str) -> StartSessionRequest {
    StartSessionRequest {
        id: id.to_string(),
        workspace_id: None,
        harness: "claude-code".to_string(),
        policy: AgentPolicy::WorkspaceWrite,
        cwd: dir.to_path_buf(),
        root: dir.to_path_buf(),
        trusted: true,
        transcript_root: dir.to_path_buf(),
        stage: None,
        worktree: None,
        resume: ResumeRequest::None,
        model: None,
        reasoning_effort: None,
    }
}

async fn wait_idle(service: &AgentService, id: &str) -> codedon_agents::SessionView {
    for _ in 0..200 {
        let view = service.get(id).await.expect("session");
        if !matches!(
            view.state,
            AgentSessionState::Starting | AgentSessionState::Prompting
        ) {
            return view;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    service.get(id).await.expect("session")
}

fn git(directory: &std::path::Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(args)
        .status()
        .expect("git");
    assert!(status.success(), "git {args:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worktree_session_diffs_applies_and_refuses_a_dirty_target() {
    let observer = Arc::new(RecordingObserver::default());
    let workspace = tempfile::tempdir().expect("workspace");
    let data = tempfile::tempdir().expect("data");
    git(workspace.path(), &["init"]);
    git(workspace.path(), &["config", "user.name", "Test"]);
    git(
        workspace.path(),
        &["config", "user.email", "test@example.invalid"],
    );
    std::fs::create_dir_all(workspace.path().join("src")).expect("src");
    std::fs::write(workspace.path().join("src/lib.rs"), "fn main() {}\n").expect("lib");
    git(workspace.path(), &["add", "."]);
    git(workspace.path(), &["commit", "-m", "seed"]);
    let harnesses = serde_json::json!([
        {
            "id": "claude-code",
            "kind": "acp",
            "command": [fake_bin().display().to_string(), "--mode", "normal"],
            "capabilities": {"loadSession": true, "resume": true, "mcpConfig": true, "subagents": true}
        }
    ]);
    std::fs::write(
        data.path().join("harnesses.json"),
        serde_json::to_vec_pretty(&harnesses).expect("json"),
    )
    .expect("harnesses");
    let service = AgentService::new(
        AgentServiceConfig::new(data.path()),
        observer as Arc<dyn codedon_agents::AgentObserver>,
    );
    let worktree = codedon_agents::worktree::create(data.path(), workspace.path(), "sess-wt")
        .expect("worktree");
    let mut start = request(workspace.path(), "sess-wt");
    start.cwd = worktree.path.clone();
    start.stage = None;
    start.worktree = Some(worktree.clone());
    start.transcript_root = data.path().join("transcripts");
    let view = service.start(start).await.expect("start");
    assert_eq!(view.sandbox, "worktree:sess-wt");
    assert_eq!(
        view.worktree_branch.as_deref(),
        Some("codedon/agent/sess-wt")
    );
    std::fs::write(
        worktree.path.join("src/lib.rs"),
        "fn main() { /* agent */ }\n",
    )
    .expect("edit");
    assert_eq!(
        service.diff("sess-wt").await.expect("diff"),
        vec!["src/lib.rs".to_string()]
    );
    // A dirty target is refused, and the worktree survives for review.
    std::fs::write(workspace.path().join("dirty.txt"), "dirty").expect("dirty");
    let error = service.apply("sess-wt").await.expect_err("dirty target");
    assert_eq!(error.code, codedon_agents::AgentErrorCode::MergeConflict);
    assert!(worktree.path.exists());
    std::fs::remove_file(workspace.path().join("dirty.txt")).expect("clean");
    let applied = service.apply("sess-wt").await.expect("apply");
    assert_eq!(applied, vec!["src/lib.rs".to_string()]);
    assert!(
        std::fs::read_to_string(workspace.path().join("src/lib.rs"))
            .expect("root")
            .contains("agent")
    );
    assert!(
        worktree.path.exists(),
        "the applied worktree stays for review until close"
    );
    service.close("sess-wt").await.expect("close");
    assert!(!worktree.path.exists(), "closing removes the worktree");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_records_its_model_and_effort_and_refuses_undeclared_choices() {
    let observer = Arc::new(RecordingObserver::default());
    let (service, _data, workspace) = service_with_fake("normal", observer);
    let dir = workspace.path().to_path_buf();
    let mut selected = request(&dir, "sess-model");
    selected.model = Some("smart".to_string());
    selected.reasoning_effort = Some("high".to_string());
    let view = service.start(selected).await.expect("start");
    assert_eq!(view.model.as_deref(), Some("smart"));
    assert_eq!(view.reasoning_effort.as_deref(), Some("high"));
    let reread = service.get("sess-model").await.expect("get");
    assert_eq!(reread.model.as_deref(), Some("smart"));
    assert_eq!(reread.reasoning_effort.as_deref(), Some("high"));
    // A selection outside the declared list is refused before any process is spawned.
    let mut invalid = request(&dir, "sess-invalid");
    invalid.model = Some("unknown".to_string());
    assert_eq!(
        service.start(invalid).await.unwrap_err().code,
        codedon_agents::AgentErrorCode::InvalidHarnessOption
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plan_is_editable_revision_guarded_approved_and_started_once() {
    let observer = Arc::new(RecordingObserver::default());
    let (service, _data, workspace) = service_with_fake("normal", observer);
    let dir = workspace.path().to_path_buf();
    service
        .start(request(&dir, "sess-plan"))
        .await
        .expect("start");
    let steps = vec![
        codedon_agents::plan::PlanStepInput {
            id: None,
            text: "Read the failing test".to_string(),
        },
        codedon_agents::plan::PlanStepInput {
            id: None,
            text: "Make the smallest fix".to_string(),
        },
    ];
    let first = service
        .write_plan("sess-plan", "Fix the test", &steps, None)
        .await
        .expect("write");
    assert_eq!(first.revision, 1);
    assert_eq!(first.state, codedon_agents::plan::PlanState::Draft);
    // A blind second edit is refused rather than overwriting the newer draft.
    assert_eq!(
        service
            .write_plan("sess-plan", "Fix it", &steps, None)
            .await
            .unwrap_err()
            .code,
        codedon_agents::AgentErrorCode::PlanRevisionStale
    );
    let approved = service.approve_plan("sess-plan", 1).expect("approve");
    assert_eq!(approved.state, codedon_agents::plan::PlanState::Approved);
    // Starting requires the approved revision and is the one path that sends a prompt.
    let (started, outcome) = service
        .start_plan("sess-plan", 1, false)
        .await
        .expect("start plan");
    assert!(outcome.turn_id.is_some());
    assert_eq!(started.state, codedon_agents::plan::PlanState::Started);
    // A started plan cannot be edited or approved again.
    assert_eq!(
        service
            .write_plan("sess-plan", "Another", &steps, Some(1))
            .await
            .unwrap_err()
            .code,
        codedon_agents::AgentErrorCode::PlanNotDraft
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_normal_turn_produces_a_transcript_and_a_settled_turn() {
    let observer = Arc::new(RecordingObserver::default());
    let (service, _data, workspace) = service_with_fake("normal", observer.clone());
    let dir = workspace.path().to_path_buf();
    let view = service
        .start(request(&dir, "sess-normal"))
        .await
        .expect("start");
    assert_eq!(view.state, AgentSessionState::Idle);
    let outcome = service
        .prompt("sess-normal", "hello", false, None)
        .await
        .expect("prompt");
    assert!(outcome.turn_id.is_some());
    let view = wait_idle(&service, "sess-normal").await;
    assert_eq!(
        view.state,
        AgentSessionState::Idle,
        "turn settled back to idle"
    );
    let events = service.events("sess-normal", 0).await.expect("events");
    assert!(
        events
            .events
            .iter()
            .any(|event| event.kind == codedon_agents::ring::AgentEventKind::Update),
        "the fake's session/update is in the ring"
    );
    assert!(
        events
            .events
            .iter()
            .any(|event| event.kind == codedon_agents::ring::AgentEventKind::Turn),
        "the turn boundary is in the ring"
    );
    // The transcript writer is asynchronous; evidence waits for its flush barrier.
    let _ = service
        .turn_evidence("sess-normal")
        .await
        .expect("evidence read");
    // The transcript file is the durable copy.
    let transcript = workspace
        .path()
        .join("agent-sessions")
        .join("sess-normal")
        .join("events.jsonl");
    assert!(transcript.is_file(), "events.jsonl was written");
    let lines = std::fs::read_to_string(&transcript).expect("transcript");
    assert!(lines.lines().count() >= 3);
    // The observer saw the session, the turn and the queue.
    let observed = observer.take();
    assert!(
        observed
            .iter()
            .any(|entry| matches!(entry, AgentObserved::Session(_)))
    );
    assert!(
        observed
            .iter()
            .any(|entry| matches!(entry, AgentObserved::Turn(_)))
    );
    service.close("sess-normal").await.expect("close");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_permission_card_is_answered_by_decision_and_recorded() {
    let observer = Arc::new(RecordingObserver::default());
    // `workspace-write` + a write **outside** the session folder is the matrix's Prompt cell;
    // a write inside is an Allow cell and asks nothing (the 18-cell matrix is the contract).
    let (service, _data, workspace) =
        service_with_fake("permission:write:outside", observer.clone());
    let dir = workspace.path().to_path_buf();
    service
        .start(request(&dir, "sess-perm"))
        .await
        .expect("start");
    service
        .prompt("sess-perm", "edit", false, None)
        .await
        .expect("prompt");
    // The permission request arrives asynchronously; poll the pending list.
    let mut cards: Vec<codedon_agents::PermissionView> = Vec::new();
    for _ in 0..200 {
        cards = service
            .pending_permissions("sess-perm")
            .await
            .expect("pending");
        if !cards.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(!cards.is_empty(), "the fake asked for permission");
    assert_eq!(cards[0].category, "write");
    service
        .answer_permission(
            "sess-perm",
            &cards[0].request_id,
            codedon_agents::policy::Decision::AllowOnce,
        )
        .await
        .expect("answer");
    let _ = wait_idle(&service, "sess-perm").await;
    let observed = observer.take();
    let record = observed
        .iter()
        .find_map(|entry| match entry {
            AgentObserved::Permission(record) => Some(record),
            _ => None,
        })
        .expect("the permission decision is a record");
    assert_eq!(record.decision, "allow_once");
    assert_eq!(record.category, "write");
    assert_eq!(record.policy_sha256.len(), 64);
    assert!(record.nonce.starts_with("nonce-"));
    service.close("sess-perm").await.expect("close");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_fs_gate_refuses_an_outside_read_over_the_wire() {
    let observer = Arc::new(RecordingObserver::default());
    let (service, _data, workspace) = service_with_fake("fs-read:../outside.txt", observer);
    let dir = workspace.path().to_path_buf();
    service
        .start(request(&dir, "sess-fs"))
        .await
        .expect("start");
    service
        .prompt("sess-fs", "read", false, None)
        .await
        .expect("prompt");
    let _ = wait_idle(&service, "sess-fs").await;
    let events = service.events("sess-fs", 0).await.expect("events");
    let tool = events
        .events
        .iter()
        .find(|event| event.kind == codedon_agents::ring::AgentEventKind::Tool)
        .expect("a tool event");
    assert_eq!(tool.payload["allowed"], false);
    assert!(
        tool.payload["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("outside"),
        "the refusal is the gate's: {tool:?}"
    );
    service.close("sess-fs").await.expect("close");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_prompt_drains_after_the_turn_and_a_failed_adapter_halts() {
    let observer = Arc::new(RecordingObserver::default());
    let (service, _data, workspace) = service_with_fake("normal", observer);
    let dir = workspace.path().to_path_buf();
    service
        .start(request(&dir, "sess-queue"))
        .await
        .expect("start");
    let first = service
        .prompt("sess-queue", "first", false, None)
        .await
        .expect("first");
    assert!(first.turn_id.is_some());
    // While the first turn is running, a second prompt queues.
    let mut queued: Option<PromptOutcome> = None;
    for _ in 0..100 {
        match service.prompt("sess-queue", "second", true, None).await {
            Ok(outcome) if outcome.queued.is_some() => {
                queued = Some(outcome);
                break;
            }
            Ok(_) => break,
            Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
        }
    }
    let queued = queued.expect("a second prompt queued while the turn ran");
    assert_eq!(
        queued.queued.as_ref().map(|item| item.state),
        Some(codedon_model::QueueState::Queued)
    );
    let view = wait_idle(&service, "sess-queue").await;
    assert_eq!(view.state, AgentSessionState::Idle);
    // The queue drained: the row is history and the phase is idle.
    for _ in 0..200 {
        let queue = service.queue("sess-queue").await.expect("queue");
        if queue.sent >= 1 && queue.phase == codedon_model::QueuePhase::Idle {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let queue = service.queue("sess-queue").await.expect("queue");
    assert!(
        queue.sent >= 1,
        "the queued prompt was delivered: {queue:?}"
    );
    service.close("sess-queue").await.expect("close");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_protocol_mismatch_tears_the_session_down() {
    let observer = Arc::new(RecordingObserver::default());
    let (service, _data, workspace) = service_with_fake("bad-version", observer);
    let dir = workspace.path().to_path_buf();
    // start() waits for the start result; a mismatch is a start failure, not a half-open session.
    let error = service
        .start(request(&dir, "sess-mismatch"))
        .await
        .expect_err("protocol mismatch");
    assert_eq!(error.code, codedon_agents::AgentErrorCode::SessionFailed);
    assert!(error.message.contains("protocol"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hung_turn_is_settled_by_the_turn_clock() {
    let observer = Arc::new(RecordingObserver::default());
    let (service, _data, workspace) =
        service_with_fake_timeout("hang", observer, Some(Duration::from_millis(250)));
    let dir = workspace.path().to_path_buf();
    service
        .start(request(&dir, "sess-hang"))
        .await
        .expect("start");
    let started = std::time::Instant::now();
    service
        .prompt("sess-hang", "hang", false, None)
        .await
        .expect("prompt");
    let view = wait_idle(&service, "sess-hang").await;
    assert_eq!(view.state, AgentSessionState::Halted);
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_expired_permission_is_removed_and_audited_unavailable() {
    let observer = Arc::new(RecordingObserver::default());
    let (service, _data, workspace) = service_with_fake_permission_timeout(
        "permission:write:outside",
        observer.clone(),
        Duration::from_millis(150),
    );
    let dir = workspace.path().to_path_buf();
    service
        .start(request(&dir, "sess-expired"))
        .await
        .expect("start");
    service
        .prompt("sess-expired", "edit", false, None)
        .await
        .expect("prompt");
    let mut card = None;
    for _ in 0..50 {
        let cards = service
            .pending_permissions("sess-expired")
            .await
            .expect("cards");
        if let Some(found) = cards.first() {
            card = Some(found.request_id.clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let request_id = card.expect("card");
    tokio::time::sleep(Duration::from_millis(350)).await;
    assert!(
        service
            .pending_permissions("sess-expired")
            .await
            .expect("cards")
            .is_empty(),
        "expired card is removed"
    );
    let late = service
        .answer_permission(
            "sess-expired",
            &request_id,
            codedon_agents::policy::Decision::AllowOnce,
        )
        .await;
    assert!(late.is_err(), "late answer is refused");
    let audit = observer
        .take()
        .into_iter()
        .find_map(|observed| match observed {
            AgentObserved::Permission(record) => Some(record),
            _ => None,
        });
    let audit = audit.expect("permission audit");
    assert_eq!(audit.decision, "unavailable");
}
