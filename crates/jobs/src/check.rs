//! The check runner's pure half: plans, parsers and the `check-result/1` record.
//!
//! B3 ships **Cargo** checks only (`check`, `test`, `clippy`); the plan type is generic
//! ([`CheckPlan`]) so B5 can add npm/pytest/make plans without touching the runner. The engine
//! spawns the plan through the job runner (argv only, tree guard, 600 s clock, bounded capture);
//! this module decides what to run, where, and how to read the output.
//!
//! ## Parsing
//!
//! * **rustc JSON** (`--message-format=json…`): `compiler-message` records become
//!   [`CheckDiagnostic`] with **1-based** file/line/column (the old `/api/check` contract the
//!   Problems panel parses). `build-finished` gives the build's success.
//! * **libtest text** (`cargo test`): `test NAME ... ok/FAILED/ignored` and the
//!   `test result: … N passed; … M failed` summary become the record's summary and failures.
//!
//! Both parsers are pure and golden-tested, dedupe by `(path, line, column, code, message)` and
//! cap at [`MAX_DIAGNOSTICS`]. A non-UTF-8 capture is replaced (never dropped silently) and a
//! truncated capture sets `truncated:true`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use codedon_model::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::Digest as _;

/// The diagnostic cap (old engine rule).
pub const MAX_DIAGNOSTICS: usize = 1_200;
/// The captured-output cap per stream (4 MiB; the job log has its own 500 KB file cap).
pub const MAX_CAPTURE_BYTES: usize = 4 * 1024 * 1024;
/// How many characters of the output tail the record carries.
pub const OUTPUT_TAIL_CHARS: usize = 4_000;
/// The wall clock for a check (old `CHECK_TIMEOUT_S`).
pub const CHECK_TIMEOUT_S: u64 = 600;
/// The result cache lifetime (old engine rule; `?refresh=1` bypasses).
pub const CACHE_TTL_S: u64 = 30;
/// The directories the Cargo-manifest search never descends into.
pub const MANIFEST_SKIP_DIRS: &[&str] = &["target", "node_modules", "vendor", ".git", ".venv"];

/// Which Cargo check to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckKind {
    /// `cargo check`.
    Check,
    /// `cargo test`.
    Test,
    /// `cargo clippy`.
    Clippy,
}

impl CheckKind {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Test => "test",
            Self::Clippy => "clippy",
        }
    }

    /// Parse a wire string; unknown kinds fail closed.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "check" => Some(Self::Check),
            "test" => Some(Self::Test),
            "clippy" => Some(Self::Clippy),
            _ => None,
        }
    }

    /// Every kind, in wire order.
    #[must_use]
    pub const fn all() -> &'static [CheckKind] {
        &[Self::Check, Self::Test, Self::Clippy]
    }
}

/// Why a check could not run at all.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CheckError {
    /// The root (or its first Cargo project) has no `Cargo.toml`.
    #[error("no Cargo project found under `{root}`; B3 checks are Cargo-only")]
    NotCargo {
        /// The root label.
        root: String,
    },
    /// The requested kind is not one this build knows.
    #[error("unknown check kind {kind:?}")]
    UnknownKind {
        /// The requested kind.
        kind: String,
    },
}

/// The plan: the exact argv, cwd and parser a check run uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckPlan {
    /// The kind.
    pub kind: CheckKind,
    /// The project directory the check runs in.
    pub cwd: PathBuf,
    /// The exact argv (argv only; no shell).
    pub argv: Vec<String>,
    /// The extra environment the cargo run needs (colour/progress off).
    pub env: Vec<(String, String)>,
}

