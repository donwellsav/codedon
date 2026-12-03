//! Launch/attach configuration: validation, `${…}` substitution and auto-detection.
//!
//! The engine owns the JSON files (`<data>/debug.json` and
//! `<data>/workspaces/<ws>/debug.json`); this module is the pure half so the rules are testable
//! without a filesystem:
//!
//! - a config names a registry adapter and a `launch`/`attach` request;
//! - the engine maps and validates `program`, `args`, `cwd`, `env`, `stopOnEntry` and passes every
//!   other key through to the adapter (that is how adapter-specific options keep working);
//! - `cwd` must be inside the trusted workspace root (research §8.1); an outside cwd is
//!   `dap_config_invalid`, never silently clamped;
//! - substitution resolves only `${workspaceFolder}` and the active file's `${file}`,
//!   `${relativeFile}`, `${fileBasename}`. `${env:…}`, `${input:…}` and `${command:…}` are refused by
//!   name: the first would hand the user's environment to the adapter's launch arguments, the other
//!   two need UI machinery B4 does not have (research §5.3).
//!
//! VS Code `launch.json` import is deliberately **not** here (B4b): it is a trust/UX decision, not a
//! parser.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Whether a configuration launches or attaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RequestKind {
    /// Start the debuggee under the adapter.
    Launch,
    /// Attach to an existing process (typed pid only in B4).
    Attach,
}

impl RequestKind {
    /// The DAP command name.
    #[must_use]
    pub const fn command(self) -> &'static str {
        match self {
            Self::Launch => "launch",
            Self::Attach => "attach",
        }
    }

    /// Parse the wire string.
    pub fn parse(raw: &str) -> Result<Self, ConfigError> {
        match raw {
            "launch" => Ok(Self::Launch),
            "attach" => Ok(Self::Attach),
            other => Err(ConfigError::Request(other.to_string())),
        }
    }
}

/// One stored launch configuration (the engine's `debug.json` shape).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchConfig {
    /// The display name.
    pub name: String,
    /// The registry adapter id.
    pub adapter: String,
    /// Launch or attach.
    pub request: RequestKind,
    /// The adapter's arguments (the engine validates the mapped subset, the rest passes through).
    pub config: Value,
}

/// The active editor context for `${…}` substitution.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubstitutionContext {
    /// The absolute workspace root.
    pub workspace_folder: Option<PathBuf>,
    /// The absolute path of the active file.
    pub file: Option<PathBuf>,
    /// The active file's workspace-relative path.
    pub relative_file: Option<String>,
}

/// Why a configuration is refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ConfigError {
    /// The adapter id is not in the registry.
    #[error("unknown debug adapter {0:?}")]
    UnknownAdapter(String),
    /// The request is not `launch`/`attach`.
    #[error("invalid debug request {0:?} (expected launch or attach)")]
    Request(String),
    /// The JSON is not an object.
    #[error("the launch configuration must be a JSON object")]
    NotAnObject,
    /// `cwd` escapes the workspace root.
    #[error("the configuration's cwd {cwd:?} is outside the workspace root")]
    CwdOutsideWorkspace {
        /// The refused cwd.
        cwd: String,
    },
    /// A `${…}` placeholder this build does not implement.
    #[error(
        "unsupported launch-variable {0:?}; only ${{workspaceFolder}}, ${{file}}, ${{relativeFile}} and ${{fileBasename}} are resolved"
    )]
    UnsupportedVariable(String),
    /// A `${…}` placeholder had no value in this context.
    #[error("launch-variable {0:?} has no value here")]
    UnresolvedVariable(String),
    /// A mapped field has the wrong type.
    #[error("the launch configuration field {0:?} has the wrong type")]
    FieldType(String),
    /// An attach configuration without a typed pid.
    #[error("attach needs a `processId` (or the adapter's `pid` spelling)")]
    AttachPidMissing,
    /// An attach pid that is not a positive integer.
    #[error("attach `processId` must be a positive integer")]
    AttachPidInvalid,
    /// The program path is empty.
    #[error("the launch configuration has an empty `program`")]
    ProgramEmpty,
}

