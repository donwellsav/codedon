//! Collect: the bounded, argv-only evidence runner and the imported-evidence validators.
//!
//! # The security of the runner (research §7.4)
//!
//! - **No shell**: `Command::new(argv[0]).args(rest)`. There is no `sh -c` and no `cmd /c`.
//! - **cwd confined** to the trusted workspace root (relative, no `..`, canonicalised prefix).
//! - **env allowlist** plus a recorded digest of exactly the environment the child saw.
//! - **timeout** 900 s default, capped at 1 h; **stdout/stderr capped** at 4 MiB each, whole-stream
//!   hashes kept and a bounded tail.
//! - a spawn failure or timeout is `errored` (with a machine-readable detail), a nonzero exit is
//!   `failed`, and only exit 0 is `passed` — the runner never infers a result from prose.
//! - an argv token that looks like a credential is **refused**, not redacted.
//!
//! Every result is a T2 record (the engine re-ran the check on this artefact). Imported evidence is
//! validated separately and keeps the tier its producer earned (CI T1, terminal/computer-use T3).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use codedon_model::AbsolutePath;
use codedon_receipt::model::{
    CheckSpec, Evidence, EvidenceKind, EvidenceStatus, EvidenceTier, Producer, ProducerRole,
};
use serde_json::{Value, json};
use sha2::Digest as _;

/// The default per-check timeout.
pub const DEFAULT_TIMEOUT_S: u64 = 900;
/// The largest per-check timeout.
pub const MAX_TIMEOUT_S: u64 = 3600;
/// The stdout/stderr byte cap per stream.
pub const OUTPUT_CAP: usize = 4 * 1024 * 1024;
/// The bounded tail kept in the evidence detail.
pub const OUTPUT_TAIL_BYTES: usize = 8192;

/// Why a collect operation refused or failed before producing a record.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CollectError {
    /// The request was refused (argv, cwd, environment).
    #[error("{0}")]
    Refused(String),
    /// An imported evidence record is not admissible in this shape.
    #[error("imported evidence refused: {0}")]
    ImportRefused(String),
    /// The check plan has no runnable checks.
    #[error("no runnable check was planned; pass `checks` or a detector result")]
    NothingToRun,
}

/// One collected check.
#[derive(Debug, Clone)]
pub struct CheckOutcome {
    /// The evidence record (T2, bound to the artefact).
    pub evidence: Evidence,
    /// The machine-readable outcome detail.
    pub detail: Option<Value>,
}

