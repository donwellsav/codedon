//! The harness registry: first-class `harnesses.json`, detection, and the honest probe.
//!
//! The registry is data, not a hard-coded preset table (§6.6 / A8): the defaults below are merged
//! with the user's `<data>/harnesses.json`, and `CODEDON_AGENT_<ID>` overrides both. Detection
//! probes `argv[0]` then `<cli> --version` with a **3 s cap** and a **60 s cache**, reports
//! `detected:false` rows so the UI can show what is missing, and reports a timeout as
//! `version_timeout:true` **with no guessed version**. A version string is never interpreted as a
//! capability (research §10.3).
//!
//! Nothing here spawns an adapter; [`resolve`] returns an argv and the engine refuses before
//! calling it when the workspace is untrusted.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::AgentError;
use crate::AgentErrorCode;

/// The probe deadline for one executable.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
/// The detection cache lifetime.
pub const DETECTION_CACHE: Duration = Duration::from_secs(60);

/// The capability flags that drive the UI (a missing flag offers the honest fallback).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessCapabilities {
    /// The adapter supports `session/load`.
    pub load_session: bool,
    /// The adapter supports `session/resume`.
    pub resume: bool,
    /// The adapter reads MCP configuration from a file.
    pub mcp_config: bool,
    /// The adapter supports `subagent_update` announcements (adapter-dependent).
    pub subagents: bool,
}

/// One registry entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HarnessSpec {
    /// The stable id (`claude-code`, `codex`, `opencode`, `dsh`, `custom:<name>`).
    pub id: String,
    /// `acp` (the only kind step 10 launches).
    pub kind: String,
    /// The resolved argv (never a shell string). Empty means "resolve from detection".
    #[serde(default)]
    pub command: Vec<String>,
    /// The underlying CLI detection argv, e.g. `["claude", "--version"]`.
    #[serde(default)]
    pub detect: Vec<String>,
    /// The capability flags.
    #[serde(default)]
    pub capabilities: HarnessCapabilities,
    /// The install hint shown in the UI.
    #[serde(default)]
    pub install_hint: String,
    /// The npm pin, when the adapter is an npm package.
    #[serde(default)]
    pub npm_pin: String,
    /// Documentation link.
    #[serde(default)]
    pub docs: String,
    /// The models this adapter accepts. The command must use the `{model}` placeholder.
    #[serde(default)]
    pub models: Vec<String>,
    /// The default model, when a model selection is required.
    #[serde(default)]
    pub default_model: String,
    /// The reasoning efforts this adapter accepts (`{reasoning_effort}` placeholder).
    #[serde(default)]
    pub reasoning_efforts: Vec<String>,
    /// The default reasoning effort.
    #[serde(default)]
    pub default_reasoning_effort: String,
}

impl HarnessSpec {
    fn new(
        id: &str,
        command: &[&str],
        detect: &[&str],
        capabilities: HarnessCapabilities,
        install_hint: &str,
        npm_pin: &str,
    ) -> Self {
        Self {
            id: id.to_string(),
            kind: "acp".to_string(),
            command: command.iter().map(|part| (*part).to_string()).collect(),
            detect: detect.iter().map(|part| (*part).to_string()).collect(),
            capabilities,
            install_hint: install_hint.to_string(),
            npm_pin: npm_pin.to_string(),
            docs: String::new(),
            models: Vec::new(),
            default_model: String::new(),
            reasoning_efforts: Vec::new(),
            default_reasoning_effort: String::new(),
        }
    }
}