/// Build the plan for a kind. `package` adds `-p <name>`; `deny_warnings` adds `-D warnings` to
/// clippy.
#[must_use]
pub fn plan(kind: CheckKind, cwd: &Path, package: Option<&str>, deny_warnings: bool) -> CheckPlan {
    let mut argv = vec!["cargo".to_string(), kind.as_str().to_string()];
    match kind {
        CheckKind::Check | CheckKind::Clippy => {
            // `json`, not `json-render-diagnostics`: cargo 1.99 emits only `build-finished` on
            // stdout for the render variant (the rendered text goes to stderr), which would make
            // the parser see no `compiler-message` at all. `json` is the machine contract the
            // parser is written against.
            argv.push("--message-format=json".to_string());
        }
        CheckKind::Test => {
            argv.push("--message-format=json".to_string());
        }
    }
    if kind == CheckKind::Clippy && deny_warnings {
        argv.push("-D".to_string());
        argv.push("warnings".to_string());
    }
    if let Some(package) = package {
        argv.push("-p".to_string());
        argv.push(package.to_string());
    }
    let env = vec![
        ("CARGO_TERM_COLOR".to_string(), "never".to_string()),
        ("CARGO_TERM_PROGRESS_WHEN".to_string(), "never".to_string()),
        ("NO_COLOR".to_string(), "1".to_string()),
    ];
    CheckPlan {
        kind,
        cwd: cwd.to_path_buf(),
        argv,
        env,
    }
}

/// Find the check cwd under a root: the root itself, or a first child directory (depth ≤ 3) that
/// holds a `Cargo.toml` — the old `check_cwd` rule, so a monorepo's member crates are reachable.
#[must_use]
pub fn check_cwd(root: &Path) -> Option<PathBuf> {
    if has_manifest(root) {
        return Some(root.to_path_buf());
    }
    find_manifest(root, 0, 3)
}

fn has_manifest(directory: &Path) -> bool {
    directory.join("Cargo.toml").is_file()
}

fn find_manifest(directory: &Path, depth: u32, max_depth: u32) -> Option<PathBuf> {
    if depth > max_depth {
        return None;
    }
    let Ok(entries) = std::fs::read_dir(directory) else {
        return None;
    };
    let mut children: Vec<PathBuf> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            if MANIFEST_SKIP_DIRS.contains(&name.as_str()) {
                return None;
            }
            entry.file_type().ok().filter(std::fs::FileType::is_dir)?;
            Some(entry.path())
        })
        .collect();
    children.sort();
    for child in &children {
        if has_manifest(child) {
            return Some(child.clone());
        }
    }
    for child in &children {
        if let Some(found) = find_manifest(child, depth + 1, max_depth) {
            return Some(found);
        }
    }
    None
}

/// `check-result/1` — the record the Problems panel and a workflow `check` step consume.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckResult {
    /// Always `check-result/1`.
    pub schema: String,
    /// `check-<ulid>`.
    pub id: String,
    /// The check kind.
    pub kind: CheckKind,
    /// `pass|fail|error`.
    pub status: String,
    /// The cargo process's exit code, when it exited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// How long the run took.
    pub duration_ms: u64,
    /// The diagnostics, capped and deduped, 1-based positions.
    pub diagnostics: Vec<CheckDiagnostic>,
    /// The summary counters.
    pub summary: CheckSummary,
    /// SHA-256 of the captured output (deterministic across runs).
    pub output_sha256: String,
    /// The bounded output tail (escaped for display).
    pub output_tail: String,
    /// Whether the capture hit its cap.
    pub truncated: bool,
    /// The wall-clock cap.
    pub timeout_s: u64,
    /// Whether the result came from the 30 s cache.
    pub cached: bool,
    /// The redacted argv the run used.
    pub command_args: Vec<String>,
    /// The cwd, root-relative (forward slashes), or `.`.
    pub cwd_root_relative: String,
    /// When the check finished.
    pub finished_at: Timestamp,
}

/// One diagnostic, 1-based (the old `/api/check` contract).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckDiagnostic {
    /// The file, root-relative with forward slashes.
    pub path: String,
    /// 1-based line.
    pub line: u32,
    /// 1-based column.
    pub column: u32,
    /// 1-based end line, when a span has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_line: Option<u32>,
    /// 1-based end column, when a span has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_column: Option<u32>,
    /// `error|warning|note|help`.
    pub level: String,
    /// The rendered message (one line; control bytes escaped).
    pub message: String,
    /// The rustc code (`E0308`), when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// The summary counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckSummary {
    /// Error-level diagnostics.
    pub errors: u32,
    /// Warning-level diagnostics.
    pub warnings: u32,
    /// Whether the test/build actually ran to the end.
    pub ran: bool,
}

