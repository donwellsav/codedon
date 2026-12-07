//! The code-lens **debug** mapping (docs/gaps-code-lens-debug.md).
//!
//! rust-analyzer's `⚙ Debug` lens is a client-side `rust-analyzer.debugSingle` command whose one
//! argument is the same cargo `Runnable` a Run lens carries (verified against 1.99.0). This module
//! turns that argument into a *bounded build plan* (the pure part lives in
//! `codedon_lsp::debug_plan`) and, in [`crate::services`], runs the build and starts a real DAP
//! session against the executable cargo reports.
//!
//! Two decisions are deliberately made here, pure and unit-tested, so the wire path stays small:
//!
//! 1. **Which adapter**: a Rust executable is debugged by CodeLLDB or lldb-dap (both register
//!    `rust` as a language in `codedon_dap::detect::ADAPTERS`). A host without either is a typed
//!    refusal (`dap_adapter_not_found`), never a guessed debugger. The installed `debugpy` adapter is
//!    Python-only and cannot debug a Rust test binary; the selection is by language, not by a
//!    hard-coded editor preference.
//! 2. **Which executable**: exactly one compiled artifact from cargo's `--message-format=json`
//!    stream becomes the DAP `program` (the same rule as the rust-analyzer VS Code extension's
//!    `Cargo.artifactSpec`). Zero or several candidates is a typed refusal, never "pick the first".

use std::path::{Path, PathBuf};
use std::time::Duration;

use codedon_api::DapAdapterInfo;
use serde_json::Value;

/// The DAP adapters that can debug a Rust executable, in preference order.
///
/// Both ids register `rust` in the DAP crate's adapter registry; the order mirrors the CodeLLDB-first
/// order the rust-analyzer VS Code extension uses when no engine is configured.
pub const RUST_DEBUG_ADAPTERS: &[&str] = &["codelldb", "lldb-dap"];

/// The bounded wall-clock budget for the cargo build in front of a debug launch.
pub const DEBUG_BUILD_TIMEOUT: Duration = Duration::from_secs(180);

/// The combined stdout/stderr cap of that build. A build that prints more is refused rather than
/// holding an unbounded compiler log in engine memory.
pub const MAX_DEBUG_BUILD_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

/// Why the debug build produced no single debuggable executable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugTargetRefusal {
    /// Cargo reported no executable artifact (the runnable was a lib-only or check-like shape).
    NoArtifact,
    /// Cargo reported more than one candidate; a debug launch needs exactly one.
    Ambiguous {
        /// How many candidates the stream carried.
        candidates: usize,
    },
    /// The durable job's bounded log was truncated, so the artifact set cannot be proven from the
    /// retained bytes: the build is refused rather than guessing which executable cargo reported.
    OutputTruncated,
}

impl DebugTargetRefusal {
    /// The stable refusal token (the engine reports it as the typed command refusal reason).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoArtifact => "debug_target_unresolved",
            Self::Ambiguous { .. } => "debug_target_ambiguous",
            Self::OutputTruncated => "debug_build_output_too_large",
        }
    }
}

/// One compiled artifact reported by cargo's JSON message stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledArtifact {
    /// The executable path cargo reported (absolute).
    pub executable: PathBuf,
    /// True when cargo compiled the artifact with `--test` (the debuggee of a test runnable).
    pub test: bool,
}

/// Parse cargo's `--message-format=json` stdout into the compiled artifacts a debug launch may use.
///
/// The rule is the rust-analyzer VS Code extension's (`Cargo.getArtifacts`): a `compiler-artifact`
/// with an `executable` counts when it is a binary and not a build script, or when cargo compiled it
/// as a test. Non-JSON lines (cargo can print warnings before the JSON stream in some configurations)
/// are skipped; they are not an error by themselves — the artifact count is the honest signal.
#[must_use]
pub fn compiled_artifacts(stdout: &str) -> Vec<CompiledArtifact> {
    let mut artifacts = Vec::new();
    for line in stdout.lines() {
        let Ok(message) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if message.get("reason").and_then(Value::as_str) != Some("compiler-artifact") {
            continue;
        }
        let Some(executable) = message.get("executable").and_then(Value::as_str) else {
            continue;
        };
        if executable.is_empty() {
            continue;
        }
        let target = message.get("target");
        let crate_types = string_values(target.and_then(|target| target.get("crate_types")));
        let kinds = string_values(target.and_then(|target| target.get("kind")));
        let is_test = message
            .pointer("/profile/test")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let is_binary = crate_types.iter().any(|kind| kind == "bin");
        let is_build_script = kinds.iter().any(|kind| kind == "custom-build");
        if !((is_binary && !is_build_script) || is_test) {
            continue;
        }
        artifacts.push(CompiledArtifact {
            executable: PathBuf::from(executable),
            test: is_test,
        });
    }
    artifacts
}