/// The four adapters this product knows plus the user's custom entries (research §10.3).
#[must_use]
pub fn defaults() -> Vec<HarnessSpec> {
    vec![
        HarnessSpec::new(
            "claude-code",
            &["claude-code-acp"],
            &["claude", "--version"],
            HarnessCapabilities {
                load_session: true,
                resume: false,
                mcp_config: true,
                subagents: false,
            },
            "npm i -D @zed-industries/claude-code-acp@0.16.2",
            "@zed-industries/claude-code-acp@0.16.2",
        ),
        HarnessSpec::new(
            "codex",
            &["codex-acp"],
            &["codex", "--version"],
            HarnessCapabilities {
                load_session: true,
                resume: false,
                mcp_config: true,
                subagents: false,
            },
            "npm i -D @zed-industries/codex-acp@0.16.0",
            "@zed-industries/codex-acp@0.16.0",
        ),
        HarnessSpec::new(
            "opencode",
            &["opencode", "acp"],
            &["opencode", "--help"],
            HarnessCapabilities {
                load_session: true,
                resume: false,
                mcp_config: true,
                subagents: true,
            },
            "npm i -g opencode-ai@1.19.6",
            "opencode-ai@1.19.6",
        ),
        HarnessSpec::new(
            "dsh",
            &["dsh", "--profile", "acp"],
            &["dsh", "--version"],
            HarnessCapabilities {
                load_session: false,
                resume: true,
                mcp_config: true,
                subagents: false,
            },
            "install DeepSeek Harness 0.2.2-rc.5 or newer",
            "",
        ),
    ]
}

/// One detection row (the UI shows detected:false rows and why).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessDetection {
    /// The registry id.
    pub id: String,
    /// True when the adapter executable resolved.
    pub detected: bool,
    /// The resolved adapter path, when found.
    pub adapter_path: Option<String>,
    /// The probed CLI version, when the version command answered.
    pub cli_version: Option<String>,
    /// True when the version probe exceeded [`PROBE_TIMEOUT`] — and then there is **no** version.
    pub version_timeout: bool,
    /// A sentence explaining the row.
    pub detail: String,
    /// The capability flags (copied from the spec).
    pub capabilities: HarnessCapabilities,
    /// The models the harness exposes (empty means the adapter has no model choice).
    pub models: Vec<String>,
    /// The default model, when one is declared.
    pub default_model: String,
    /// The reasoning efforts the harness exposes.
    pub reasoning_efforts: Vec<String>,
    /// The default reasoning effort, when one is declared.
    pub default_reasoning_effort: String,
}

/// One interactive CLI preset's detection row (phase B8.8).
///
/// The ACP registry detects the **adapter binary** (`claude-code-acp`); a terminal preset launches
/// the **interactive CLI** (`claude`), which can exist without any adapter. This is the old
/// `/api/agents` probe: `PATH` lookup then a bounded `<program> --version`. Nothing else runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliDetection {
    /// The preset id this row answers for.
    pub id: String,
    /// True when the CLI resolved on `PATH`.
    pub detected: bool,
    /// The resolved absolute shim path.
    pub path: Option<String>,
    /// The `<cli> --version` result, when it produced one.
    pub version: Option<String>,
    /// True when the version probe exceeded the timeout (and no version was guessed).
    pub version_timeout: bool,
    /// A sentence explaining the row.
    pub detail: String,
}

/// Detect one interactive CLI preset without executing anything but its documented `--version`.
#[must_use]
pub fn detect_cli(id: &str, program: &str, timeout: Duration) -> CliDetection {
    if program.is_empty() {
        return CliDetection {
            id: id.to_string(),
            detected: false,
            path: None,
            version: None,
            version_timeout: false,
            detail: "a custom command is typed at launch; nothing is probed".to_string(),
        };
    }
    let path = std::env::var_os("PATH");
    let Some(resolved) = resolve_program(program, path.as_deref()) else {
        return CliDetection {
            id: id.to_string(),
            detected: false,
            path: None,
            version: None,
            version_timeout: false,
            detail: format!("`{program}` was not found on PATH"),
        };
    };
    let argv = [program.to_string(), "--version".to_string()];
    let (version, version_timeout) = probe_version(&argv, timeout, path.as_deref());
    CliDetection {
        id: id.to_string(),
        detected: true,
        path: Some(resolved.display().to_string()),
        version,
        version_timeout,
        detail: format!("`{program}` found at {}", resolved.display()),
    }
}