/// The validated subset the engine maps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ValidatedConfig {
    /// The absolute program path, after substitution.
    pub program: Option<PathBuf>,
    /// The debuggee arguments.
    pub args: Vec<String>,
    /// The working directory (inside the workspace).
    pub cwd: PathBuf,
    /// Environment overrides for the *debuggee* (not the adapter process).
    pub env: BTreeMap<String, String>,
    /// Stop on entry.
    pub stop_on_entry: Option<bool>,
    /// The typed attach pid (attach only).
    pub process_id: Option<u32>,
    /// The full config with substitution applied, passed to the adapter.
    pub passthrough: Value,
}

/// The largest accepted program/env/config strings (a guard, not a policy).
const MAX_STRING: usize = 64 * 1024;

/// Validate one configuration against the workspace root and resolve its `${…}` placeholders.
pub fn validate(
    config: &LaunchConfig,
    workspace_root: &Path,
    context: &SubstitutionContext,
) -> Result<ValidatedConfig, ConfigError> {
    if crate::detect::descriptor(&config.adapter).is_none() {
        return Err(ConfigError::UnknownAdapter(config.adapter.clone()));
    }
    let object = config.config.as_object().ok_or(ConfigError::NotAnObject)?;
    let mut substituted = serde_json::Map::new();
    for (key, value) in object {
        substituted.insert(key.clone(), substitute_value(value, context)?);
    }
    let passthrough = Value::Object(substituted.clone());

    let cwd = match substituted.get("cwd") {
        Some(Value::String(raw)) if !raw.is_empty() => PathBuf::from(raw),
        Some(Value::Null) | None => workspace_root.to_path_buf(),
        Some(_) => return Err(ConfigError::FieldType("cwd".into())),
    };
    let cwd = if cwd.is_absolute() {
        cwd
    } else {
        workspace_root.join(cwd)
    };
    if !is_inside(workspace_root, &cwd) {
        return Err(ConfigError::CwdOutsideWorkspace {
            cwd: cwd.to_string_lossy().to_string(),
        });
    }

    let program = match substituted.get("program") {
        Some(Value::String(raw)) => {
            if raw.is_empty() {
                return Err(ConfigError::ProgramEmpty);
            }
            if raw.len() > MAX_STRING {
                return Err(ConfigError::FieldType("program".into()));
            }
            let path = PathBuf::from(raw);
            Some(if path.is_absolute() {
                path
            } else {
                workspace_root.join(path)
            })
        }
        Some(Value::Null) | None => None,
        Some(_) => return Err(ConfigError::FieldType("program".into())),
    };

    let mut args = Vec::new();
    match substituted.get("args") {
        Some(Value::Array(values)) => {
            for value in values {
                let Some(text) = value.as_str() else {
                    return Err(ConfigError::FieldType("args".into()));
                };
                args.push(text.to_string());
            }
        }
        Some(Value::Null) | None => {}
        Some(_) => return Err(ConfigError::FieldType("args".into())),
    }

    let mut env = BTreeMap::new();
    match substituted.get("env") {
        Some(Value::Object(values)) => {
            for (key, value) in values {
                let Some(text) = value.as_str() else {
                    return Err(ConfigError::FieldType("env".into()));
                };
                env.insert(key.clone(), text.to_string());
            }
        }
        Some(Value::Null) | None => {}
        Some(_) => return Err(ConfigError::FieldType("env".into())),
    }

    let stop_on_entry = match substituted
        .get("stopOnEntry")
        .or(substituted.get("stopAtEntry"))
    {
        Some(Value::Bool(flag)) => Some(*flag),
        Some(Value::Null) | None => None,
        Some(_) => return Err(ConfigError::FieldType("stopOnEntry".into())),
    };

    let process_id = match config.request {
        RequestKind::Attach => {
            // DAP vendors spell the attach target differently: debugpy/dlv/netcoredbg use
            // `processId`, while lldb-dap/codelldb use `pid`. Both are the same typed positive
            // integer; a configuration that supplies both must agree (the adapter receives the
            // passthrough map unchanged, so a contradiction would be sent to the adapter).
            let process_id = substituted
                .get("processId")
                .filter(|value| !value.is_null());
            let pid = substituted.get("pid").filter(|value| !value.is_null());
            let Some(value) = process_id.or(pid) else {
                return Err(ConfigError::AttachPidMissing);
            };
            if let (Some(left), Some(right)) = (process_id, pid)
                && left != right
            {
                return Err(ConfigError::AttachPidInvalid);
            }
            let Some(pid) = value.as_u64() else {
                return Err(ConfigError::AttachPidInvalid);
            };
            let Ok(pid) = u32::try_from(pid) else {
                return Err(ConfigError::AttachPidInvalid);
            };
            if pid == 0 {
                return Err(ConfigError::AttachPidInvalid);
            }
            Some(pid)
        }
        RequestKind::Launch => None,
    };

    Ok(ValidatedConfig {
        program,
        args,
        cwd,
        env,
        stop_on_entry,
        process_id,
        passthrough,
    })
}

