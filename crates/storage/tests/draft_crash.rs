//! The crash-draft journal gate: a process killed with no clean shutdown leaves a draft that the
//! next open recovers; a clean shutdown never prompts.
//!
//! # How the kill test works
//!
//! The test binary re-invokes itself with `--exact crash_helper_writes_a_draft_then_waits` and a
//! private environment variable. The child opens storage, writes one draft, drops a "ready"
//! marker and then sleeps until the parent kills it (`Child::kill` → `TerminateProcess` on
//! Windows, `SIGKILL` on Unix). The parent then reopens the same data directory and asserts the
//! journal recovered the exact text. Nothing is mocked: the child is a real process that really
//! dies without running a shutdown path.

use std::time::{Duration, Instant};

use codedon_model::{AbsolutePath, BufferId, RootRelativePath, WorkspaceId};
use codedon_storage::{Draft, DraftCaps, DraftJournal, Storage};
use tempfile::TempDir;

/// Set only in the re-invoked child process.
const CRASH_DIR_ENV: &str = "CODEDON_STORAGE_CRASH_DIR";
/// Written by the child once the draft is on disk.
const READY_FILE: &str = "draft-ready.marker";
/// The exact text the child types and the parent must recover.
const DRAFT_TEXT: &str =
    "fn main() {\n    // typed but never saved\n    println!(\"recover me\");\n}\n";

fn temp_data_dir() -> (TempDir, AbsolutePath) {
    let temp = TempDir::new().expect("temp dir");
    let path = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("absolute path");
    (temp, path)
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
}

fn draft(workspace: &WorkspaceId, buffer: &BufferId) -> Draft {
    Draft::new_unsaved(
        workspace.clone(),
        buffer.clone(),
        RootRelativePath::parse("src/main.rs").expect("relative path"),
        DRAFT_TEXT,
    )
    .expect("draft")
}

/// The child half. When the environment variable is absent this is a no-op so the normal test run
/// (which runs it as an ordinary test) is instant.
#[test]
fn crash_helper_writes_a_draft_then_waits() {
    let Ok(directory) = std::env::var(CRASH_DIR_ENV) else {
        return;
    };
    let data_dir = AbsolutePath::parse_host(&directory).expect("absolute path");
    let storage = Storage::open(&data_dir).expect("child open");
    let workspace = WorkspaceId::mint();
    let buffer = BufferId::mint();
    storage
        .journal()
        .write(&draft(&workspace, &buffer))
        .expect("write draft");
    std::fs::write(std::path::Path::new(&directory).join(READY_FILE), b"ready")
        .expect("ready marker");
    // Wait to be killed. The parent's kill is the whole point; a timeout keeps a broken harness
    // from hanging CI forever.
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the crash helper was not killed by the parent within 60 s");
}

