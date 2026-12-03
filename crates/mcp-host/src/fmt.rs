//! The format sidecar: `fmtmcp` under `tools/fmt/`, driven over MCP stdio.
//!
//! The sidecar is **our build** of the vendored craft-* format crates and exposes exactly five
//! tools ([`FORMAT_TOOLS`]). It is a separate cargo workspace (like `vendor/terminald`) for two
//! reasons, both measured in the research record: the format closure has its own advisory surface
//! and its own `Cargo.lock`, and a `format!`-arbitrary parser must not be able to take the daemon
//! down (a panic/OOM is a dead child the engine respawns, not a dead `codedond`).
//!
//! The engine keeps **one** connection for its lifetime; `POST /v1/convert` and `GET
//! /v1/convert/capabilities` use the same session, and the engine reads/writes only inside the
//! workspace roots the sidecar was spawned with.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rmcp::model::JsonObject;
use serde_json::{Value, json};

use crate::spawn::ChildSpec;
use crate::stdio::{StdioConnection, object_from};
use crate::{Era, HostError, ToolCallResult, truncate};

/// The five tools the sidecar declares (the old `fmt_*` surface, unchanged).
pub const FORMAT_TOOLS: [&str; 5] = [
    "fmt_detect",
    "fmt_inspect",
    "fmt_extract_text",
    "fmt_convert",
    "fmt_capabilities",
];

/// The largest input one conversion accepts (5 MiB; the old `/api/convert` cap).
pub const MAX_CONVERT_INPUT: usize = 5 * 1024 * 1024;
/// The conversion clock (120 s; a hostile docx must not hang the route).
pub const CONVERT_TIMEOUT: Duration = Duration::from_secs(120);
/// The largest output file one conversion reads back (64 MiB).
pub const MAX_CONVERT_OUTPUT: u64 = 64 * 1024 * 1024;
/// The old route's filename rule: a bare name with an allowed extension, no path components.
pub fn valid_convert_filename(name: &str) -> bool {
    if name.is_empty() || name.len() > 121 {
        return false;
    }
    if name.contains(['/', '\\', ':', '\0']) || name.starts_with('.') {
        return false;
    }
    let mut chars = name.chars();
    let first_ok = chars.next().is_some_and(|ch| ch.is_ascii_alphanumeric());
    if !first_ok {
        return false;
    }
    let allowed = name
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, ' ' | '.' | '_' | '-'));
    if !allowed {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    ["docx", "md", "html", "htm"]
        .iter()
        .any(|extension| lower.ends_with(&format!(".{extension}")))
}

/// The sidecar's location and roots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidecarConfig {
    /// The `fmtmcp` binary (the staged sidecar, `CODEDON_FMTMCP_BIN`, or `tools/fmt/target/<…>`).
    pub program: PathBuf,
    /// The trusted workspace the sidecar may read (the engine's workspace registry root).
    pub read_root: PathBuf,
    /// The trusted workspace the sidecar may write (`fmt_convert`'s `out`).
    pub write_root: PathBuf,
    /// The sidecar's cwd (the data dir's tool directory; never the user's project).
    pub data_dir: PathBuf,
}

impl SidecarConfig {
    /// Build a config; the roots must be directories the engine resolved.
    pub fn new(
        program: impl Into<PathBuf>,
        read_root: impl Into<PathBuf>,
        write_root: impl Into<PathBuf>,
        data_dir: impl Into<PathBuf>,
    ) -> Self {
        Self {
            program: program.into(),
            read_root: read_root.into(),
            write_root: write_root.into(),
            data_dir: data_dir.into(),
        }
    }

    /// The argv: read/write roots are the workspace only (the data dir is never a read root).
    #[must_use]
    pub fn spec(&self) -> ChildSpec {
        let argv = vec![
            self.program.display().to_string(),
            "--read-root".to_string(),
            self.read_root.display().to_string(),
            "--write-root".to_string(),
            self.write_root.display().to_string(),
        ];
        ChildSpec::new(argv, self.data_dir.clone())
    }

    /// True when the staged binary exists and is a file.
    #[must_use]
    pub fn present(&self) -> bool {
        self.program.is_file()
    }
}

/// The engine's format service: one sidecar connection plus the two route-level operations.
pub struct FmtSidecar {
    config: SidecarConfig,
    connection: tokio::sync::Mutex<Option<StdioConnection>>,
}

