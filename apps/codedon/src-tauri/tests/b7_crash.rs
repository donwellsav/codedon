#![cfg(feature = "crash-monitor")]

//! Phase B7 integration gates: a **real** crash produces a complete local record (G-B7-16), and the
//! crash monitor binary is the one the shell stages/ships.
//!
//! The crash itself is a real platform exception (`codedon --crash-demo` installs the hook, requests
//! a minidump and aborts), not `CrashHandler::simulate_*` in-process: the monitor is a separate
//! process, so only an external run proves the design. The child process is expected to die non-zero;
//! the assertion is on the record the monitor writes afterwards.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The crash record fields the shell's `crash/1` contract guarantees.
fn wait_for_manifest(crash_root: &Path) -> PathBuf {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(read) = std::fs::read_dir(crash_root) {
            for entry in read.flatten() {
                let manifest = entry.path().join("manifest.json");
                if manifest.is_file() {
                    return manifest;
                }
            }
        }
        if Instant::now() >= deadline {
            panic!(
                "no crash record manifest appeared under {} within 30 s",
                crash_root.display()
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_real_crash_writes_a_complete_local_record() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("data-root");
    let crashmon = env!("CARGO_BIN_EXE_codedon-crashmon");
    let app = env!("CARGO_BIN_EXE_codedon");

    let status = std::process::Command::new(app)
        .arg("--crash-demo")
        .arg("--data-dir")
        .arg(&root)
        .env("CODEDON_CRASHMON_BIN", crashmon)
        .status()
        .expect("spawn the crash demo");
    assert!(
        !status.success(),
        "the crash demo is supposed to abort the process, but it exited successfully"
    );

    let manifest_path = wait_for_manifest(&root.join("crashes"));
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).expect("read manifest"))
            .expect("manifest JSON");
    assert_eq!(manifest["schema"], "crash-manifest/1");
    let files = manifest["files"].as_array().expect("files array");
    assert!(
        files.iter().any(|file| file["name"] == "crash.json"),
        "the manifest must list crash.json: {manifest}"
    );
    // Every listed file must exist and hash to the recorded value (the record is self-verifying).
    for file in files {
        let name = file["name"].as_str().expect("name");
        let path = manifest_path.parent().expect("dir").join(name);
        assert!(path.is_file(), "{} is missing", path.display());
        let bytes = std::fs::read(&path).expect("read record file");
        use sha2::{Digest as _, Sha256};
        let hash = hex::encode(Sha256::digest(&bytes));
        assert_eq!(hash, file["sha256"].as_str().expect("sha256"), "{name}");
        assert_eq!(
            bytes.len() as u64,
            file["size"].as_u64().expect("size"),
            "{name}"
        );
    }

    let crash: serde_json::Value = serde_json::from_slice(
        &std::fs::read(manifest_path.parent().expect("dir").join("crash.json")).expect("read"),
    )
    .expect("crash JSON");
    assert_eq!(crash["schema"], "crash/1");
    assert_eq!(crash["monitor"], "codedon-crashmon");
    assert_eq!(crash["os"], "windows");
    // The dynamic facts come from the crash context, not from the shell's guess.
    assert!(crash["pid"].as_u64().unwrap_or(0) > 0, "{crash}");
    assert!(
        crash["exceptionCode"].as_i64().unwrap_or(0) != 0,
        "the Windows exception code is recorded: {crash}"
    );
    // Redaction by construction: no token/prompt/path fields exist in the record at all.
    let text = serde_json::to_string(&crash).expect("serialize");
    assert!(!text.contains("token"), "{text}");
    assert!(!text.to_lowercase().contains("prompt"), "{text}");
    // The data root is the only path field the record carries (it is the user's own machine).
    assert!(
        crash["crashRoot"]
            .as_str()
            .is_some_and(|root| root.contains("data-root")),
        "{crash}"
    );

    // The monitor exits after one crash: one record, and the process is gone.
    let listed = std::fs::read_dir(root.join("crashes"))
        .expect("crashes")
        .flatten()
        .filter(|entry| entry.path().join("manifest.json").is_file())
        .count();
    assert_eq!(listed, 1, "one monitor writes one record per crash");
}