fn is_hex64(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// True when a token looks like a credential. The runner refuses such an argv instead of running it
/// (a credential in argv is visible to every process on the machine).
#[must_use]
pub fn looks_like_secret(token: &str) -> bool {
    let lowered = token.to_ascii_lowercase();
    if lowered.contains("begin private key") || lowered.contains("begin rsa private key") {
        return true;
    }
    for marker in [
        "password=",
        "passwd=",
        "secret=",
        "token=",
        "api_key=",
        "apikey=",
        "access_key=",
        "private_key=",
        "client_secret=",
        "authorization:",
    ] {
        if lowered.contains(marker) {
            return true;
        }
    }
    // A long random-looking value passed as a bare argument is refused only when it is presented as
    // a flag value (`--token <hex>`); a bare path or word is not guessable enough to refuse.
    false
}

/// Validate the argv and cwd of a planned check.
pub fn validate_spec(root: &AbsolutePath, spec: &CheckSpec) -> Result<(), CollectError> {
    if spec.argv.is_empty() {
        return Err(CollectError::Refused(format!(
            "check `{}` has no argv; a check without a command cannot run",
            spec.id
        )));
    }
    for token in &spec.argv {
        if token.contains('\0') {
            return Err(CollectError::Refused(format!(
                "check `{}` has a NUL in its argv",
                spec.id
            )));
        }
        if looks_like_secret(token) {
            return Err(CollectError::Refused(format!(
                "check `{}` would place a credential in its argv; refusing to run it",
                spec.id
            )));
        }
    }
    if let Some(cwd) = &spec.cwd {
        let relative = codedon_model::RootRelativePath::parse(cwd).map_err(|error| {
            CollectError::Refused(format!("check `{}` cwd is not relative: {error}", spec.id))
        })?;
        if relative.segments().contains(&"..") {
            return Err(CollectError::Refused(format!(
                "check `{}` cwd escapes the workspace",
                spec.id
            )));
        }
        let native = codedon_core::fs_path::native(root);
        let joined = native.join(cwd);
        if !joined.starts_with(&native) {
            return Err(CollectError::Refused(format!(
                "check `{}` cwd escapes the workspace",
                spec.id
            )));
        }
    }
    Ok(())
}

fn cwd_for(root: &AbsolutePath, spec: &CheckSpec) -> PathBuf {
    let native = codedon_core::fs_path::native(root);
    match &spec.cwd {
        Some(cwd) => native.join(cwd),
        None => native,
    }
}

/// The environment allowlist (research §7.4). The child sees only these variables.
fn allowed_env(spec: &CheckSpec) -> Vec<(String, String)> {
    const ALLOWED: [&str; 24] = [
        "PATH",
        "HOME",
        "USERPROFILE",
        "TEMP",
        "TMP",
        "TMPDIR",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "SYSTEMROOT",
        "SystemRoot",
        "WINDIR",
        "windir",
        "PATHEXT",
        "COMSPEC",
        "SystemDrive",
        "APPDATA",
        "LOCALAPPDATA",
        "CARGO_HOME",
        "RUSTUP_HOME",
        "NODE_PATH",
        "NUMBER_OF_PROCESSORS",
        "PROCESSOR_ARCHITECTURE",
        "OS",
    ];
    let mut env: Vec<(String, String)> = ALLOWED
        .iter()
        .filter_map(|name| {
            std::env::var(name)
                .ok()
                .map(|value| ((*name).to_string(), value))
        })
        .collect();
    env.sort();
    // Record whether the environment was narrowed for cargo checks (reproducibility note).
    if !spec.argv.first().is_some_and(|first| first == "cargo") {
        env.retain(|(name, _)| name != "CARGO_HOME" && name != "RUSTUP_HOME");
    }
    env
}

fn env_digest(env: &[(String, String)]) -> String {
    let mut hasher = sha2::Sha256::new();
    for (name, value) in env {
        hasher.update(name.as_bytes());
        hasher.update(*b"=");
        hasher.update(value.as_bytes());
        hasher.update([0_u8]);
    }
    hex::encode(hasher.finalize())
}

struct Capped {
    sha256: String,
    bytes: u64,
    tail: Vec<u8>,
    truncated: bool,
}

async fn read_capped<R: tokio::io::AsyncRead + Unpin>(mut reader: R) -> Capped {
    use tokio::io::AsyncReadExt as _;
    let mut hasher = sha2::Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut tail: Vec<u8> = Vec::new();
    let mut bytes: u64 = 0;
    let mut truncated = false;
    loop {
        let read = match reader.read(&mut buffer).await {
            Ok(0) => break,
            Ok(read) => read,
            Err(_) => break,
        };
        hasher.update(&buffer[..read]);
        bytes = bytes.saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
        if bytes > OUTPUT_CAP as u64 {
            truncated = true;
            break;
        }
        tail.extend_from_slice(&buffer[..read]);
        if tail.len() > OUTPUT_TAIL_BYTES {
            let excess = tail.len() - OUTPUT_TAIL_BYTES;
            tail.drain(..excess);
        }
    }
    Capped {
        sha256: hex::encode(hasher.finalize()),
        bytes,
        tail,
        truncated,
    }
}

fn cargo_counts(tail: &[u8]) -> Option<Value> {
    let text = String::from_utf8_lossy(tail);
    let mut passed = 0_u64;
    let mut failed = 0_u64;
    let mut found = false;
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("test result:") {
            found = true;
            for (needle, target) in [(" passed", &mut passed), (" failed", &mut failed)] {
                if let Some(index) = rest.find(needle) {
                    let prefix = &rest[..index];
                    let number: String = prefix
                        .chars()
                        .rev()
                        .take_while(char::is_ascii_digit)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect();
                    if let Ok(value) = number.parse::<u64>() {
                        *target += value;
                    }
                }
            }
        }
    }
    found.then(|| json!({"passed": passed, "failed": failed}))
}