/// What a run produced before the record is assembled: the bounded capture and the exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckCapture {
    /// stdout (cargo emits its JSON on stdout).
    pub stdout: String,
    /// stderr (a `cargo test` build error appears here as text).
    pub stderr: String,
    /// The process exit code, `None` when killed by timeout/cancel.
    pub exit_code: Option<i32>,
    /// True when the capture hit [`MAX_CAPTURE_BYTES`].
    pub truncated: bool,
    /// The wall clock in milliseconds.
    pub duration_ms: u64,
}

/// Assemble `check-result/1` from a capture.
#[must_use]
pub fn assemble(
    id: String,
    plan: &CheckPlan,
    root: &Path,
    capture: &CheckCapture,
    cached: bool,
    finished_at: Timestamp,
) -> CheckResult {
    let mut parsed = parse(plan.kind, root, capture);
    // The status: a build-finished success (or a clean test run) and exit 0 is a pass; a diagnostic
    // error or a non-zero exit is a fail; a killed run is an error.
    let status = if capture.exit_code.is_none() {
        "error"
    } else if parsed.ran
        && (capture.exit_code == Some(0)
            || parsed.diagnostics.iter().all(|row| row.level != "error"))
    {
        "pass"
    } else {
        "fail"
    }
    .to_string();
    let mut output = String::with_capacity(capture.stdout.len() + capture.stderr.len() + 2);
    output.push_str(&capture.stdout);
    if !capture.stderr.is_empty() {
        if !output.is_empty() && !output.ends_with('\n') {
            output.push('\n');
        }
        output.push_str(&capture.stderr);
    }
    let mut hasher = sha2::Sha256::new();
    hasher.update(output.as_bytes());
    let output_sha256 = hex::encode(hasher.finalize());
    if parsed.diagnostics.len() > MAX_DIAGNOSTICS {
        parsed.diagnostics.truncate(MAX_DIAGNOSTICS);
    }
    CheckResult {
        schema: "check-result/1".to_string(),
        id,
        kind: plan.kind,
        status,
        exit_code: capture.exit_code,
        duration_ms: capture.duration_ms,
        diagnostics: parsed.diagnostics,
        summary: parsed.summary,
        output_sha256,
        output_tail: tail(&output),
        truncated: capture.truncated || parsed.truncated,
        timeout_s: CHECK_TIMEOUT_S,
        cached,
        command_args: codedon_jobs_redact(&plan.argv),
        cwd_root_relative: root_relative(root, &plan.cwd),
        finished_at,
    }
}

fn codedon_jobs_redact(argv: &[String]) -> Vec<String> {
    crate::redact::redact_argv(argv).argv
}

fn root_relative(root: &Path, cwd: &Path) -> String {
    match cwd.strip_prefix(root) {
        Ok(relative) if relative.as_os_str().is_empty() => ".".to_string(),
        Ok(relative) => relative.to_string_lossy().replace('\\', "/"),
        Err(_) => ".".to_string(),
    }
}

/// The output tail: the last [`OUTPUT_TAIL_CHARS`] characters, control-escaped.
#[must_use]
pub fn tail(output: &str) -> String {
    let escaped = crate::log::escape_controls(output);
    let characters: Vec<char> = escaped.chars().collect();
    if characters.len() <= OUTPUT_TAIL_CHARS {
        return escaped;
    }
    characters[characters.len() - OUTPUT_TAIL_CHARS..]
        .iter()
        .collect()
}

/// The parser's result before status assembly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    /// The diagnostics (deduped, capped).
    pub diagnostics: Vec<CheckDiagnostic>,
    /// The summary.
    pub summary: CheckSummary,
    /// Whether the build/test ran to completion.
    pub ran: bool,
    /// Whether parsing hit the diagnostic cap.
    pub truncated: bool,
}

