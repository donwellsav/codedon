//! Opt-in **install-and-run** gate for the real DAP adapters (`docs/gaps-real-dap.md`).
//!
//! This extends the digest gate in `tests/dap_install_network.rs`: it downloads every pinned
//! artifact for this host through the **real installer** (`Installer`), extracts it through the
//! traversal-guarded path, commits the tree and writes an `install.json` the engine reads, then
//! proves the installed program actually runs with the record's own environment. Nothing here is
//! mocked: the downloader is `HttpDownloader`, the pip runner is `ProcessPipRunner`, the Python
//! locator is `PathPythonLocator`, and the extraction is the production `zip`/`tar.gz` path.
//!
//! It is **ignored by default** because it needs the network (~60 MB on this host) and writes into
//! `CODEDON_TEST_DAP_INSTALL_ROOT` (or a throw-away temp directory):
//!
//! ```text
//! # throw-away root, prints the paths:
//! cargo test --test dap_install_real --features custom-protocol -- --ignored --nocapture
//!
//! # stable root the debugger tests can point at (PowerShell):
//! $env:CODEDON_TEST_DAP_INSTALL_ROOT = "$env:LOCALAPPDATA\\codedon-real-dap\\data\\dap\\adapters"
//! cargo test --test dap_install_real --features custom-protocol -- --ignored --nocapture
//! ```
//!
//! The real-adapter sessions in `crates/dap/tests/real_adapters.rs` and
//! `crates/engine/tests/dap_real.rs` read the same environment variable.

use std::path::{Path, PathBuf};
use std::time::Duration;

use codedon_shell::dap_adapters::install::{INSTALL_RECORD_FILE, Installer};
use codedon_shell::dap_adapters::manifest::Manifest;

fn install_root() -> PathBuf {
    match std::env::var_os("CODEDON_TEST_DAP_INSTALL_ROOT") {
        Some(root) => PathBuf::from(root),
        None => {
            let root = std::env::temp_dir()
                .join(format!("codedon-dap-install-{}", std::process::id()))
                .join("data")
                .join("dap")
                .join("adapters");
            println!(
                "NOTE: CODEDON_TEST_DAP_INSTALL_ROOT is not set; installing into the throw-away \
                 directory {}. The directory is not deleted (remove it after the run).",
                root.display()
            );
            root
        }
    }
}

/// Run a program and return its stdout/stderr, bounded to 20 s.
async fn output_of(program: &Path, args: &[&str], env: &[(String, String)]) -> (bool, String) {
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    for (key, value) in env {
        command.env(key, value);
    }
    let child = command.spawn().expect("spawn probe");
    let output = tokio::time::timeout(Duration::from_secs(20), child.wait_with_output())
        .await
        .expect("probe timeout")
        .expect("probe");
    let mut text = String::from_utf8_lossy(&output.stdout).to_string();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), text)
}

#[tokio::test]
#[ignore = "real network: installs every pinned adapter for this host through the real installer"]
async fn every_pinned_adapter_installs_and_the_installed_program_runs() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let root = install_root();
    let manifest = Manifest::load().expect("the committed manifest is valid");
    let installer = Installer::new(root.clone()).expect("the real installer");
    let mut installed = Vec::new();
    let mut checked = 0;
    for spec in &manifest.adapters {
        match spec.kind.as_str() {
            "archive" => {
                let Some(artifact) = spec.artifact() else {
                    println!(
                        "SKIP {} {}: no artifact pinned for this host",
                        spec.id, spec.version
                    );
                    continue;
                };
                let outcome = installer
                    .install_archive(spec, artifact, &|_, _| {})
                    .await
                    .unwrap_or_else(|error| panic!("{} {}: {error}", spec.id, artifact.file));
                let record = outcome.installed;
                assert_eq!(record.version, spec.version, "{} version", spec.id);
                assert_eq!(
                    record.digest, artifact.sha256,
                    "{} digest (the installer verified the artifact)",
                    spec.id
                );
                assert!(
                    record.program.is_file(),
                    "{} program must exist: {}",
                    spec.id,
                    record.program.display()
                );
                // The installed program really runs (the installer's own version probe already did
                // this for archives; CodeLLDB 1.12.3 has no `--version`, so `--help` is the
                // fallback the registry's own help-flag probe uses).
                let (mut ok, mut text) = output_of(&record.program, &["--version"], &[]).await;
                if !ok {
                    let help = output_of(&record.program, &["--help"], &[]).await;
                    ok = help.0;
                    text = help.1;
                }
                assert!(
                    ok,
                    "{} neither --version nor --help succeeded: {text}",
                    spec.id
                );
                let first_line = text.lines().find(|line| !line.trim().is_empty());
                println!(
                    "INSTALLED {} {} sha256={} root={} program={} version-line={:?}",
                    spec.id,
                    record.version,
                    record.digest,
                    record.root.display(),
                    record.program.display(),
                    first_line
                );
                installed.push((spec.id.clone(), record.root.clone()));
                checked += 1;
            }
            "pip" => {
                let pip = spec.pip.as_ref().expect("pip spec");
                let outcome = installer
                    .install_pip(spec, pip, &|_, _| {})
                    .await
                    .unwrap_or_else(|error| panic!("{}: {error}", spec.id));
                let record = outcome.installed;
                assert_eq!(record.version, spec.version, "{} version", spec.id);
                assert_eq!(record.digest, pip.wheel_sha256, "{} digest", spec.id);
                let record_json: serde_json::Value = serde_json::from_str(
                    &std::fs::read_to_string(record.root.join(INSTALL_RECORD_FILE))
                        .expect("installed record"),
                )
                .expect("record json");
                let env = record_json["env"].as_object().expect("record env");
                let pythonpath = env
                    .get("PYTHONPATH")
                    .and_then(|value| value.as_str())
                    .expect("PYTHONPATH in the pip record");
                assert!(
                    Path::new(pythonpath).is_dir(),
                    "the recorded PYTHONPATH must exist after the commit: {pythonpath}"
                );
                let pairs = vec![("PYTHONPATH".to_string(), pythonpath.to_string())];
                let (ok, text) = output_of(
                    &record.program,
                    &["-c", "import debugpy; print(debugpy.__version__)"],
                    &pairs,
                )
                .await;
                assert!(ok, "{} import failed: {text}", spec.id);
                assert!(
                    text.contains(&spec.version),
                    "{} must report version {}: {text}",
                    spec.id,
                    spec.version
                );
                println!(
                    "INSTALLED {} {} sha256={} root={} program={} pythonpath={}",
                    spec.id,
                    record.version,
                    record.digest,
                    record.root.display(),
                    record.program.display(),
                    pythonpath
                );
                installed.push((spec.id.clone(), record.root.clone()));
                checked += 1;
            }
            "detect_only" => println!(
                "SKIP {}: detection-only ({})",
                spec.id,
                spec.reason.as_deref().unwrap_or("no reason")
            ),
            other => panic!("{}: unknown manifest kind {other}", spec.id),
        }
    }
    assert!(
        checked >= 4,
        "the four installable adapters must be installed and probed on a supported host"
    );
    // Every adapter the engine can read must be visible through the shell's reader too.
    for (id, expected_root) in &installed {
        let seen = installer
            .installed(id)
            .unwrap_or_else(|| panic!("{id} is not readable through the installed() reader"));
        assert_eq!(&seen.root, expected_root, "{id} root");
    }
    println!("INSTALL_ROOT={}", root.display());
}