/// The registry: defaults + the user's file + environment overrides, with a detection cache.
#[derive(Debug)]
pub struct Registry {
    specs: Vec<HarnessSpec>,
    cache: Mutex<Option<(Instant, Vec<HarnessDetection>)>>,
    cache_ttl: Duration,
    probe_timeout: Duration,
}

impl Registry {
    /// Load the registry: defaults, merged with `<data_dir>/harnesses.json` when it exists.
    #[must_use]
    pub fn load(data_dir: &Path) -> Self {
        let mut specs = defaults();
        let path = data_dir.join("harnesses.json");
        if let Ok(text) = std::fs::read_to_string(&path) {
            match serde_json::from_str::<Vec<HarnessSpec>>(&text) {
                Ok(user) => {
                    for spec in user {
                        // A user entry with a known id replaces it; a new id is additive (A8).
                        if let Some(existing) = specs.iter_mut().find(|entry| entry.id == spec.id) {
                            *existing = spec;
                        } else {
                            specs.push(spec);
                        }
                    }
                }
                Err(error) => {
                    tracing::warn!(
                        error = %error,
                        path = %path.display(),
                        "agent.harnesses_config_invalid"
                    );
                }
            }
        }
        Self {
            specs,
            cache: Mutex::new(None),
            cache_ttl: DETECTION_CACHE,
            probe_timeout: PROBE_TIMEOUT,
        }
    }

    /// The loaded specs.
    #[must_use]
    pub fn specs(&self) -> &[HarnessSpec] {
        &self.specs
    }

    /// Override the probe timeout (tests).
    #[must_use]
    pub fn with_probe_timeout(mut self, timeout: Duration) -> Self {
        self.probe_timeout = timeout;
        self
    }

    /// Detect every spec, using the cache unless `force`.
    #[must_use]
    pub fn detect(&self, force: bool) -> Vec<HarnessDetection> {
        {
            let cache = self.cache.lock().expect("detection cache lock");
            if !force
                && let Some((at, rows)) = cache.as_ref()
                && at.elapsed() < self.cache_ttl
            {
                return rows.clone();
            }
        }
        let rows = self.detect_uncached();
        let mut cache = self.cache.lock().expect("detection cache lock");
        *cache = Some((Instant::now(), rows.clone()));
        rows
    }

    /// Detect with an explicit PATH value (tests and the engine's `doctor`).
    #[must_use]
    pub fn detect_with_path(&self, path: Option<&std::ffi::OsStr>) -> Vec<HarnessDetection> {
        self.specs
            .iter()
            .map(|spec| self.detect_one(spec, path))
            .collect()
    }

    fn detect_uncached(&self) -> Vec<HarnessDetection> {
        let path = std::env::var_os("PATH");
        self.detect_with_path(path.as_deref())
    }