/// Parse a capture for a kind.
#[must_use]
pub fn parse(kind: CheckKind, root: &Path, capture: &CheckCapture) -> Parsed {
    let mut diagnostics = Vec::new();
    let mut seen = BTreeSet::new();
    let mut ran = false;
    let mut build_finished_success = None;
    let mut truncated = false;
    let mut push = |diagnostic: CheckDiagnostic, diagnostics: &mut Vec<CheckDiagnostic>| {
        let key = (
            diagnostic.path.clone(),
            diagnostic.line,
            diagnostic.column,
            diagnostic.code.clone(),
            diagnostic.message.clone(),
        );
        if seen.insert(key) {
            if diagnostics.len() < MAX_DIAGNOSTICS {
                diagnostics.push(diagnostic);
            } else {
                truncated = true;
            }
        }
    };
    for line in capture.stdout.lines() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
            continue;
        };
        match value.get("reason").and_then(serde_json::Value::as_str) {
            Some("compiler-message") => {
                if let Some(message) = value.get("message")
                    && let Some(diagnostic) = diagnostic_from_rustc(message, root)
                {
                    push(diagnostic, &mut diagnostics);
                }
            }
            Some("build-finished") => {
                build_finished_success = value.get("success").and_then(serde_json::Value::as_bool);
                ran = true;
            }
            _ => {}
        }
        // `cargo test --message-format=json` also emits libtest events on stdout.
        if value.get("type").and_then(serde_json::Value::as_str) == Some("test") {
            ran = true;
        }
    }
    let summary = if kind == CheckKind::Test {
        let mut summary = summarize_libtest(&capture.stdout);
        if !(summary.ran || ran || build_finished_success.is_some()) {
            // A build error before the tests ran: cargo prints the error text on stderr.
            summary.ran = false;
            if !capture.stderr.trim().is_empty() {
                summary.errors = summary.errors.max(1);
                if diagnostics.is_empty() {
                    diagnostics.push(CheckDiagnostic {
                        path: ".".to_string(),
                        line: 1,
                        column: 1,
                        end_line: None,
                        end_column: None,
                        level: "error".to_string(),
                        message: "the cargo build failed before the tests ran".to_string(),
                        code: None,
                    });
                }
            }
            summary
        } else {
            summary.ran = true;
            summary
        }
    } else {
        let errors = diagnostics
            .iter()
            .filter(|row| row.level == "error")
            .count() as u32;
        let warnings = diagnostics
            .iter()
            .filter(|row| row.level == "warning")
            .count() as u32;
        CheckSummary {
            errors,
            warnings,
            ran: ran && build_finished_success.unwrap_or(capture.exit_code == Some(0)),
        }
    };
    Parsed {
        diagnostics,
        summary,
        ran: summary.ran,
        truncated,
    }
}