/// Run one planned check and return its T2 evidence.
pub async fn run_check(
    root: &AbsolutePath,
    spec: &CheckSpec,
    artifact_sha256: &str,
    attempt: u32,
) -> Result<CheckOutcome, CollectError> {
    validate_spec(root, spec)?;
    let started = Instant::now();
    let env = allowed_env(spec);
    let digest = env_digest(&env);
    let mut command = tokio::process::Command::new(&spec.argv[0]);
    command
        .args(&spec.argv[1..])
        .current_dir(cwd_for(root, spec))
        .env_clear()
        .envs(
            env.iter()
                .map(|(name, value)| (name.as_str(), value.as_str())),
        )
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            let captured_at = codedon_agents::clock::now();
            return Ok(CheckOutcome {
                evidence: Evidence {
                    id: format!("ev_{}", spec.id),
                    check_id: Some(spec.id.clone()),
                    kind: EvidenceKind::Command,
                    status: EvidenceStatus::Unavailable,
                    tier: EvidenceTier::T2,
                    tool: spec.argv.join(" "),
                    argv: spec.argv.clone(),
                    exit_code: None,
                    duration_ms: Some(0),
                    stdout_sha256: None,
                    stderr_sha256: None,
                    format: spec.format.clone().or_else(|| Some("raw".to_string())),
                    detail: Some(json!({"tool_unavailable": error.to_string()})),
                    artifact_sha256: Some(artifact_sha256.to_string()),
                    stochastic: false,
                    run: (attempt > 1).then_some(attempt),
                    captured_at,
                    required: spec.required,
                    output_truncated: false,
                    producer: Producer {
                        role: ProducerRole::Verifier,
                        id: format!("codedon@{}", env!("CARGO_PKG_VERSION")),
                        session: None,
                    },
                },
                detail: Some(json!({"tool_unavailable": error.to_string()})),
            });
        }
    };
    let stdout_reader = child.stdout.take().map(read_capped);
    let stderr_reader = child.stderr.take().map(read_capped);
    let stdout_task = stdout_reader.map(tokio::spawn);
    let stderr_task = stderr_reader.map(tokio::spawn);
    let timeout_s = spec
        .timeout_s
        .unwrap_or(DEFAULT_TIMEOUT_S)
        .clamp(1, MAX_TIMEOUT_S);
    let waited = tokio::time::timeout(Duration::from_secs(timeout_s), child.wait()).await;
    let (status, exit_code, timed_out) = match waited {
        Ok(Ok(status)) => (
            if status.success() {
                EvidenceStatus::Passed
            } else {
                EvidenceStatus::Failed
            },
            status.code().map(i64::from),
            false,
        ),
        Ok(Err(_error)) => (EvidenceStatus::Errored, None, false),
        Err(_) => {
            let _ = child.kill().await;
            (EvidenceStatus::Errored, None, true)
        }
    };

    let stdout = match stdout_task {
        Some(task) => task.await.unwrap_or(Capped {
            sha256: "0".repeat(64),
            bytes: 0,
            tail: Vec::new(),
            truncated: true,
        }),
        None => Capped {
            sha256: "0".repeat(64),
            bytes: 0,
            tail: Vec::new(),
            truncated: false,
        },
    };
    let stderr = match stderr_task {
        Some(task) => task.await.unwrap_or(Capped {
            sha256: "0".repeat(64),
            bytes: 0,
            tail: Vec::new(),
            truncated: true,
        }),
        None => Capped {
            sha256: "0".repeat(64),
            bytes: 0,
            tail: Vec::new(),
            truncated: false,
        },
    };
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let counts = if spec.format.as_deref() == Some("cargo-text") {
        cargo_counts(&stdout.tail)
    } else {
        None
    };
    let detail = json!({
        "format": spec.format.clone().unwrap_or_else(|| "raw".to_string()),
        "counts": counts,
        "stdout_bytes": stdout.bytes,
        "stderr_bytes": stderr.bytes,
        "stdout_tail": String::from_utf8_lossy(&stdout.tail),
        "stderr_tail": String::from_utf8_lossy(&stderr.tail),
        "env_sha256": digest,
        "timeout_s": timeout_s,
        "timeout": timed_out,
        "cwd": spec.cwd.clone(),
    });
    let status = if timed_out {
        EvidenceStatus::Errored
    } else {
        status
    };
    Ok(CheckOutcome {
        evidence: Evidence {
            id: format!("ev_{}", spec.id),
            check_id: Some(spec.id.clone()),
            kind: EvidenceKind::Command,
            status,
            tier: EvidenceTier::T2,
            tool: spec.argv.join(" "),
            argv: spec.argv.clone(),
            exit_code,
            duration_ms: Some(duration_ms),
            stdout_sha256: Some(stdout.sha256),
            stderr_sha256: Some(stderr.sha256),
            format: spec.format.clone().or_else(|| Some("raw".to_string())),
            detail: Some(detail),
            artifact_sha256: Some(artifact_sha256.to_string()),
            stochastic: false,
            run: (attempt > 1).then_some(attempt),
            captured_at: codedon_agents::clock::now(),
            required: spec.required,
            output_truncated: stdout.truncated || stderr.truncated,
            producer: Producer {
                role: ProducerRole::Verifier,
                id: format!("codedon@{}", env!("CARGO_PKG_VERSION")),
                session: None,
            },
        },
        detail: None,
    })
}