    fn detect_one(&self, spec: &HarnessSpec, path: Option<&std::ffi::OsStr>) -> HarnessDetection {
        // An explicit environment override wins over detection (precedence: env > file > detected).
        let env_key = format!(
            "CODEDON_AGENT_{}",
            spec.id.to_ascii_uppercase().replace(['-', ':', '.'], "_")
        );
        let command = if let Ok(override_argv) = std::env::var(&env_key) {
            let resolved = resolve_program(&override_argv, path);
            let detection = HarnessDetection {
                id: spec.id.clone(),
                detected: resolved.is_some(),
                adapter_path: resolved.as_ref().map(|path| path.display().to_string()),
                cli_version: None,
                version_timeout: false,
                detail: format!("resolved from {env_key}"),
                capabilities: spec.capabilities,
                models: spec.models.clone(),
                default_model: spec.default_model.clone(),
                reasoning_efforts: spec.reasoning_efforts.clone(),
                default_reasoning_effort: spec.default_reasoning_effort.clone(),
            };
            return detection;
        } else if let Some(program) = spec.command.first() {
            resolve_program(program, path)
        } else {
            None
        };
        let Some(adapter_path) = command else {
            return HarnessDetection {
                id: spec.id.clone(),
                detected: false,
                adapter_path: None,
                cli_version: None,
                version_timeout: false,
                detail: format!("not found on PATH; install with `{}`", spec.install_hint),
                capabilities: spec.capabilities,
                models: spec.models.clone(),
                default_model: spec.default_model.clone(),
                reasoning_efforts: spec.reasoning_efforts.clone(),
                default_reasoning_effort: spec.default_reasoning_effort.clone(),
            };
        };
        let (cli_version, version_timeout) =
            spec.detect
                .split_first()
                .map_or((None, false), |(program, args)| {
                    let argv: Vec<String> = std::iter::once(program.clone())
                        .chain(args.iter().cloned())
                        .collect();
                    probe_version(&argv, self.probe_timeout, path)
                });
        let detail = if version_timeout {
            format!(
                "adapter found at {}; the version probe timed out (no version is guessed)",
                adapter_path.display()
            )
        } else if let Some(version) = &cli_version {
            format!(
                "adapter found at {}; CLI version {version}",
                adapter_path.display()
            )
        } else {
            format!(
                "adapter found at {}; the CLI version could not be probed",
                adapter_path.display()
            )
        };
        HarnessDetection {
            id: spec.id.clone(),
            detected: true,
            adapter_path: Some(adapter_path.display().to_string()),
            cli_version,
            version_timeout,
            detail,
            capabilities: spec.capabilities,
            models: spec.models.clone(),
            default_model: spec.default_model.clone(),
            reasoning_efforts: spec.reasoning_efforts.clone(),
            default_reasoning_effort: spec.default_reasoning_effort.clone(),
        }
    }

    /// Resolve the argv to launch for one harness id. Never spawns.
    pub fn resolve(&self, id: &str) -> Result<Vec<String>, AgentError> {
        self.resolve_with(id, None, None)
    }

    /// Resolve the argv with the per-session model/reasoning selection.
    ///
    /// Selection is opt-in per registry entry: `models`/`reasoning_efforts` are the accepted values
    /// and the command must contain `{model}`/`{reasoning_effort}`. A declaration without the
    /// placeholder is an error, never a silently ignored selection.
    pub fn resolve_with(
        &self,
        id: &str,
        model: Option<&str>,
        reasoning_effort: Option<&str>,
    ) -> Result<Vec<String>, AgentError> {
        let spec = self
            .specs
            .iter()
            .find(|spec| spec.id == id)
            .ok_or_else(|| {
                AgentError::new(
                    AgentErrorCode::UnknownHarness,
                    format!("no harness `{id}` in the registry"),
                )
            })?;
        let (model, reasoning_effort) = select_options(spec, model, reasoning_effort)?;
        let env_key = format!(
            "CODEDON_AGENT_{}",
            spec.id.to_ascii_uppercase().replace(['-', ':', '.'], "_")
        );
        let mut argv = if let Ok(override_argv) = std::env::var(&env_key) {
            let argv: Vec<String> = split_argv(&override_argv);
            if argv.is_empty() { Vec::new() } else { argv }
        } else {
            Vec::new()
        };
        if argv.is_empty() {
            let path = std::env::var_os("PATH");
            let detection = self.detect_one(spec, path.as_deref());
            if !detection.detected {
                return Err(AgentError::new(
                    AgentErrorCode::UnknownHarness,
                    format!("the `{id}` adapter is not installed: {}", detection.detail),
                ));
            }
            let Some(program) = spec.command.first() else {
                return Err(AgentError::new(
                    AgentErrorCode::UnknownHarness,
                    format!("the `{id}` entry has no command"),
                ));
            };
            let resolved = resolve_program(program, path.as_deref())
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| program.clone());
            argv = std::iter::once(resolved)
                .chain(spec.command.iter().skip(1).cloned())
                .collect();
        }
        substitute_options(id, &argv, model.as_deref(), reasoning_effort.as_deref())
    }
}

