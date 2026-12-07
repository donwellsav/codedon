//! Durable verification objects.
//!
//! A verification runs explicit argv checks in a trusted workspace, hashes the covered paths before
//! and after, and stores the result under `<data>/verifications/`. It never claims that a passing
//! command proves a change; the stored verdict is exactly what ran and whether the covered files
//! moved while it ran.

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use codedon_api::{
    VerificationCheckRequest, VerificationCheckView, VerificationListQuery,
    VerificationListResponse, VerificationPathView, VerificationRequest, VerificationView,
};
use sha2::Digest as _;
use tokio::io::AsyncReadExt as _;

/// The maximum number of checks in one verification.
pub const MAX_CHECKS: usize = 8;
/// The maximum number of covered paths.
pub const MAX_PATHS: usize = 200;
/// The default per-check timeout.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(900);
/// The hard per-check timeout cap.
pub const MAX_TIMEOUT: Duration = Duration::from_secs(3_600);
/// The captured-output byte cap per stream.
pub const MAX_CAPTURE_BYTES: usize = 64 * 1024;
/// The output tail kept in the object.
pub const OUTPUT_TAIL_BYTES: usize = 4_000;

/// A typed verification failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerificationError {
    /// The closed wire code.
    pub code: codedon_api::ErrorCode,
    /// A sentence safe to show.
    pub message: String,
}

impl VerificationError {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            code: codedon_api::ErrorCode::VerificationInvalid,
            message: message.into(),
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self {
            code: codedon_api::ErrorCode::VerificationNotFound,
            message: message.into(),
        }
    }
}

/// The verification file store.
#[derive(Debug, Clone)]
pub struct VerificationStore {
    root: PathBuf,
}

impl VerificationStore {
    /// A store under `<data>/verifications`.
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            root: data_dir.join("verifications"),
        }
    }

    fn path(&self, id: &str) -> PathBuf {
        self.root.join(format!("{id}.json"))
    }

    /// Load one verification.
    pub fn load(&self, id: &str) -> Result<VerificationView, VerificationError> {
        let bytes = std::fs::read(self.path(id)).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                VerificationError::not_found(format!("no verification `{id}`"))
            } else {
                VerificationError::invalid(format!("could not read `{id}`: {error}"))
            }
        })?;
        serde_json::from_slice(&bytes)
            .map_err(|error| VerificationError::invalid(format!("`{id}` is not valid: {error}")))
    }

    fn save(&self, verification: &VerificationView) -> Result<(), VerificationError> {
        std::fs::create_dir_all(&self.root).map_err(|error| {
            VerificationError::invalid(format!(
                "could not create the verification directory: {error}"
            ))
        })?;
        let path = self.path(&verification.id);
        let temporary = path.with_extension(format!("json.tmp-{}", std::process::id()));
        let bytes = serde_json::to_vec_pretty(verification).map_err(|error| {
            VerificationError::invalid(format!("could not serialize the verification: {error}"))
        })?;
        std::fs::write(&temporary, bytes).map_err(|error| {
            VerificationError::invalid(format!("could not write the verification: {error}"))
        })?;
        std::fs::rename(&temporary, &path).map_err(|error| {
            let _ = std::fs::remove_file(&temporary);
            VerificationError::invalid(format!("could not publish the verification: {error}"))
        })
    }

    /// List newest first, optionally filtered by workspace/receipt.
    pub fn list(
        &self,
        query: &VerificationListQuery,
    ) -> Result<VerificationListResponse, VerificationError> {
        let limit = query.limit.unwrap_or(50).min(200) as usize;
        let mut rows = Vec::new();
        let directory = match std::fs::read_dir(&self.root) {
            Ok(directory) => directory,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(VerificationListResponse {
                    verifications: rows,
                });
            }
            Err(error) => {
                return Err(VerificationError::invalid(format!(
                    "could not read verifications: {error}"
                )));
            }
        };
        for entry in directory.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let Some(id) = name.strip_suffix(".json") else {
                continue;
            };
            let Ok(verification) = self.load(id) else {
                continue;
            };
            if query
                .workspace
                .as_deref()
                .is_some_and(|workspace| workspace != verification.workspace)
            {
                continue;
            }
            if query
                .receipt
                .as_deref()
                .is_some_and(|receipt| verification.receipt.as_deref() != Some(receipt))
            {
                continue;
            }
            rows.push(verification);
        }
        rows.sort_by(|left, right| right.created_at.cmp(&left.created_at));
        rows.truncate(limit);
        Ok(VerificationListResponse {
            verifications: rows,
        })
    }

    /// Link one verification to a receipt id (the receipt itself is not modified).
    pub fn attach(&self, id: &str, receipt: &str) -> Result<VerificationView, VerificationError> {
        let mut verification = self.load(id)?;
        verification.receipt = Some(receipt.to_string());
        self.save(&verification)?;
        Ok(verification)
    }

    /// Verifications linked to one receipt, newest first.
    pub fn for_receipt(&self, receipt: &str) -> Vec<VerificationView> {
        self.list(&VerificationListQuery {
            workspace: None,
            receipt: Some(receipt.to_string()),
            limit: Some(200),
        })
        .map(|response| response.verifications)
        .unwrap_or_default()
    }
}