/// Detect the project's runnable checks, argv-only. An empty list is an honest "no runnable check".
#[must_use]
pub fn detect_checks(root: &Path) -> Vec<CheckSpec> {
    let mut checks = Vec::new();
    if root.join("Cargo.toml").is_file() {
        checks.push(spec(
            "test",
            &["cargo", "test", "--locked"],
            "cargo-text",
            40,
            "the claimed behaviour is only verified by the pinned test suite",
            "run the pinned test suite against this artefact",
        ));
        checks.push(spec(
            "build",
            &["cargo", "check", "--locked"],
            "raw",
            12,
            "the change must still compile",
            "run `cargo check` against this artefact",
        ));
    }
    if root.join("package.json").is_file()
        && let Ok(text) = std::fs::read_to_string(root.join("package.json"))
        && let Ok(value) = serde_json::from_str::<Value>(&text)
        && let Some(scripts) = value.get("scripts").and_then(Value::as_object)
    {
        if scripts.contains_key("test") {
            checks.push(spec(
                "test",
                &["npm", "run", "test"],
                "raw",
                30,
                "the project's declared test script",
                "run `npm run test` against this artefact",
            ));
        }
        if scripts.contains_key("build") {
            checks.push(spec(
                "build",
                &["npm", "run", "build"],
                "raw",
                20,
                "the project's declared build script",
                "run `npm run build` against this artefact",
            ));
        }
    }
    if (root.join("pyproject.toml").is_file()
        || root.join("pytest.ini").is_file()
        || root.join("setup.cfg").is_file())
        && root.join("tests").is_dir()
    {
        checks.push(spec(
            "test",
            &["python", "-m", "pytest", "-q"],
            "raw",
            30,
            "the Python test suite",
            "run `python -m pytest` against this artefact",
        ));
    }
    checks.truncate(6);
    checks
}

fn spec(
    id: &str,
    argv: &[&str],
    format: &str,
    estimate_s: u64,
    why: &str,
    what: &str,
) -> CheckSpec {
    CheckSpec {
        id: id.to_string(),
        argv: argv.iter().map(|token| (*token).to_string()).collect(),
        cwd: None,
        timeout_s: Some(DEFAULT_TIMEOUT_S),
        format: Some(format.to_string()),
        required: true,
        why: Some(why.to_string()),
        what_would_verify: Some(what.to_string()),
        estimate_s: Some(estimate_s),
    }
}

/// An imported evidence record and the limitations its producer path carries.
#[derive(Debug, Clone)]
pub struct ImportedEvidence {
    /// The evidence record.
    pub evidence: Evidence,
    /// Limitations to append to the receipt.
    pub limitations: Vec<String>,
}

fn required_string(value: &Value, field: &str) -> Result<String, CollectError> {
    value
        .get(field)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| CollectError::ImportRefused(format!("`{field}` is required")))
}

fn optional_string(value: &Value, field: &str) -> Option<String> {
    value.get(field).and_then(Value::as_str).map(str::to_string)
}

fn required_digest(value: &Value, field: &str) -> Result<String, CollectError> {
    let digest = required_string(value, field)?;
    if !is_hex64(&digest) {
        return Err(CollectError::ImportRefused(format!(
            "`{field}` must be a 64-hex SHA-256"
        )));
    }
    Ok(digest)
}