impl std::fmt::Debug for FmtSidecar {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FmtSidecar")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl FmtSidecar {
    /// A sidecar handle. The connection is lazy: detection can report `missing` before a spawn.
    #[must_use]
    pub fn new(config: SidecarConfig) -> Self {
        Self {
            config,
            connection: tokio::sync::Mutex::new(None),
        }
    }

    /// The configuration (the tool card reports the path and roots).
    #[must_use]
    pub fn config(&self) -> &SidecarConfig {
        &self.config
    }

    /// Whether the sidecar binary exists.
    #[must_use]
    pub fn present(&self) -> bool {
        self.config.present()
    }

    /// Ensure a handshaken connection exists, spawning the sidecar on first use.
    async fn connection(
        &self,
    ) -> Result<tokio::sync::MutexGuard<'_, Option<StdioConnection>>, HostError> {
        let mut guard = self.connection.lock().await;
        let needs_connect = match guard.as_mut() {
            Some(connection) => !connection.child_running(),
            None => true,
        };
        if needs_connect {
            if let Some(stale) = guard.take() {
                stale.close().await;
            }
            let connection = StdioConnection::connect(self.config.spec(), Era::Legacy).await?;
            *guard = Some(connection);
        }
        Ok(guard)
    }

    /// The sidecar's identity (spawning it if needed); `None` when the binary is absent.
    pub async fn identity(&self) -> Result<crate::ServerIdentity, HostError> {
        if !self.present() {
            return Err(HostError::Spawn(format!(
                "the fmtmcp sidecar is not built at {}",
                self.config.program.display()
            )));
        }
        let guard = self.connection().await?;
        let connection = guard.as_ref().ok_or(HostError::Closed)?;
        Ok(connection.identity().clone())
    }

    /// `fmt_capabilities` (the old `GET /api/convert`).
    pub async fn capabilities(&self) -> Result<ToolCallResult, HostError> {
        self.call("fmt_capabilities", None).await
    }

    /// `fmt_detect`.
    pub async fn detect(&self, path: &Path) -> Result<ToolCallResult, HostError> {
        self.call(
            "fmt_detect",
            Some(
                json!({"path": path.to_string_lossy()})
                    .as_object()
                    .cloned()
                    .unwrap_or_default(),
            ),
        )
        .await
    }

    /// `fmt_inspect`.
    pub async fn inspect(&self, path: &Path) -> Result<ToolCallResult, HostError> {
        self.call(
            "fmt_inspect",
            Some(
                json!({"path": path.to_string_lossy()})
                    .as_object()
                    .cloned()
                    .unwrap_or_default(),
            ),
        )
        .await
    }

    /// `fmt_extract_text`.
    pub async fn extract_text(
        &self,
        path: &Path,
        max_chars: Option<u64>,
    ) -> Result<ToolCallResult, HostError> {
        let mut args = JsonObject::new();
        args.insert(
            "path".to_string(),
            Value::String(path.to_string_lossy().to_string()),
        );
        if let Some(max_chars) = max_chars {
            args.insert("max_chars".to_string(), Value::from(max_chars));
        }
        self.call("fmt_extract_text", Some(args)).await
    }

    /// `fmt_convert`: write `out` inside the sidecar's write root.
    pub async fn convert(
        &self,
        path: &Path,
        out: &Path,
        target: &str,
    ) -> Result<ToolCallResult, HostError> {
        if !matches!(target, "md" | "txt" | "html") {
            return Err(HostError::Protocol(format!(
                "unsupported conversion target `{target}`"
            )));
        }
        if !out.starts_with(&self.config.write_root) {
            return Err(HostError::Protocol(format!(
                "the conversion output {} is outside the workspace",
                out.display()
            )));
        }
        // `fmt_convert`'s wire arguments are exactly `path` and `out`: the target is the output
        // file's extension, which the sidecar infers and validates. Passing a `target` argument
        // (as the old NDJSON engine did) is refused as an unknown argument by fmtmcp 2.0.0 — the
        // real-sidecar test caught exactly that, so the extension is checked here instead.
        let extension = out.extension().and_then(std::ffi::OsStr::to_str);
        if extension != Some(target) {
            return Err(HostError::Protocol(format!(
                "the conversion output {} does not end in .{target}",
                out.display()
            )));
        }
        let mut args = JsonObject::new();
        args.insert(
            "path".to_string(),
            Value::String(path.to_string_lossy().to_string()),
        );
        args.insert(
            "out".to_string(),
            Value::String(out.to_string_lossy().to_string()),
        );
        let guard = self.connection().await?;
        let connection = guard.as_ref().ok_or(HostError::Closed)?;
        connection
            .call_tool_with_timeout("fmt_convert", Some(args), CONVERT_TIMEOUT)
            .await
    }

    async fn call(
        &self,
        tool: &str,
        arguments: Option<JsonObject>,
    ) -> Result<ToolCallResult, HostError> {
        let guard = self.connection().await?;
        let connection = guard.as_ref().ok_or(HostError::Closed)?;
        connection.call_tool(tool, arguments).await
    }

    /// Close the sidecar (engine shutdown).
    pub async fn close(&self) {
        let mut guard = self.connection.lock().await;
        if let Some(connection) = guard.take() {
            connection.close().await;
        }
    }

    /// Kill the sidecar's tree without a protocol goodbye (shutdown deadline).
    pub async fn kill(&self) {
        let mut guard = self.connection.lock().await;
        if let Some(connection) = guard.take() {
            drop(connection);
        }
    }
}