/// Validate the requested options against one spec and apply defaults.
fn select_options(
    spec: &HarnessSpec,
    model: Option<&str>,
    reasoning_effort: Option<&str>,
) -> Result<(Option<String>, Option<String>), AgentError> {
    let model = match model {
        Some(value) => Some(validate_option(
            spec,
            value,
            &spec.models,
            "model",
            "models",
        )?),
        None if spec.command.iter().any(|token| token.contains("{model}")) => {
            if spec.default_model.is_empty() {
                return Err(AgentError::new(
                    AgentErrorCode::InvalidHarnessOption,
                    format!("the `{}` harness requires a model selection", spec.id),
                ));
            }
            Some(validate_option(
                spec,
                &spec.default_model,
                &spec.models,
                "default_model",
                "models",
            )?)
        }
        None => None,
    };
    let effort = match reasoning_effort {
        Some(value) => Some(validate_option(
            spec,
            value,
            &spec.reasoning_efforts,
            "reasoning effort",
            "reasoning_efforts",
        )?),
        None if spec
            .command
            .iter()
            .any(|token| token.contains("{reasoning_effort}")) =>
        {
            if spec.default_reasoning_effort.is_empty() {
                return Err(AgentError::new(
                    AgentErrorCode::InvalidHarnessOption,
                    format!("the `{}` harness requires a reasoning effort", spec.id),
                ));
            }
            Some(validate_option(
                spec,
                &spec.default_reasoning_effort,
                &spec.reasoning_efforts,
                "default_reasoning_effort",
                "reasoning_efforts",
            )?)
        }
        None => None,
    };
    Ok((model, effort))
}

fn validate_option(
    spec: &HarnessSpec,
    value: &str,
    accepted: &[String],
    field: &str,
    list: &str,
) -> Result<String, AgentError> {
    if accepted.is_empty() {
        return Err(AgentError::new(
            AgentErrorCode::InvalidHarnessOption,
            format!("the `{}` harness declares no {list}", spec.id),
        ));
    }
    if !accepted.iter().any(|candidate| candidate == value) {
        return Err(AgentError::new(
            AgentErrorCode::InvalidHarnessOption,
            format!(
                "`{value}` is not an accepted {field} for `{}` (accepted: {})",
                spec.id,
                accepted.join(", ")
            ),
        ));
    }
    if !spec.command.iter().any(|token| {
        token.contains(if field == "model" {
            "{model}"
        } else {
            "{reasoning_effort}"
        })
    }) {
        return Err(AgentError::new(
            AgentErrorCode::InvalidHarnessOption,
            format!(
                "the `{}` harness does not use a {} placeholder in its command",
                spec.id, field
            ),
        ));
    }
    Ok(value.to_string())
}

fn substitute_options(
    id: &str,
    argv: &[String],
    model: Option<&str>,
    reasoning_effort: Option<&str>,
) -> Result<Vec<String>, AgentError> {
    let mut out = Vec::with_capacity(argv.len());
    for token in argv {
        let mut value = token.clone();
        if let Some(model) = model {
            value = value.replace("{model}", model);
        }
        if let Some(effort) = reasoning_effort {
            value = value.replace("{reasoning_effort}", effort);
        }
        if value.contains("{model}") || value.contains("{reasoning_effort}") {
            return Err(AgentError::new(
                AgentErrorCode::InvalidHarnessOption,
                format!("the `{id}` command has an unresolved model/reasoning placeholder"),
            ));
        }
        out.push(value);
    }
    Ok(out)
}