#[test]
fn a_killed_process_leaves_a_recoverable_draft() {
    // The child invocation must not itself run this test.
    if std::env::var(CRASH_DIR_ENV).is_ok() {
        return;
    }
    let (temp, data_dir) = temp_data_dir();
    let child_executable = std::env::current_exe().expect("current test binary");
    let mut child = std::process::Command::new(child_executable)
        .args([
            "--exact",
            "crash_helper_writes_a_draft_then_waits",
            "--nocapture",
        ])
        .env(CRASH_DIR_ENV, data_dir.to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn the crash helper");

    // Wait for the child to prove the draft is on disk, then kill it without any shutdown path.
    let ready = temp.path().join(READY_FILE);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !ready.exists() {
        if let Some(status) = child.try_wait().expect("try_wait") {
            panic!("the crash helper exited before writing the draft: {status}");
        }
        assert!(
            Instant::now() < deadline,
            "the crash helper never wrote a draft"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    child.kill().expect("kill the helper");
    let status = child.wait().expect("wait for the helper");
    assert!(
        !status.success(),
        "the helper must die by the kill, not exit cleanly: {status}"
    );

    // Reopen: the previous shutdown was unclean, so recovery offers the exact typed text.
    let storage = Storage::open(&data_dir).expect("reopen after a kill");
    assert!(
        !storage.previous_shutdown_clean(),
        "a kill leaves no clean marker"
    );
    let recovery = storage.recovery();
    assert_eq!(recovery.drafts.len(), 1, "{recovery:?}");
    assert_eq!(recovery.drafts[0].text, DRAFT_TEXT);
    assert_eq!(recovery.drafts[0].relative_path.as_str(), "src/main.rs");
    assert!(recovery.discarded.is_empty(), "{recovery:?}");

    // The recovered draft is readable through the journal and removable (the save path).
    let recovered = &recovery.drafts[0];
    let read = storage
        .journal()
        .read(&recovered.workspace_id, &recovered.buffer_id)
        .expect("read")
        .expect("present");
    assert_eq!(read.text, DRAFT_TEXT);
    storage
        .journal()
        .remove(&recovered.workspace_id, &recovered.buffer_id)
        .expect("remove after save");
    assert_eq!(storage.journal().stats().expect("stats").files, 0);

    // Stop the storage layer so the test's temp directory is not left with a live writer thread.
    runtime().block_on(async {
        assert!(storage.shutdown().await.is_clean());
    });
}

#[test]
fn a_clean_shutdown_never_prompts_for_a_draft() {
    let (_temp, data_dir) = temp_data_dir();
    let runtime = runtime();
    let storage = Storage::open(&data_dir).expect("open");
    let workspace = WorkspaceId::mint();
    let buffer = BufferId::mint();
    // A draft that happens to survive a clean shutdown (the document layer may not have deleted
    // it yet) must not produce a "recovered unsaved changes" prompt on the next start.
    storage
        .journal()
        .write(&draft(&workspace, &buffer))
        .expect("write draft");
    runtime.block_on(async {
        assert!(storage.shutdown().await.is_clean());
    });

    let storage = Storage::open(&data_dir).expect("clean reopen");
    assert!(storage.previous_shutdown_clean());
    let recovery = storage.recovery();
    assert!(
        recovery.drafts.is_empty(),
        "a clean shutdown must not prompt: {recovery:?}"
    );
    assert_eq!(recovery.stale, 1, "the file is stale, not recovered");
    runtime.block_on(async {
        assert!(storage.shutdown().await.is_clean());
    });
}

#[test]
fn a_corrupt_draft_file_is_discarded_by_the_real_recovery_scan() {
    let (_temp, data_dir) = temp_data_dir();
    let runtime = runtime();
    let storage = Storage::open(&data_dir).expect("open");
    let workspace = WorkspaceId::mint();
    let buffer = BufferId::mint();
    let path = storage
        .journal()
        .write(&draft(&workspace, &buffer))
        .expect("write draft");
    // Flip a byte of the payload; recovery must discard the whole file, never restore a fragment.
    let mut bytes = std::fs::read(path.to_string()).expect("read draft");
    let last = bytes.len() - 1;
    bytes[last] ^= 0xFF;
    std::fs::write(path.to_string(), &bytes).expect("corrupt");
    runtime.block_on(async {
        assert!(storage.shutdown().await.is_clean());
    });

    // A fresh (unclean-injected) recovery scan needs the marker absent; remove it to model a crash
    // in which the file was torn. The journal layer is what is under test here.
    std::fs::remove_file(
        data_dir
            .join_component(codedon_storage::CLEAN_SHUTDOWN_FILE)
            .expect("marker path")
            .to_string(),
    )
    .expect("remove marker");
    let storage = Storage::open(&data_dir).expect("reopen");
    let recovery = storage.recovery();
    assert!(recovery.drafts.is_empty());
    assert_eq!(recovery.discarded.len(), 1, "{recovery:?}");
    assert_eq!(recovery.discarded[0].reason.as_str(), "checksum_mismatch");
    runtime.block_on(async {
        assert!(storage.shutdown().await.is_clean());
    });
}

#[test]
fn the_journal_caps_are_enforced_on_a_real_write() {
    let (_temp, data_dir) = temp_data_dir();
    let journal = DraftJournal::new(
        &data_dir,
        DraftCaps {
            max_payload_bytes: 16,
            ..DraftCaps::default()
        },
    )
    .expect("journal");
    let mut oversized = draft(&WorkspaceId::mint(), &BufferId::mint());
    oversized.text = "x".repeat(17);
    let error = journal.write(&oversized).expect_err("over the cap");
    assert_eq!(error.code(), "draft_oversize");
    oversized.text = "x".repeat(16);
    journal.write(&oversized).expect("at the cap");
}