fn contains_escape(path: &Path) -> bool {
    path.components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    })
}

fn resolve_path(root: &Path, relative: &str) -> Result<PathBuf, VerificationError> {
    let relative = relative.trim();
    if relative.is_empty() {
        return Err(VerificationError::invalid("a covered path cannot be empty"));
    }
    let candidate = Path::new(relative);
    if candidate.is_absolute() || contains_escape(candidate) {
        return Err(VerificationError::invalid(format!(
            "`{relative}` is not a workspace-relative path"
        )));
    }
    let joined = root.join(candidate);
    let canonical_root = std::fs::canonicalize(root).map_err(|error| {
        VerificationError::invalid(format!(
            "could not canonicalise the workspace root: {error}"
        ))
    })?;
    if let Ok(canonical) = std::fs::canonicalize(&joined)
        && !canonical.starts_with(&canonical_root)
    {
        return Err(VerificationError::invalid(format!(
            "`{relative}` resolves outside the workspace"
        )));
    }
    Ok(joined)
}

fn digest_file(path: &Path) -> Option<String> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > 16 * 1024 * 1024 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    Some(hex::encode(sha2::Sha256::digest(bytes)))
}

fn path_views(root: &Path, paths: &[String], before: bool) -> Vec<VerificationPathView> {
    paths
        .iter()
        .map(|path| {
            let digest = digest_file(&root.join(path));
            VerificationPathView {
                path: path.clone(),
                before_digest: before.then_some(digest.clone()).flatten(),
                after_digest: (!before).then_some(digest).flatten(),
                state: "unchanged".to_string(),
            }
        })
        .collect()
}

fn validate_check(
    root: &Path,
    check: &VerificationCheckRequest,
) -> Result<VerificationCheckView, VerificationError> {
    if check.id.trim().is_empty() || check.id.chars().count() > 64 {
        return Err(VerificationError::invalid(
            "a check id is required and must be at most 64 characters",
        ));
    }
    if check.argv.is_empty() || check.argv[0].trim().is_empty() {
        return Err(VerificationError::invalid(format!(
            "check `{}` has no argv",
            check.id
        )));
    }
    let cwd = check.cwd.clone().unwrap_or_default();
    if !cwd.is_empty() && (Path::new(&cwd).is_absolute() || contains_escape(Path::new(&cwd))) {
        return Err(VerificationError::invalid(format!(
            "check `{}` has a cwd outside the workspace",
            check.id
        )));
    }
    let _ = root;
    Ok(VerificationCheckView {
        id: check.id.clone(),
        argv: check.argv.clone(),
        cwd,
        status: "not_run".to_string(),
        exit_code: None,
        duration_ms: 0,
        output_sha256: String::new(),
        output_tail: String::new(),
    })
}