/// Convert one JSON capability result into the wire matrix (`formats`, `targets`, `limits`).
#[must_use]
pub fn capability_matrix(capabilities: &Value) -> Value {
    let mut matrix = serde_json::Map::new();
    if let Some(object) = capabilities.as_object() {
        for key in ["server", "detect", "inspect", "convert", "limits", "tools"] {
            if let Some(value) = object.get(key) {
                matrix.insert(key.to_string(), value.clone());
            }
        }
    }
    Value::Object(matrix)
}

/// Read a converted output file, bounded, and return `(text, bytes)`.
pub fn read_output(path: &Path) -> Result<(String, u64), HostError> {
    let metadata = std::fs::metadata(path)
        .map_err(|error| HostError::Transport(format!("{}: {error}", path.display())))?;
    if metadata.len() > MAX_CONVERT_OUTPUT {
        return Err(HostError::OutputTooLarge {
            limit: MAX_CONVERT_OUTPUT as usize,
        });
    }
    let bytes = std::fs::read(path)
        .map_err(|error| HostError::Transport(format!("{}: {error}", path.display())))?;
    let text = String::from_utf8_lossy(&bytes).to_string();
    Ok((truncate(&text, crate::MAX_RESULT_TEXT), metadata.len()))
}

/// A `Value` as a `JsonObject` (the sidecar's argument shape).
pub fn object(value: Value) -> Result<JsonObject, HostError> {
    object_from(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filename_rule_refuses_paths_and_unknown_extensions() {
        assert!(valid_convert_filename("report.docx"));
        assert!(valid_convert_filename("My Report v2.html"));
        assert!(valid_convert_filename("notes.md"));
        assert!(!valid_convert_filename("../escape.docx"));
        assert!(!valid_convert_filename("C:/abs/report.docx"));
        assert!(!valid_convert_filename(".hidden.md"));
        assert!(!valid_convert_filename("report.pdf"));
        assert!(!valid_convert_filename("report"));
        assert!(!valid_convert_filename(""));
        assert!(!valid_convert_filename(&"a".repeat(200)));
    }

    #[test]
    fn the_sidecar_argv_is_read_root_write_root_only() {
        let config = SidecarConfig::new("fmtmcp.exe", "C:/work", "C:/work", "C:/data/tools");
        let spec = config.spec();
        assert_eq!(spec.argv[0], "fmtmcp.exe");
        assert_eq!(spec.argv[1], "--read-root");
        assert_eq!(spec.argv[2], "C:/work");
        assert_eq!(spec.argv[3], "--write-root");
        assert!(!spec.argv.iter().any(|arg| arg == "C:/data/tools"));
        assert_eq!(spec.cwd, PathBuf::from("C:/data/tools"));
    }

    #[test]
    fn the_capability_matrix_keeps_the_server_document() {
        let capabilities = json!({
            "server": {"name": "fmtmcp", "version": "2.0.0"},
            "tools": ["fmt_detect"],
            "unknown": true
        });
        let matrix = capability_matrix(&capabilities);
        assert!(matrix.get("server").is_some());
        assert!(matrix.get("tools").is_some());
        assert!(matrix.get("unknown").is_none());
    }
}