fn is_inside(root: &Path, candidate: &Path) -> bool {
    let root = normalize(root);
    let candidate = normalize(candidate);
    candidate == root || candidate.starts_with(&root)
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn substitute_value(value: &Value, context: &SubstitutionContext) -> Result<Value, ConfigError> {
    match value {
        Value::String(text) => Ok(Value::String(substitute_string(text, context)?)),
        Value::Array(items) => items
            .iter()
            .map(|item| substitute_value(item, context))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array),
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, item) in map {
                out.insert(key.clone(), substitute_value(item, context)?);
            }
            Ok(Value::Object(out))
        }
        other => Ok(other.clone()),
    }
}

/// Resolve the supported `${…}` placeholders in one string.
pub fn substitute_string(text: &str, context: &SubstitutionContext) -> Result<String, ConfigError> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        let Some(end) = after.find('}') else {
            // A literal `${` with no close is left alone; it is not a variable we can name.
            out.push_str(after);
            return Ok(out);
        };
        let expression = &after[2..end];
        out.push_str(&resolve_expression(expression, context)?);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn resolve_expression(
    expression: &str,
    context: &SubstitutionContext,
) -> Result<String, ConfigError> {
    match expression {
        "workspaceFolder" => context
            .workspace_folder
            .as_ref()
            .map(|path| path.to_string_lossy().to_string())
            .ok_or_else(|| ConfigError::UnresolvedVariable("${workspaceFolder}".into())),
        "file" => context
            .file
            .as_ref()
            .map(|path| path.to_string_lossy().to_string())
            .ok_or_else(|| ConfigError::UnresolvedVariable("${file}".into())),
        "relativeFile" => context
            .relative_file
            .clone()
            .ok_or_else(|| ConfigError::UnresolvedVariable("${relativeFile}".into())),
        "fileBasename" => context
            .file
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().to_string())
            .ok_or_else(|| ConfigError::UnresolvedVariable("${fileBasename}".into())),
        other => Err(ConfigError::UnsupportedVariable(format!("${{{other}}}"))),
    }
}

/// One auto-detected configuration suggestion (never auto-run; the user picks it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedConfig {
    /// The adapter id.
    pub adapter: &'static str,
    /// The configuration name.
    pub name: String,
    /// The request.
    pub request: RequestKind,
    /// The config object.
    pub config: Value,
    /// The detection basis (a sentence the UI shows).
    pub basis: String,
}