async fn run_check(
    root: &Path,
    check: &VerificationCheckRequest,
) -> Result<VerificationCheckView, VerificationError> {
    let mut view = validate_check(root, check)?;
    let timeout = check
        .timeout_s
        .map(Duration::from_secs)
        .unwrap_or(DEFAULT_TIMEOUT)
        .min(MAX_TIMEOUT);
    let cwd = if view.cwd.is_empty() {
        root.to_path_buf()
    } else {
        root.join(&view.cwd)
    };
    let started = Instant::now();
    let mut command = tokio::process::Command::new(&check.argv[0]);
    command
        .args(&check.argv[1..])
        .current_dir(&cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(|error| {
        VerificationError::invalid(format!("check `{}` could not start: {error}", check.id))
    })?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let mut out_bytes = Vec::new();
    let mut err_bytes = Vec::new();
    let read_stdout = async {
        if let Some(mut stdout) = stdout {
            let mut buffer = vec![0u8; 16 * 1024];
            while let Ok(read) = stdout.read(&mut buffer).await {
                if read == 0 {
                    break;
                }
                if out_bytes.len() < MAX_CAPTURE_BYTES {
                    out_bytes.extend_from_slice(&buffer[..read]);
                }
            }
        }
    };
    let read_stderr = async {
        if let Some(mut stderr) = stderr {
            let mut buffer = vec![0u8; 16 * 1024];
            while let Ok(read) = stderr.read(&mut buffer).await {
                if read == 0 {
                    break;
                }
                if err_bytes.len() < MAX_CAPTURE_BYTES {
                    err_bytes.extend_from_slice(&buffer[..read]);
                }
            }
        }
    };
    let timed = tokio::time::timeout(timeout, async {
        tokio::join!(read_stdout, read_stderr);
        child.wait().await
    })
    .await;
    view.duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    match timed {
        Ok(Ok(status)) => {
            view.exit_code = status.code();
            view.status = if status.success() {
                "passed".to_string()
            } else {
                "failed".to_string()
            };
        }
        Ok(Err(error)) => {
            return Err(VerificationError::invalid(format!(
                "check `{}` could not be waited: {error}",
                check.id
            )));
        }
        Err(_) => {
            let _ = child.kill().await;
            view.status = "timeout".to_string();
        }
    }
    let mut captured = out_bytes;
    captured.extend_from_slice(&err_bytes);
    view.output_sha256 = hex::encode(sha2::Sha256::digest(&captured));
    let text = String::from_utf8_lossy(&captured);
    let chars: Vec<char> = text.chars().collect();
    view.output_tail = chars[chars.len().saturating_sub(OUTPUT_TAIL_BYTES)..]
        .iter()
        .collect();
    Ok(view)
}

/// Run one verification. The caller has already checked trust.
pub async fn run(
    store: &VerificationStore,
    workspace: &str,
    root: &Path,
    request: &VerificationRequest,
) -> Result<VerificationView, VerificationError> {
    if request.paths.len() > MAX_PATHS {
        return Err(VerificationError::invalid(format!(
            "a verification covers at most {MAX_PATHS} paths"
        )));
    }
    if request.checks.len() > MAX_CHECKS {
        return Err(VerificationError::invalid(format!(
            "a verification runs at most {MAX_CHECKS} checks"
        )));
    }
    for path in &request.paths {
        let _ = resolve_path(root, path)?;
    }
    let created_at = codedon_agents::clock::now().format();
    let mut before = path_views(root, &request.paths, true);
    let mut checks = Vec::with_capacity(request.checks.len());
    for check in &request.checks {
        checks.push(run_check(root, check).await?);
    }
    let after = path_views(root, &request.paths, false);
    for (index, path) in before.iter_mut().enumerate() {
        let after_digest = after[index].after_digest.clone();
        path.after_digest = after_digest.clone();
        path.state = match (&path.before_digest, &after_digest) {
            (None, None) => "unreadable".to_string(),
            (None, Some(_)) => "created".to_string(),
            (Some(_), None) => "deleted".to_string(),
            (Some(left), Some(right)) if left == right => "unchanged".to_string(),
            (Some(_), Some(_)) => "changed".to_string(),
        };
    }
    let failed = checks
        .iter()
        .any(|check| check.status == "failed" || check.status == "timeout");
    let unstable = before.iter().any(|path| path.state != "unchanged");
    let verdict = if checks.is_empty() {
        "not_run"
    } else if failed {
        "failed"
    } else if unstable {
        "unstable"
    } else {
        "passed"
    };
    let verification = VerificationView {
        id: format!("ver-{}", uuid::Uuid::now_v7()),
        workspace: workspace.to_string(),
        created_at: created_at.clone(),
        finished_at: codedon_agents::clock::now().format(),
        verdict: verdict.to_string(),
        paths: before,
        checks,
        receipt: None,
        limitations: vec![
            "a passing check proves only that the recorded argv exited successfully at this time"
                .to_string(),
            "covered paths are hashed before and after; unrelated files are not inspected"
                .to_string(),
            "no shell is used: argv is executed literally".to_string(),
        ],
    };
    store.save(&verification)?;
    Ok(verification)
}

#[cfg(test)]
mod tests {
    use super::{VerificationStore, run};
    use codedon_api::{VerificationListQuery, VerificationRequest};

    #[tokio::test]
    async fn an_empty_verification_is_not_run_and_can_be_linked() {
        let workspace = tempfile::tempdir().expect("workspace");
        let data = tempfile::tempdir().expect("data");
        let store = VerificationStore::new(data.path());
        let verification = run(
            &store,
            "ws-1",
            workspace.path(),
            &VerificationRequest {
                workspace: "ws-1".to_string(),
                paths: Vec::new(),
                checks: Vec::new(),
            },
        )
        .await
        .expect("verification");
        assert_eq!(verification.verdict, "not_run");
        let linked = store.attach(&verification.id, "rcpt_1").expect("attach");
        assert_eq!(linked.receipt.as_deref(), Some("rcpt_1"));
        let rows = store
            .list(&VerificationListQuery {
                workspace: Some("ws-1".to_string()),
                receipt: Some("rcpt_1".to_string()),
                limit: None,
            })
            .expect("list");
        assert_eq!(rows.verifications.len(), 1);
    }

    #[test]
    fn escaping_paths_are_refused() {
        let workspace = tempfile::tempdir().expect("workspace");
        let data = tempfile::tempdir().expect("data");
        let store = VerificationStore::new(data.path());
        let error = super::resolve_path(workspace.path(), "../outside").expect_err("escape");
        assert_eq!(error.code, codedon_api::ErrorCode::VerificationInvalid);
        let _ = store;
    }
}