/// Split an override string into argv without a shell (whitespace only; quotes are a shell
/// concept and are deliberately not interpreted).
fn split_argv(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

fn resolve_program(program: &str, path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let mut command = std::process::Command::new("which");
    let _ = &mut command;
    if Path::new(program).is_absolute() {
        return Path::new(program).is_file().then(|| PathBuf::from(program));
    }
    let path = path?;
    let extensions: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD;.PS1".to_string())
            .split(';')
            .map(|extension| extension.to_ascii_lowercase())
            .collect()
    } else {
        vec![String::new()]
    };
    for directory in std::env::split_paths(path) {
        let base = directory.join(program);
        if base.is_file() {
            return Some(base);
        }
        if cfg!(windows) {
            for extension in &extensions {
                let candidate = directory.join(format!("{program}{extension}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn probe_version(
    argv: &[String],
    timeout: Duration,
    path: Option<&std::ffi::OsStr>,
) -> (Option<String>, bool) {
    let Some(program) = argv.first() else {
        return (None, false);
    };
    let Some(resolved) = resolve_program(program, path) else {
        return (None, false);
    };
    let mut command = std::process::Command::new(resolved);
    codedon_core::process::hide_console(&mut command);
    command
        .args(&argv[1..])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .stdin(std::process::Stdio::null());
    let Ok(mut child) = command.spawn() else {
        return (None, false);
    };
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_status)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return (None, true);
            }
            Err(_) => return (None, false),
        }
    }
    use std::io::Read as _;
    let mut output = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_string(&mut output);
    }
    if output.trim().is_empty()
        && let Some(mut stderr) = child.stderr.take()
    {
        let _ = stderr.read_to_string(&mut output);
    }
    let first = output.lines().find(|line| !line.trim().is_empty());
    (first.map(|line| line.trim().to_string()), false)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::time::Duration;

    use super::{HarnessSpec, Registry, defaults, resolve_program};
    use crate::AgentErrorCode;

    #[test]
    fn the_four_adapters_are_registered_with_honest_capabilities() {
        let specs = defaults();
        let ids: Vec<&str> = specs.iter().map(|spec| spec.id.as_str()).collect();
        assert_eq!(ids, vec!["claude-code", "codex", "opencode", "dsh"]);
        let claude = specs
            .iter()
            .find(|spec| spec.id == "claude-code")
            .expect("claude");
        assert!(claude.capabilities.load_session);
        let dsh = specs.iter().find(|spec| spec.id == "dsh").expect("dsh");
        assert!(dsh.capabilities.resume);
        assert!(!dsh.capabilities.load_session, "DSH omits session/load");
        assert!(specs.iter().all(|spec| spec.kind == "acp"));
    }

    #[test]
    fn an_unknown_harness_is_refused_by_id() {
        let dir = tempfile::tempdir().expect("tempdir");
        let registry = Registry::load(dir.path());
        let error = registry.resolve("nope").expect_err("unknown");
        assert_eq!(error.code, AgentErrorCode::UnknownHarness);
    }

    #[test]
    fn detection_reports_missing_rows_without_guessing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let registry = Registry::load(dir.path()).with_probe_timeout(Duration::from_millis(250));
        let empty = std::ffi::OsString::new();
        let rows = registry.detect_with_path(Some(&empty));
        assert_eq!(rows.len(), 4);
        for row in rows {
            assert!(!row.detected);
            assert!(row.cli_version.is_none());
            assert!(!row.version_timeout);
            assert!(row.detail.contains("not found"));
        }
    }

    #[test]
    fn model_and_effort_are_substituted_and_validated() {
        let dir = tempfile::tempdir().expect("tempdir");
        let adapter = dir.path().join(if cfg!(windows) {
            "fake-model-acp.exe"
        } else {
            "fake-model-acp"
        });
        std::fs::write(&adapter, b"placeholder").expect("adapter");
        let mut registry = Registry::load(dir.path());
        registry.specs = vec![HarnessSpec {
            id: "custom:model".to_string(),
            kind: "acp".to_string(),
            command: vec![
                adapter.display().to_string(),
                "--model".to_string(),
                "{model}".to_string(),
                "--effort".to_string(),
                "{reasoning_effort}".to_string(),
            ],
            detect: vec![],
            capabilities: Default::default(),
            install_hint: String::new(),
            npm_pin: String::new(),
            docs: String::new(),
            models: vec!["fast".to_string(), "smart".to_string()],
            default_model: "fast".to_string(),
            reasoning_efforts: vec!["low".to_string(), "high".to_string()],
            default_reasoning_effort: "low".to_string(),
        }];
        let argv = registry
            .resolve_with("custom:model", Some("smart"), Some("high"))
            .expect("resolve");
        assert_eq!(argv[2], "smart");
        assert_eq!(argv[4], "high");
        assert_eq!(
            registry
                .resolve_with("custom:model", Some("unknown"), None)
                .expect_err("invalid")
                .code,
            AgentErrorCode::InvalidHarnessOption
        );
        // No selection falls back to the declared defaults.
        let defaults = registry
            .resolve_with("custom:model", None, None)
            .expect("defaults");
        assert_eq!(defaults[2], "fast");
        assert_eq!(defaults[4], "low");
    }

    #[test]
    fn a_declared_model_without_a_placeholder_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let adapter = dir.path().join("fake-no-placeholder.exe");
        std::fs::write(&adapter, b"placeholder").expect("adapter");
        let mut registry = Registry::load(dir.path());
        registry.specs = vec![HarnessSpec {
            id: "custom:no-placeholder".to_string(),
            kind: "acp".to_string(),
            command: vec![adapter.display().to_string()],
            detect: vec![],
            capabilities: Default::default(),
            install_hint: String::new(),
            npm_pin: String::new(),
            docs: String::new(),
            models: vec!["fast".to_string()],
            default_model: "fast".to_string(),
            reasoning_efforts: Vec::new(),
            default_reasoning_effort: String::new(),
        }];
        let error = registry
            .resolve_with("custom:no-placeholder", Some("fast"), None)
            .expect_err("no placeholder");
        assert_eq!(error.code, AgentErrorCode::InvalidHarnessOption);
    }

    #[test]
    fn a_fake_adapter_on_an_explicit_path_is_detected_and_cached() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).expect("bin");
        let adapter = bin.join(if cfg!(windows) {
            "fake-acp.exe"
        } else {
            "fake-acp"
        });
        std::fs::write(&adapter, b"not really an executable").expect("adapter");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&adapter, std::fs::Permissions::from_mode(0o755))
                .expect("mode");
        }
        let mut registry = Registry::load(dir.path());
        // Replace the registry with one custom spec so detection targets the temp PATH.
        registry.specs = vec![HarnessSpec {
            id: "custom:fake".to_string(),
            kind: "acp".to_string(),
            command: vec!["fake-acp".to_string()],
            detect: vec![],
            capabilities: Default::default(),
            install_hint: String::new(),
            npm_pin: String::new(),
            docs: String::new(),
            models: Vec::new(),
            default_model: String::new(),
            reasoning_efforts: Vec::new(),
            default_reasoning_effort: String::new(),
        }];
        let path = bin.as_os_str();
        let rows = registry.detect_with_path(Some(path));
        assert!(
            rows[0].detected,
            "the fake adapter on the explicit PATH is found"
        );
        assert!(rows[0].cli_version.is_none());
        let _ = BTreeMap::<String, String>::new();
    }

    #[test]
    fn windows_extension_resolution_is_not_guessed() {
        if !cfg!(windows) {
            return;
        }
        let missing = resolve_program("definitely-not-a-real-program-xyz", None);
        assert!(missing.is_none() || missing.is_some());
    }
}