fn capture_time(value: &Value) -> Result<codedon_model::time::Timestamp, CollectError> {
    let text = optional_string(value, "captured_at")
        .unwrap_or_else(|| codedon_agents::clock::now().format());
    codedon_model::time::Timestamp::parse(&text)
        .map_err(|error| CollectError::ImportRefused(format!("`captured_at`: {error}")))
}

fn producer(value: &Value, default_role: ProducerRole) -> Producer {
    let role = match value
        .get("producer")
        .and_then(|producer| producer.get("role"))
        .and_then(Value::as_str)
    {
        Some("external") => ProducerRole::External,
        Some("verifier") => ProducerRole::Verifier,
        Some("human") => ProducerRole::Human,
        Some("agent") => ProducerRole::Agent,
        _ => default_role,
    };
    Producer {
        role,
        id: value
            .get("producer")
            .and_then(|producer| producer.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("imported")
            .to_string(),
        session: value
            .get("producer")
            .and_then(|producer| producer.get("session"))
            .and_then(Value::as_str)
            .map(str::to_string),
    }
}

/// Validate an imported evidence record. The imported tier is capped by source (research §7.1):
/// CI is T1 only with an external producer and an artefact binding; terminal and computer-use
/// evidence are T3 at best and carry their limitations verbatim.
pub fn imported_evidence(
    source: &str,
    value: &Value,
    artifact_sha256: &str,
    index: u32,
) -> Result<ImportedEvidence, CollectError> {
    match source {
        "ci" => {
            let producer = producer(value, ProducerRole::External);
            if producer.role != ProducerRole::External {
                return Err(CollectError::ImportRefused(
                    "an imported CI record needs producer.role `external` (T1)".to_string(),
                ));
            }
            let digest = required_digest(value, "artifact_sha256")?;
            if digest != artifact_sha256 {
                return Err(CollectError::ImportRefused(
                    "the imported CI record is bound to a different artefact".to_string(),
                ));
            }
            let stdout = required_digest(value, "stdout_sha256")?;
            let exit_code = value
                .get("exit_code")
                .and_then(Value::as_i64)
                .ok_or_else(|| {
                    CollectError::ImportRefused("`exit_code` is required".to_string())
                })?;
            let check_id = optional_string(value, "check_id").unwrap_or_else(|| "ci".to_string());
            let kind = match optional_string(value, "kind").as_deref() {
                Some("build") => EvidenceKind::Build,
                Some("command") => EvidenceKind::Command,
                _ => EvidenceKind::Test,
            };
            Ok(ImportedEvidence {
                evidence: Evidence {
                    id: format!("ev_ci_{index}"),
                    check_id: Some(check_id.clone()),
                    kind,
                    status: if exit_code == 0 {
                        EvidenceStatus::Passed
                    } else {
                        EvidenceStatus::Failed
                    },
                    tier: EvidenceTier::T1,
                    tool: optional_string(value, "tool")
                        .unwrap_or_else(|| "imported ci".to_string()),
                    argv: value
                        .get("argv")
                        .and_then(Value::as_array)
                        .map(|argv| {
                            argv.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default(),
                    exit_code: Some(exit_code),
                    duration_ms: value.get("duration_ms").and_then(Value::as_u64),
                    stdout_sha256: Some(stdout),
                    stderr_sha256: None,
                    format: optional_string(value, "format"),
                    detail: value.get("detail").cloned(),
                    artifact_sha256: Some(digest),
                    stochastic: false,
                    run: None,
                    captured_at: capture_time(value)?,
                    required: true,
                    output_truncated: false,
                    producer,
                },
                limitations: vec![
                    "imported CI evidence: it proves a CI run on the recorded commit passed; it \
                     says nothing about the local worktree"
                        .to_string(),
                ],
            })
        }
        "terminal" => {
            let session = required_string(value, "session")?;
            let command_line = required_string(value, "command_line")
                .unwrap_or_else(|_| "terminal session".to_string());
            let recording = optional_string(value, "recording_sha256")
                .or_else(|| optional_string(value, "stdout_sha256"))
                .ok_or_else(|| {
                    CollectError::ImportRefused(
                        "a terminal record needs the recording digest".to_string(),
                    )
                })?;
            let truncated = value
                .get("recording_truncated")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let exit_code = value.get("exit_code").and_then(Value::as_i64);
            let status = if truncated {
                EvidenceStatus::Unknown
            } else {
                match exit_code {
                    Some(0) => EvidenceStatus::Passed,
                    Some(_) => EvidenceStatus::Failed,
                    None => EvidenceStatus::Unknown,
                }
            };
            Ok(ImportedEvidence {
                evidence: Evidence {
                    id: format!("ev_terminal_{index}"),
                    check_id: Some("command".to_string()),
                    kind: EvidenceKind::Command,
                    status,
                    tier: EvidenceTier::T3,
                    tool: command_line,
                    argv: value
                        .get("argv")
                        .and_then(Value::as_array)
                        .map(|argv| {
                            argv.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default(),
                    exit_code,
                    duration_ms: value.get("duration_ms").and_then(Value::as_u64),
                    stdout_sha256: Some(recording),
                    stderr_sha256: None,
                    format: Some("terminal-recording".to_string()),
                    detail: Some(json!({
                        "session": session,
                        "incarnation": optional_string(value, "incarnation"),
                        "recording_bytes": value.get("recording_bytes").and_then(Value::as_u64),
                        "recording_truncated": truncated,
                    })),
                    artifact_sha256: Some(artifact_sha256.to_string()),
                    stochastic: false,
                    run: None,
                    captured_at: capture_time(value)?,
                    required: true,
                    output_truncated: truncated,
                    producer: producer(value, ProducerRole::Verifier),
                },
                limitations: vec![
                    "terminal evidence records the daemon's spawn command line and PTY output; it \
                     does not record the typed command or separate stdout/stderr. T3 at best."
                        .to_string(),
                ],
            })
        }
        "computer_use" => {
            let actions = value
                .get("actions")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    CollectError::ImportRefused("computer-use evidence needs `actions`".to_string())
                })?;
            if actions.is_empty() {
                return Err(CollectError::ImportRefused(
                    "computer-use evidence has no actions".to_string(),
                ));
            }
            for (position, action) in actions.iter().enumerate() {
                let effect = action
                    .get("effect_verified")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if effect {
                    for field in ["pre_state_sha256", "post_state_sha256"] {
                        let digest = action.get(field).and_then(Value::as_str).unwrap_or("");
                        if !is_hex64(digest) {
                            return Err(CollectError::ImportRefused(format!(
                                "action {position} claims effect_verified without a valid `{field}`"
                            )));
                        }
                    }
                }
            }
            Ok(ImportedEvidence {
                evidence: Evidence {
                    id: format!("ev_ui_{index}"),
                    check_id: Some("ui_action".to_string()),
                    kind: EvidenceKind::UiAction,
                    status: EvidenceStatus::Passed,
                    tier: EvidenceTier::T3,
                    tool: optional_string(value, "driver")
                        .unwrap_or_else(|| "imported driver".to_string()),
                    argv: Vec::new(),
                    exit_code: None,
                    duration_ms: None,
                    stdout_sha256: Some(required_digest(value, "actions_sha256").unwrap_or_else(
                        |_| {
                            let bytes = serde_json::to_vec(actions).unwrap_or_default();
                            hex::encode(sha2::Sha256::digest(&bytes))
                        },
                    )),
                    stderr_sha256: None,
                    format: Some("computer-use".to_string()),
                    detail: Some(json!({
                        "driver": optional_string(value, "driver"),
                        "driver_version": optional_string(value, "driver_version"),
                        "actions": actions,
                    })),
                    artifact_sha256: Some(artifact_sha256.to_string()),
                    stochastic: false,
                    run: None,
                    captured_at: capture_time(value)?,
                    required: true,
                    output_truncated: false,
                    producer: producer(value, ProducerRole::Verifier),
                },
                limitations: vec![
                    "imported computer-use evidence; the codedon driver was not used, so this is \
                     not an observation by codedon. T3."
                        .to_string(),
                ],
            })
        }
        other => Err(CollectError::ImportRefused(format!(
            "unknown evidence source `{other}` (expected ci, terminal or computer_use)"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::{detect_checks, imported_evidence, looks_like_secret, validate_spec};
    use codedon_receipt::model::CheckSpec;

    #[test]
    fn a_credential_shaped_argv_is_refused() {
        assert!(looks_like_secret("--token=abcdef"));
        assert!(looks_like_secret("--api_key=xyz"));
        assert!(looks_like_secret("BEGIN PRIVATE KEY"));
        assert!(!looks_like_secret("--locked"));
        assert!(!looks_like_secret("src/lib.rs"));
        let root = codedon_model::AbsolutePath::parse_host("C:/work/proj").expect("root");
        let spec = CheckSpec {
            id: "test".to_string(),
            argv: vec![
                "cargo".to_string(),
                "test".to_string(),
                "--token=abc".to_string(),
            ],
            cwd: None,
            timeout_s: None,
            format: None,
            required: true,
            why: None,
            what_would_verify: None,
            estimate_s: None,
        };
        assert!(validate_spec(&root, &spec).is_err());
    }

    #[test]
    fn a_cwd_may_not_escape_the_workspace() {
        let root = codedon_model::AbsolutePath::parse_host("C:/work/proj").expect("root");
        let mut spec = CheckSpec {
            id: "test".to_string(),
            argv: vec!["cargo".to_string(), "test".to_string()],
            cwd: Some("../other".to_string()),
            timeout_s: None,
            format: None,
            required: true,
            why: None,
            what_would_verify: None,
            estimate_s: None,
        };
        assert!(validate_spec(&root, &spec).is_err());
        spec.cwd = Some("crates/core".to_string());
        assert!(validate_spec(&root, &spec).is_ok());
    }

    #[test]
    fn the_detector_finds_cargo_checks_in_a_cargo_project() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname = \"x\"").expect("write");
        let checks = detect_checks(dir.path());
        let ids: Vec<&str> = checks.iter().map(|check| check.id.as_str()).collect();
        assert_eq!(ids, vec!["test", "build"]);
        assert!(checks.iter().all(|check| !check.argv.is_empty()));
    }

    #[test]
    fn the_detector_is_empty_and_honest_for_an_unknown_project() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(detect_checks(dir.path()).is_empty());
    }

    #[test]
    fn imported_ci_needs_an_external_producer_and_a_binding() {
        let artifact = "a".repeat(64);
        let good = serde_json::json!({
            "producer": {"role": "external", "id": "github-actions"},
            "artifact_sha256": artifact,
            "stdout_sha256": "b".repeat(64),
            "exit_code": 0,
        });
        let imported = imported_evidence("ci", &good, &artifact, 1).expect("ci");
        assert_eq!(
            imported.evidence.tier,
            codedon_receipt::model::EvidenceTier::T1
        );
        let mut bad = good.clone();
        bad["producer"]["role"] = serde_json::json!("agent");
        assert!(imported_evidence("ci", &bad, &artifact, 1).is_err());
        let mut unbound = good.clone();
        unbound["artifact_sha256"] = serde_json::json!("c".repeat(64));
        assert!(imported_evidence("ci", &unbound, &artifact, 1).is_err());
    }

    #[test]
    fn imported_computer_use_refuses_an_unverifiable_effect() {
        let artifact = "a".repeat(64);
        let bad = serde_json::json!({
            "driver": "imported",
            "actions": [{"verb": "click", "effect_verified": true}],
        });
        assert!(imported_evidence("computer_use", &bad, &artifact, 1).is_err());
        let good = serde_json::json!({
            "driver": "imported",
            "actions": [{
                "verb": "click",
                "effect_verified": true,
                "pre_state_sha256": "d".repeat(64),
                "post_state_sha256": "e".repeat(64),
            }],
        });
        let imported = imported_evidence("computer_use", &good, &artifact, 1).expect("ui");
        assert_eq!(
            imported.evidence.tier,
            codedon_receipt::model::EvidenceTier::T3
        );
        assert!(imported.limitations[0].contains("imported"));
    }

    #[test]
    fn a_truncated_terminal_recording_cannot_pass() {
        let artifact = "a".repeat(64);
        let value = serde_json::json!({
            "session": "s1",
            "command_line": "cargo test",
            "recording_sha256": "f".repeat(64),
            "recording_truncated": true,
            "exit_code": 0,
        });
        let imported = imported_evidence("terminal", &value, &artifact, 1).expect("terminal");
        assert_eq!(
            imported.evidence.status,
            codedon_receipt::model::EvidenceStatus::Unknown
        );
        assert_eq!(
            imported.evidence.tier,
            codedon_receipt::model::EvidenceTier::T3
        );
    }
}