/// Auto-detect a launch configuration from a workspace listing.
///
/// Priority is the old product's (research §5.3): Cargo → Python entry → .NET project → Go `main`.
/// A project that is not built is refused honestly (`target/debug/<name>` is named; the user must
/// build first) rather than guessed.
#[must_use]
pub fn detect_workspace(root: &Path, entries: &[String]) -> Option<DetectedConfig> {
    let has = |name: &str| entries.iter().any(|entry| entry == name);
    let any_ending = |suffix: &str| entries.iter().any(|entry| entry.ends_with(suffix));

    if has("Cargo.toml") {
        let package = read_cargo_package(root);
        let binary = package.unwrap_or_else(|| "app".to_string());
        let executable = root
            .join("target")
            .join("debug")
            .join(format!("{binary}{}", std::env::consts::EXE_SUFFIX));
        let built = executable.is_file();
        return Some(DetectedConfig {
            adapter: "lldb-dap",
            name: format!("Rust: {binary}"),
            request: RequestKind::Launch,
            config: serde_json::json!({
                "program": executable.to_string_lossy(),
                "args": [],
                "cwd": "${workspaceFolder}",
            }),
            basis: match built {
                true => "Cargo.toml: target/debug binary found".to_string(),
                false => format!(
                    "Cargo.toml: {} was not built yet — run `cargo build` first",
                    executable.to_string_lossy()
                ),
            },
        });
    }
    if has("pyproject.toml") || has("setup.py") || has("requirements.txt") || any_ending(".py") {
        let program = ["main.py", "app.py", "run.py", "__main__.py", "cli.py"]
            .iter()
            .find(|name| has(name))
            .map(|name| (*name).to_string())
            .or_else(|| entries.iter().find(|entry| entry.ends_with(".py")).cloned());
        if let Some(program) = program {
            return Some(DetectedConfig {
                adapter: "python",
                name: format!("Python: {program}"),
                request: RequestKind::Launch,
                config: serde_json::json!({
                    "program": program,
                    "args": [],
                    "cwd": "${workspaceFolder}",
                    "console": "internalConsole",
                }),
                basis: "a Python entry file was found".to_string(),
            });
        }
    }
    if any_ending(".csproj") || any_ending(".sln") {
        return Some(DetectedConfig {
            adapter: "dotnet",
            name: "NET: project".to_string(),
            request: RequestKind::Launch,
            config: serde_json::json!({
                "program": "",
                "args": [],
                "cwd": "${workspaceFolder}",
            }),
            basis: "a .csproj/.sln was found; set `program` to the built assembly".to_string(),
        });
    }
    if has("go.mod") {
        return Some(DetectedConfig {
            adapter: "go",
            name: "Go: main package".to_string(),
            request: RequestKind::Launch,
            config: serde_json::json!({
                "mode": "debug",
                "program": "${workspaceFolder}",
                "cwd": "${workspaceFolder}",
            }),
            basis: "go.mod was found".to_string(),
        });
    }
    None
}