fn string_values(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Pick the single executable a debug launch targets.
///
/// `wants_test` is true for a test/bench runnable: the build stream can also carry the test
/// harness's `bin` artifact, so only `profile.test` artifacts count (the rust-analyzer extension
/// applies the same filter). A runnable that yields zero or several candidates is refused.
pub fn executable_from_build(
    stdout: &str,
    wants_test: bool,
) -> Result<PathBuf, DebugTargetRefusal> {
    let candidates: Vec<PathBuf> = compiled_artifacts(stdout)
        .into_iter()
        .filter(|artifact| !wants_test || artifact.test)
        .map(|artifact| artifact.executable)
        .collect();
    match candidates.len() {
        0 => Err(DebugTargetRefusal::NoArtifact),
        1 => Ok(candidates.into_iter().next().unwrap_or_default()),
        candidates => Err(DebugTargetRefusal::Ambiguous { candidates }),
    }
}

/// Parse cargo's `--message-format=json` stream out of a **durable job log**.
///
/// The B3 runner writes both child streams into one file, each line prefixed with
/// `[stdout] ` / `[stderr] ` (`codedon_jobs::log::Stream::prefix`), and truncates the oldest bytes
/// when the log cap is crossed. `--message-format=json` puts the artifact stream on stdout, so this
/// keeps exactly those lines (prefix stripped) and hands them to [`compiled_artifacts`]; a caller
/// that sees a truncated log must not trust the retained subset as the complete artifact set.
#[must_use]
pub fn job_log_stdout(log: &str) -> String {
    let mut stdout = String::new();
    for line in log.lines() {
        if let Some(rest) = line.strip_prefix("[stdout] ") {
            stdout.push_str(rest);
            stdout.push('\n');
        }
    }
    stdout
}

/// Pick the single executable a settled **debug job's** log reports.
///
/// A truncated log dropped the oldest artifact lines, so "zero or one candidate in the retained
/// tail" cannot prove the whole build: that is a typed [`DebugTargetRefusal::OutputTruncated`]
/// (the same `debug_build_output_too_large` token the synchronous build used for an oversized
/// capture), never a guess at the debuggee.
pub fn executable_from_job_log(
    log: &str,
    truncated: bool,
    wants_test: bool,
) -> Result<PathBuf, DebugTargetRefusal> {
    if truncated {
        return Err(DebugTargetRefusal::OutputTruncated);
    }
    executable_from_build(&job_log_stdout(log), wants_test)
}

/// Pick the detected adapter that can debug a Rust executable.
///
/// The selection follows [`RUST_DEBUG_ADAPTERS`] (CodeLLDB, then lldb-dap) and accepts only an
/// adapter the detector reports as spawnable. `None` is the typed "no adapter installed" answer;
/// the caller reports it as `dap_adapter_not_found`, never as a silent no-op.
#[must_use]
pub fn select_adapter(adapters: &[DapAdapterInfo]) -> Option<&DapAdapterInfo> {
    RUST_DEBUG_ADAPTERS
        .iter()
        .find_map(|id| adapters.iter().find(|row| row.id == *id && row.available))
}

/// The DAP `launch` configuration for one built Rust executable (the CodeLLDB/lldb-dap shape).
///
/// Only facts the engine validated are placed here: the program is a compiled artifact inside the
/// trusted workspace, `args` are the runnable's bounded `executableArgs`, `cwd` is the workspace
/// root and `env` is the allow-listed toolchain environment from the runnable.
#[must_use]
pub fn launch_config(
    label: &str,
    program: &Path,
    args: &[String],
    cwd: &Path,
    environment: &std::collections::BTreeMap<String, String>,
) -> Value {
    let mut config = serde_json::json!({
        "name": label,
        "request": "launch",
        "program": program.to_string_lossy(),
        "args": args,
        "cwd": cwd.to_string_lossy(),
        "sourceLanguages": ["rust"],
    });
    if !environment.is_empty() {
        config["env"] = serde_json::to_value(environment).unwrap_or(Value::Null);
    }
    config
}

/// Resolve a compiled executable and prove it is inside the trusted workspace.
///
/// The DAP configuration validator checks `cwd`, not `program`; a server must not be able to point
/// the debugger at an arbitrary executable. Both paths are canonicalised (the program exists after
/// the build), so symlink/`..` escapes are refused too.
#[must_use]
pub fn program_inside_workspace(root: &Path, program: &Path) -> Option<PathBuf> {
    let program = program.canonicalize().ok()?;
    let root = root.canonicalize().ok()?;
    program.starts_with(&root).then_some(program)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(id: &str, available: bool) -> DapAdapterInfo {
        DapAdapterInfo {
            id: id.to_string(),
            label: id.to_string(),
            languages: vec!["rust".to_string()],
            available,
            path: Some(format!("/tools/{id}")),
            version: Some("1.0.0".to_string()),
            source: Some("path".to_string()),
            reason: (!available).then(|| "not_installed".to_string()),
            install_hint: format!("install {id}"),
            licence: "MIT".to_string(),
            transport: "stdio".to_string(),
            digest: None,
        }
    }

    fn artifact(executable: &str, test: bool, crate_types: &[&str], kinds: &[&str]) -> String {
        serde_json::json!({
            "reason": "compiler-artifact",
            "executable": executable,
            "target": { "crate_types": crate_types, "kind": kinds, "name": "probe" },
            "profile": { "test": test },
        })
        .to_string()
    }

    #[test]
    fn the_registry_really_registers_both_rust_debug_adapters() {
        for id in RUST_DEBUG_ADAPTERS {
            let descriptor = codedon_dap::detect::descriptor(id)
                .unwrap_or_else(|| panic!("{id} is a registry adapter"));
            assert!(
                descriptor.languages.contains(&"rust"),
                "{id} must debug Rust: {:?}",
                descriptor.languages
            );
        }
    }

    #[test]
    fn adapter_selection_prefers_a_detected_codelldb_then_lldb_dap() {
        // lldb-dap present but CodeLLDB absent: lldb-dap is the honest choice.
        let only_lldb = vec![adapter("python", true), adapter("lldb-dap", true)];
        assert_eq!(
            select_adapter(&only_lldb).map(|row| row.id.as_str()),
            Some("lldb-dap")
        );
        // Both present: CodeLLDB wins (the preference order).
        let both = vec![adapter("lldb-dap", true), adapter("codelldb", true)];
        assert_eq!(
            select_adapter(&both).map(|row| row.id.as_str()),
            Some("codelldb")
        );
        // Neither present: a typed `None` (the caller refuses `dap_adapter_not_found`); a detected
        // debugpy cannot debug Rust and is never chosen.
        let none = vec![adapter("debugpy", true), adapter("lldb-dap", false)];
        assert!(select_adapter(&none).is_none());
    }

    #[test]
    fn a_test_build_resolves_the_test_artifact_not_the_harness_bin() {
        let stdout = [
            artifact(
                r"C:\work\target\debug\deps\probe-harness.exe",
                false,
                &["bin"],
                &["bin"],
            ),
            artifact(
                r"C:\work\target\debug\deps\probe-abc123.exe",
                true,
                &["lib"],
                &["lib"],
            ),
            artifact(
                r"C:\work\target\debug\build\probe-script.exe",
                false,
                &["bin"],
                &["custom-build"],
            ),
            "warning: something cargo printed before the JSON stream".to_string(),
        ]
        .join("\n");
        let program = executable_from_build(&stdout, true).expect("one test artifact");
        assert_eq!(
            program,
            PathBuf::from(r"C:\work\target\debug\deps\probe-abc123.exe")
        );
        // A binary runnable is built by `cargo build`, whose stream carries one binary artifact (no
        // test-profile artifacts, because a plain build does not compile the test harness).
        let build_stdout = artifact(r"C:\work\target\debug\probe.exe", false, &["bin"], &["bin"]);
        assert_eq!(
            executable_from_build(&build_stdout, false).expect("one bin artifact"),
            PathBuf::from(r"C:\work\target\debug\probe.exe")
        );
    }

    #[test]
    fn a_durable_job_log_resolves_the_same_artifact_through_its_stream_prefixes() {
        let stdout = artifact(
            r"C:\work\target\debug\deps\probe-abc123.exe",
            true,
            &["lib"],
            &["lib"],
        );
        let stderr = "warning: unused import";
        // The runner's log format: one prefix per line, both streams interleaved.
        let log = format!("[stderr] {stderr}\n[stdout] {stdout}\n[stderr] done\n");
        assert_eq!(job_log_stdout(&log), format!("{stdout}\n"));
        assert_eq!(
            executable_from_job_log(&log, false, true).expect("one test artifact"),
            PathBuf::from(r"C:\work\target\debug\deps\probe-abc123.exe")
        );
    }

    #[test]
    fn a_truncated_job_log_refuses_rather_than_guessing_the_debuggee() {
        // Even a log whose retained tail names exactly one artifact is refused: the dropped head
        // may have named another one.
        let log = format!(
            "[stdout] {}\n",
            artifact(r"C:\work\a.exe", true, &["lib"], &["lib"])
        );
        assert_eq!(
            executable_from_job_log(&log, true, true).expect_err("truncated"),
            DebugTargetRefusal::OutputTruncated
        );
        assert_eq!(
            DebugTargetRefusal::OutputTruncated.as_str(),
            "debug_build_output_too_large"
        );
        // A non-truncated log with no artifact keeps the existing zero-candidate refusal.
        assert_eq!(
            executable_from_job_log("[stderr] error\n", false, true).expect_err("no artifact"),
            DebugTargetRefusal::NoArtifact
        );
    }

    #[test]
    fn zero_or_several_artifacts_is_a_typed_refusal() {
        assert_eq!(
            executable_from_build("", true).expect_err("no artifact"),
            DebugTargetRefusal::NoArtifact
        );
        let two = [
            artifact(r"C:\work\a.exe", true, &["lib"], &["lib"]),
            artifact(r"C:\work\b.exe", true, &["lib"], &["lib"]),
        ]
        .join("\n");
        assert_eq!(
            executable_from_build(&two, true).expect_err("several"),
            DebugTargetRefusal::Ambiguous { candidates: 2 }
        );
        assert_eq!(
            DebugTargetRefusal::NoArtifact.as_str(),
            "debug_target_unresolved"
        );
        assert_eq!(
            DebugTargetRefusal::Ambiguous { candidates: 2 }.as_str(),
            "debug_target_ambiguous"
        );
    }

    #[test]
    fn the_launch_configuration_names_the_built_program_in_the_workspace() {
        let mut environment = std::collections::BTreeMap::new();
        environment.insert("RUSTC_TOOLCHAIN".to_string(), "/rust".to_string());
        let config = launch_config(
            "test probe::adds",
            Path::new("C:\\work\\target\\debug\\deps\\probe.exe"),
            &["probe::adds".to_string(), "--exact".to_string()],
            Path::new("C:\\work"),
            &environment,
        );
        assert_eq!(config["request"], "launch");
        assert_eq!(config["name"], "test probe::adds");
        assert_eq!(
            config["program"],
            "C:\\work\\target\\debug\\deps\\probe.exe"
        );
        assert_eq!(config["args"][0], "probe::adds");
        assert_eq!(config["args"][1], "--exact");
        assert_eq!(config["cwd"], "C:\\work");
        assert_eq!(config["sourceLanguages"][0], "rust");
        assert_eq!(config["env"]["RUSTC_TOOLCHAIN"], "/rust");
    }

    #[test]
    fn a_program_outside_the_workspace_root_is_refused() {
        let root = tempfile::TempDir::new().expect("root");
        let outside = tempfile::TempDir::new().expect("outside");
        let inside_program = root.path().join("probe.exe");
        std::fs::write(&inside_program, b"binary").expect("write inside");
        let outside_program = outside.path().join("probe.exe");
        std::fs::write(&outside_program, b"binary").expect("write outside");
        assert_eq!(
            program_inside_workspace(root.path(), &inside_program),
            Some(inside_program.canonicalize().expect("canonical"))
        );
        assert!(program_inside_workspace(root.path(), &outside_program).is_none());
    }
}