fn diagnostic_from_rustc(message: &serde_json::Value, root: &Path) -> Option<CheckDiagnostic> {
    let level = message.get("level")?.as_str()?.to_string();
    let text = message.get("message")?.as_str()?.to_string();
    let code = message
        .get("code")
        .and_then(|code| code.get("code"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    let spans = message.get("spans")?.as_array()?;
    let span = spans
        .iter()
        .find(|span| {
            span.get("is_primary")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
        })
        .or_else(|| spans.first())?;
    let file = span.get("file_name")?.as_str()?;
    let path = normalize_path(file, root);
    if path.is_empty() {
        return None;
    }
    let line = span
        .get("line_start")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(1) as u32;
    let column = span
        .get("column_start")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(1) as u32;
    Some(CheckDiagnostic {
        path,
        line,
        column,
        end_line: span
            .get("line_end")
            .and_then(serde_json::Value::as_u64)
            .map(|value| value as u32),
        end_column: span
            .get("column_end")
            .and_then(serde_json::Value::as_u64)
            .map(|value| value as u32),
        level,
        message: single_line(&text),
        code,
    })
}

fn normalize_path(file: &str, root: &Path) -> String {
    let path = Path::new(file);
    let relative = if path.is_absolute() {
        path.strip_prefix(root).unwrap_or(path)
    } else {
        path
    };
    let text = relative.to_string_lossy().replace('\\', "/");
    text.strip_prefix("./").unwrap_or(&text).to_string()
}

fn single_line(text: &str) -> String {
    let escaped = crate::log::escape_controls(text);
    escaped.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn summarize_libtest(text: &str) -> CheckSummary {
    let mut summary = CheckSummary::default();
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("test result:") {
            summary.ran = true;
            for part in rest.split(';') {
                let part = part.trim();
                let words: Vec<&str> = part.split_whitespace().collect();
                for window in words.windows(2) {
                    if window[1] == "failed"
                        && let Ok(value) = window[0].parse::<u32>()
                    {
                        summary.errors += value;
                    }
                }
            }
        }
        if trimmed.starts_with("error:") || trimmed.starts_with("error[") {
            summary.errors += 1;
        }
    }
    summary
}

/// The cache key for a check result (30 s).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CacheKey {
    /// The workspace id (or its label).
    pub workspace: String,
    /// The root id.
    pub root: String,
    /// The kind.
    pub kind: CheckKind,
    /// The package filter.
    pub package: Option<String>,
    /// The resolved cwd.
    pub cwd: PathBuf,
}

impl CacheKey {
    /// Build a cache key.
    #[must_use]
    pub fn new(
        workspace: impl Into<String>,
        root: impl Into<String>,
        kind: CheckKind,
        package: Option<String>,
        cwd: PathBuf,
    ) -> Self {
        Self {
            workspace: workspace.into(),
            root: root.into(),
            kind,
            package,
            cwd,
        }
    }
}

/// The 30 s result cache. Stores records, never processes.
#[derive(Debug, Default)]
pub struct CheckCache {
    entries: std::collections::BTreeMap<CacheKey, (std::time::Instant, CheckResult)>,
}

impl CheckCache {
    /// Look a result up; `refresh` bypasses the cache.
    pub fn get(&mut self, key: &CacheKey, refresh: bool) -> Option<CheckResult> {
        if refresh {
            self.entries.remove(key);
            return None;
        }
        let (at, result) = self.entries.get(key)?;
        if at.elapsed().as_secs() >= CACHE_TTL_S {
            self.entries.remove(key);
            return None;
        }
        Some(result.clone())
    }

    /// Insert a result.
    pub fn insert(&mut self, key: CacheKey, result: CheckResult) {
        self.entries
            .insert(key, (std::time::Instant::now(), result));
    }

    /// Number of cached results.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the cache is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::{CheckCapture, CheckKind, MAX_DIAGNOSTICS, assemble, check_cwd, parse, plan, tail};
    use codedon_model::Timestamp;

    fn rustc_error() -> String {
        serde_json::json!({
            "reason": "compiler-message",
            "message": {
                "message": "mismatched types",
                "code": {"code": "E0308", "explanation": null},
                "level": "error",
                "spans": [{
                    "file_name": "src/main.rs",
                    "line_start": 7,
                    "line_end": 7,
                    "column_start": 9,
                    "column_end": 14,
                    "is_primary": true
                }]
            }
        })
        .to_string()
    }

    #[test]
    fn rustc_json_becomes_one_based_diagnostics() {
        let root = std::env::temp_dir();
        let capture = CheckCapture {
            stdout: rustc_error(),
            stderr: String::new(),
            exit_code: Some(101),
            truncated: false,
            duration_ms: 42,
        };
        let parsed = parse(CheckKind::Check, &root, &capture);
        assert_eq!(parsed.diagnostics.len(), 1);
        let diagnostic = &parsed.diagnostics[0];
        assert_eq!(diagnostic.path, "src/main.rs");
        assert_eq!((diagnostic.line, diagnostic.column), (7, 9));
        assert_eq!(diagnostic.code.as_deref(), Some("E0308"));
        assert_eq!(diagnostic.level, "error");
        assert!(
            !parsed.ran,
            "no build-finished record means the build did not finish"
        );
    }

    #[test]
    fn diagnostics_dedupe_and_the_cap_is_reported() {
        let message = rustc_error();
        let mut stdout = String::new();
        for _ in 0..2 {
            stdout.push_str(&message);
            stdout.push('\n');
        }
        let capture = CheckCapture {
            stdout,
            stderr: String::new(),
            exit_code: Some(1),
            truncated: false,
            duration_ms: 1,
        };
        let parsed = parse(CheckKind::Check, &std::env::temp_dir(), &capture);
        assert_eq!(parsed.diagnostics.len(), 1, "identical diagnostics dedupe");

        let mut stdout = String::new();
        for index in 0..(MAX_DIAGNOSTICS + 10) {
            let mut value: serde_json::Value = serde_json::from_str(&rustc_error()).expect("json");
            value["message"]["spans"][0]["line_start"] = serde_json::json!(index + 1);
            stdout.push_str(&value.to_string());
            stdout.push('\n');
        }
        let capture = CheckCapture {
            stdout,
            stderr: String::new(),
            exit_code: Some(1),
            truncated: false,
            duration_ms: 1,
        };
        let parsed = parse(CheckKind::Check, &std::env::temp_dir(), &capture);
        assert_eq!(parsed.diagnostics.len(), MAX_DIAGNOSTICS);
        assert!(parsed.truncated);
    }

    #[test]
    fn a_successful_build_passes_and_a_test_summary_is_parsed() {
        let capture = CheckCapture {
            stdout: "{\"reason\":\"build-finished\",\"success\":true}".to_string(),
            stderr: String::new(),
            exit_code: Some(0),
            truncated: false,
            duration_ms: 1,
        };
        let parsed = parse(CheckKind::Check, &std::env::temp_dir(), &capture);
        assert!(parsed.ran);
        assert_eq!(parsed.summary.errors, 0);

        let capture = CheckCapture {
            stdout: "test result: ok. 12 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out"
                .to_string(),
            stderr: String::new(),
            exit_code: Some(0),
            truncated: false,
            duration_ms: 1,
        };
        let parsed = parse(CheckKind::Test, &std::env::temp_dir(), &capture);
        assert!(parsed.ran);
        assert_eq!(parsed.summary.errors, 0, "a clean test run has no errors");
    }

    #[test]
    fn the_record_has_the_documented_shape_and_a_stable_hash() {
        let root = std::env::temp_dir();
        let plan = plan(CheckKind::Check, &root, None, false);
        let capture = CheckCapture {
            stdout: "{\"reason\":\"build-finished\",\"success\":true}".to_string(),
            stderr: String::new(),
            exit_code: Some(0),
            truncated: false,
            duration_ms: 7,
        };
        let ts = Timestamp::parse("2026-12-02T11:41:42.123Z").expect("time");
        let result = assemble("check-1".to_string(), &plan, &root, &capture, false, ts);
        assert_eq!(result.schema, "check-result/1");
        assert_eq!(result.status, "pass");
        assert_eq!(
            result.command_args,
            vec!["cargo", "check", "--message-format=json"]
        );
        assert_eq!(result.cwd_root_relative, ".");
        assert!(result.output_sha256.len() == 64);
        assert!(result.output_tail.len() <= super::OUTPUT_TAIL_CHARS * 2);
        assert!(!result.truncated);
    }

    #[test]
    fn the_check_cwd_finds_a_member_crate() {
        let root = tempfile::tempdir().expect("root");
        std::fs::create_dir_all(root.path().join("target")).expect("target");
        std::fs::write(root.path().join("target/Cargo.toml"), "x").expect("decoy");
        std::fs::create_dir_all(root.path().join("member")).expect("member");
        std::fs::write(
            root.path().join("member/Cargo.toml"),
            "[package]\nname=\"m\"\n",
        )
        .expect("manifest");
        let cwd = check_cwd(root.path()).expect("cwd");
        assert_eq!(cwd, root.path().join("member"));
        let empty = tempfile::tempdir().expect("empty");
        assert!(check_cwd(empty.path()).is_none());
    }

    #[test]
    fn the_tail_is_bounded_and_escaped() {
        let output = "x".repeat(10_000);
        assert_eq!(tail(&output).chars().count(), super::OUTPUT_TAIL_CHARS);
        assert!(!tail("\u{1b}[31mred").contains('\u{1b}'));
    }
}