fn read_cargo_package(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join("Cargo.toml")).ok()?;
    let mut package = None;
    let mut in_package = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if in_package
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "name"
        {
            package = Some(value.trim().trim_matches('"').to_string());
        }
    }
    package
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(root: &str) -> SubstitutionContext {
        SubstitutionContext {
            workspace_folder: Some(PathBuf::from(root)),
            file: Some(PathBuf::from(root).join("src/main.py")),
            relative_file: Some("src/main.py".to_string()),
        }
    }

    fn config(adapter: &str, request: RequestKind, value: Value) -> LaunchConfig {
        LaunchConfig {
            name: "test".into(),
            adapter: adapter.into(),
            request,
            config: value,
        }
    }

    #[test]
    fn a_valid_launch_config_resolves_the_supported_variables() {
        let root = if cfg!(windows) {
            "C:/work/proj"
        } else {
            "/work/proj"
        };
        let config = config(
            "python",
            RequestKind::Launch,
            serde_json::json!({
                "program": "${workspaceFolder}/main.py",
                "args": ["--flag", "${fileBasename}"],
                "cwd": "${workspaceFolder}",
                "env": { "MODE": "debug" },
                "stopOnEntry": true,
                "justMyCode": false,
            }),
        );
        let validated = validate(&config, Path::new(root), &context(root)).expect("valid");
        assert_eq!(
            validated.program.expect("program").to_string_lossy(),
            format!("{root}/main.py")
        );
        assert_eq!(validated.args, vec!["--flag", "main.py"]);
        assert_eq!(validated.env.get("MODE").map(String::as_str), Some("debug"));
        assert_eq!(validated.stop_on_entry, Some(true));
        // Unknown adapter-specific keys pass through.
        assert_eq!(validated.passthrough["justMyCode"], false);
    }

    #[test]
    fn unsupported_and_unresolved_variables_are_named_refusals() {
        let root = if cfg!(windows) {
            "C:/work/proj"
        } else {
            "/work/proj"
        };
        for (text, expected) in [
            ("${env:HOME}", "unsupported"),
            ("${input:name}", "unsupported"),
            ("${command:build}", "unsupported"),
        ] {
            let error = substitute_string(text, &context(root)).expect_err(text);
            assert!(error.to_string().contains(expected), "{text}: {error}");
        }
        let empty = SubstitutionContext::default();
        let error = substitute_string("${file}", &empty).expect_err("unresolved");
        assert!(matches!(error, ConfigError::UnresolvedVariable(_)));
    }

    #[test]
    fn a_cwd_outside_the_workspace_is_refused() {
        let root = if cfg!(windows) {
            "C:/work/proj"
        } else {
            "/work/proj"
        };
        let config = config(
            "python",
            RequestKind::Launch,
            serde_json::json!({ "program": "main.py", "cwd": "../outside" }),
        );
        let error = validate(&config, Path::new(root), &context(root)).expect_err("outside");
        assert!(matches!(error, ConfigError::CwdOutsideWorkspace { .. }));
    }

    #[test]
    fn attach_requires_a_positive_typed_pid() {
        let root = if cfg!(windows) {
            "C:/work/proj"
        } else {
            "/work/proj"
        };
        let missing = config(
            "dotnet",
            RequestKind::Attach,
            serde_json::json!({ "cwd": "${workspaceFolder}" }),
        );
        assert!(matches!(
            validate(&missing, Path::new(root), &context(root)),
            Err(ConfigError::AttachPidMissing)
        ));
        let zero = config(
            "dotnet",
            RequestKind::Attach,
            serde_json::json!({ "processId": 0, "cwd": "${workspaceFolder}" }),
        );
        assert!(matches!(
            validate(&zero, Path::new(root), &context(root)),
            Err(ConfigError::AttachPidInvalid)
        ));
        let valid = config(
            "dotnet",
            RequestKind::Attach,
            serde_json::json!({ "processId": 4242, "cwd": "${workspaceFolder}" }),
        );
        let validated = validate(&valid, Path::new(root), &context(root)).expect("valid");
        assert_eq!(validated.process_id, Some(4242));
        // lldb-dap/codelldb spell the same field `pid`; both spellings are one typed pid.
        let native = config(
            "lldb-dap",
            RequestKind::Attach,
            serde_json::json!({ "pid": 4242, "cwd": "${workspaceFolder}" }),
        );
        let validated =
            validate(&native, Path::new(root), &context(root)).expect("valid pid alias");
        assert_eq!(validated.process_id, Some(4242));
        assert_eq!(validated.passthrough["pid"], 4242);
        // Both spellings are accepted only when they agree.
        let agree = config(
            "dotnet",
            RequestKind::Attach,
            serde_json::json!({ "processId": 4242, "pid": 4242 }),
        );
        assert_eq!(
            validate(&agree, Path::new(root), &context(root))
                .expect("agreeing spellings")
                .process_id,
            Some(4242)
        );
        let conflict = config(
            "dotnet",
            RequestKind::Attach,
            serde_json::json!({ "processId": 4242, "pid": 7 }),
        );
        assert!(matches!(
            validate(&conflict, Path::new(root), &context(root)),
            Err(ConfigError::AttachPidInvalid)
        ));
    }

    #[test]
    fn an_unknown_adapter_is_refused() {
        let root = if cfg!(windows) {
            "C:/work/proj"
        } else {
            "/work/proj"
        };
        let config = config("not-real", RequestKind::Launch, serde_json::json!({}));
        assert!(matches!(
            validate(&config, Path::new(root), &context(root)),
            Err(ConfigError::UnknownAdapter(_))
        ));
    }
}
