//! The `fs/*` gate: the only genuinely enforced write boundary for ACP.
//!
//! `fs/read_text_file` / `fs/write_text_file` are performed by the engine, so confinement is real
//! *here* — which is also why the docs must say it is **not** a sandbox around the adapter process
//! (`step-10 §4.7`). Every rule below is a gate test (G10-5); the path/secret logic is reused from
//! `codedon-core`'s step-5 security suite (`secret::classify_path` / `secret::classify_content`),
//! never re-implemented.
//!
//! Refusal codes are ACP JSON-RPC error codes, because an adapter sees them:
//!
//! | code | meaning |
//! | --- | --- |
//! | `-31001` | outside the session root / symlink escaping / VCS internals |
//! | `-31002` | a credential-shaped path or content |
//! | `-31003` | binary or non-UTF-8 |
//! | `-31004` | over the 1 MiB cap |
//! | `-32002` | not found, or malformed params |
//! | `-32602` | invalid params (wrong types) |

use std::path::{Path, PathBuf};

use codedon_core::secret;
use codedon_model::{PathStyle, RootRelativePath};

/// The 1 MiB read/write cap for an ACP `fs/*` operation.
pub const FS_CAP_BYTES: usize = 1024 * 1024;
/// The binary sniff window.
pub const BINARY_SNIFF_BYTES: usize = 8 * 1024;

/// A refusal from the gate: a JSON-RPC code and a sentence.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct FsRefusal {
    /// The JSON-RPC error code the adapter receives.
    pub code: i64,
    /// A sentence the model can act on.
    pub message: String,
}

impl FsRefusal {
    /// Outside the session root (`-31001`).
    #[must_use]
    pub fn outside_root(message: impl Into<String>) -> Self {
        Self {
            code: -31001,
            message: message.into(),
        }
    }

    /// A credential-shaped path/content (`-31002`).
    #[must_use]
    pub fn secret(message: impl Into<String>) -> Self {
        Self {
            code: -31002,
            message: message.into(),
        }
    }

    /// Binary/non-UTF-8 content (`-31003`).
    #[must_use]
    pub fn binary(message: impl Into<String>) -> Self {
        Self {
            code: -31003,
            message: message.into(),
        }
    }

    /// Over the cap (`-31004`).
    #[must_use]
    pub fn too_large(bytes: usize) -> Self {
        Self {
            code: -31004,
            message: format!("the file is {bytes} bytes; the fs cap is {FS_CAP_BYTES}"),
        }
    }

    /// Not found (`-32002`).
    #[must_use]
    pub fn not_found(message: impl Into<String>) -> Self {
        Self {
            code: -32002,
            message: message.into(),
        }
    }

    /// Invalid params (`-32602`).
    #[must_use]
    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self {
            code: -32602,
            message: message.into(),
        }
    }
}

/// The result of a gated read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatedRead {
    /// The text that was read (windowed when `line`/`limit` were supplied).
    pub content: String,
    /// The absolute path that was read.
    pub path: PathBuf,
    /// Whether a line window cut the file.
    pub windowed: bool,
}

/// The result of a gated write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatedWrite {
    /// The absolute path that was written.
    pub path: PathBuf,
    /// The number of bytes written.
    pub bytes: usize,
    /// True when the file did not exist before.
    pub created: bool,
}

/// Resolve an absolute path inside `root`, refusing escapes, symlinks and VCS internals.
pub fn resolve(root: &Path, requested: &Path) -> Result<PathBuf, FsRefusal> {
    if requested.as_os_str().is_empty() {
        return Err(FsRefusal::invalid_params("the path is empty"));
    }
    if !requested.is_absolute() {
        return Err(FsRefusal::invalid_params(format!(
            "`{}` is not absolute",
            requested.display()
        )));
    }
    for component in requested.components() {
        let text = component.as_os_str().to_string_lossy();
        if matches!(text.as_ref(), ".git" | ".hg" | ".svn") {
            return Err(FsRefusal::outside_root(
                "the path names a version-control internal directory",
            ));
        }
    }
    let root_real = std::fs::canonicalize(root).map_err(|error| {
        FsRefusal::not_found(format!(
            "the session root `{}` is not accessible: {error}",
            root.display()
        ))
    })?;
    // Realpath the nearest existing ancestor, then append the missing tail lexically. This is the
    // `mutation_target` rule from step 5: a to-be-created file cannot be canonicalized itself.
    let mut existing = requested.to_path_buf();
    let mut missing: Vec<std::ffi::OsString> = Vec::new();
    loop {
        match std::fs::canonicalize(&existing) {
            Ok(real) => {
                let mut resolved = real;
                for part in missing.iter().rev() {
                    resolved.push(part);
                }
                if !resolved.starts_with(&root_real) {
                    return Err(FsRefusal::outside_root(format!(
                        "`{}` resolves outside the session folder",
                        requested.display()
                    )));
                }
                if let Ok(metadata) = std::fs::symlink_metadata(&resolved)
                    && metadata.file_type().is_symlink()
                {
                    return Err(FsRefusal::outside_root(format!(
                        "`{}` is a symlink; the fs gate never follows links",
                        resolved.display()
                    )));
                }
                return Ok(resolved);
            }
            Err(_) => {
                let Some(name) = existing.file_name().map(|name| name.to_os_string()) else {
                    return Err(FsRefusal::not_found(format!(
                        "`{}` cannot be resolved",
                        requested.display()
                    )));
                };
                if !existing.pop() {
                    return Err(FsRefusal::not_found(format!(
                        "`{}` cannot be resolved",
                        requested.display()
                    )));
                }
                missing.push(name);
            }
        }
    }
}

fn relative_for_secret(root: &Path, resolved: &Path) -> Option<RootRelativePath> {
    let root_real = std::fs::canonicalize(root).ok()?;
    let relative = resolved.strip_prefix(&root_real).ok()?;
    let text = relative.to_string_lossy().replace('\\', "/");
    RootRelativePath::parse_with_style(&text, PathStyle::Posix).ok()
}

fn secret_refusal(root: &Path, resolved: &Path) -> Option<FsRefusal> {
    let relative = relative_for_secret(root, resolved)?;
    secret::classify_path(&relative, cfg!(windows)).map(|hit| {
        FsRefusal::secret(format!(
            "`{}` is refused by the credential classifier (rule `{}`); use an explicit user action",
            resolved.display(),
            hit.rule
        ))
    })
}

fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(BINARY_SNIFF_BYTES).any(|byte| *byte == 0)
}

/// Read a text file through the gate.
pub fn read_text(
    root: &Path,
    requested: &Path,
    line: Option<u32>,
    limit: Option<u32>,
) -> Result<GatedRead, FsRefusal> {
    let resolved = resolve(root, requested)?;
    if let Some(refusal) = secret_refusal(root, &resolved) {
        return Err(refusal);
    }
    let metadata = std::fs::metadata(&resolved)
        .map_err(|_| FsRefusal::not_found(format!("`{}` does not exist", resolved.display())))?;
    if !metadata.is_file() {
        return Err(FsRefusal::invalid_params(format!(
            "`{}` is not a regular file",
            resolved.display()
        )));
    }
    if metadata.len() > FS_CAP_BYTES as u64 {
        return Err(FsRefusal::too_large(metadata.len() as usize));
    }
    let bytes = std::fs::read(&resolved).map_err(|error| {
        FsRefusal::not_found(format!("cannot read `{}`: {error}", resolved.display()))
    })?;
    if looks_binary(&bytes) {
        return Err(FsRefusal::binary(format!(
            "`{}` is binary",
            resolved.display()
        )));
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| FsRefusal::binary(format!("`{}` is not UTF-8", resolved.display())))?;
    // The old precedence quirk is kept on purpose: `{"line": 1}` alone windows nothing, while
    // `{"limit": n}` windows from the start. A "cleaner" rule changes a tested behaviour.
    let windowed = (line.is_some_and(|line| line > 1)) || limit.is_some();
    let content = if windowed {
        let start = line.map_or(0, |line| (line.max(1) - 1) as usize);
        let take = limit.map_or(usize::MAX, |limit| limit as usize);
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        lines
            .iter()
            .skip(start)
            .take(take)
            .copied()
            .collect::<String>()
    } else {
        text
    };
    Ok(GatedRead {
        content,
        path: resolved,
        windowed,
    })
}

/// Write a text file through the gate (atomic replace, mode preserved on Unix).
pub fn write_text(root: &Path, requested: &Path, content: &str) -> Result<GatedWrite, FsRefusal> {
    if content.len() > FS_CAP_BYTES {
        return Err(FsRefusal::too_large(content.len()));
    }
    let resolved = resolve(root, requested)?;
    if let Some(refusal) = secret_refusal(root, &resolved) {
        return Err(refusal);
    }
    if let Some(relative) = relative_for_secret(root, &resolved)
        && secret::classify_content(&relative, content.as_bytes()).is_some()
    {
        return Err(FsRefusal::secret(
            "the content is refused by the credential classifier",
        ));
    }
    let existed = resolved.exists();
    if existed {
        let metadata = std::fs::metadata(&resolved)
            .map_err(|error| FsRefusal::not_found(format!("cannot stat the target: {error}")))?;
        if metadata.is_dir() {
            return Err(FsRefusal::invalid_params("the target is a directory"));
        }
        if metadata.len() > FS_CAP_BYTES as u64 {
            return Err(FsRefusal::too_large(metadata.len() as usize));
        }
        // Refuse overwriting an existing binary file.
        if let Ok(existing) = std::fs::read(&resolved)
            && looks_binary(&existing)
        {
            return Err(FsRefusal::binary("the target is an existing binary file"));
        }
    }
    if let Some(parent) = resolved.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            FsRefusal::not_found(format!("cannot create the parent directory: {error}"))
        })?;
    }
    // Same-directory temp + write + fsync + rename: atomic on both target platforms.
    let temp = resolved.with_file_name(format!(".codedon-fsgate-{}.tmp", uuid::Uuid::now_v7()));
    {
        use std::io::Write as _;
        let mut file = std::fs::File::create(&temp).map_err(|error| {
            FsRefusal::not_found(format!("cannot create the temp file: {error}"))
        })?;
        file.write_all(content.as_bytes()).map_err(|error| {
            FsRefusal::not_found(format!("cannot write the temp file: {error}"))
        })?;
        file.sync_all().map_err(|error| {
            FsRefusal::not_found(format!("cannot fsync the temp file: {error}"))
        })?;
    }
    #[cfg(unix)]
    if existed {
        if let Ok(metadata) = std::fs::metadata(&resolved) {
            let _ = std::fs::set_permissions(&temp, metadata.permissions());
        }
    }
    std::fs::rename(&temp, &resolved).map_err(|error| {
        let _ = std::fs::remove_file(&temp);
        FsRefusal::not_found(format!("cannot replace `{}`: {error}", resolved.display()))
    })?;
    Ok(GatedWrite {
        path: resolved,
        bytes: content.len(),
        created: !existed,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{FS_CAP_BYTES, read_text, resolve, write_text};

    fn tree() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("workspace");
        std::fs::create_dir_all(root.join("src")).expect("src");
        std::fs::write(root.join("src/lib.rs"), "fn main() {}\n").expect("write");
        (dir, root)
    }

    #[test]
    fn a_read_inside_the_root_succeeds() {
        let (_dir, root) = tree();
        let read = read_text(&root, &root.join("src/lib.rs"), None, None).expect("read");
        assert_eq!(read.content, "fn main() {}\n");
        assert!(!read.windowed);
    }

    #[test]
    fn escapes_and_vcs_internals_are_outside_root() {
        let (dir, root) = tree();
        let outside = dir.path().join("outside.txt");
        std::fs::write(&outside, "x").expect("outside");
        let refusal = resolve(&root, &outside).expect_err("outside");
        assert_eq!(refusal.code, -31001);
        let refusal = resolve(&root, &root.join("../outside.txt")).expect_err("..");
        assert_eq!(refusal.code, -31001);
        let refusal = resolve(&root, &root.join(".git/config")).expect_err(".git");
        assert_eq!(refusal.code, -31001);
    }

    #[test]
    fn a_credential_shaped_file_is_refused() {
        let (_dir, root) = tree();
        let path = root.join(".env");
        std::fs::write(&path, "TOKEN=abc").expect("write");
        let refusal = read_text(&root, &path, None, None).expect_err("secret");
        assert_eq!(refusal.code, -31002);
    }

    #[test]
    fn a_write_is_atomic_and_reports_created() {
        let (_dir, root) = tree();
        let target = root.join("new/file.txt");
        let written = write_text(&root, &target, "hello").expect("write");
        assert!(written.created);
        assert_eq!(std::fs::read_to_string(&target).expect("read"), "hello");
        let again = write_text(&root, &target, "hello again").expect("rewrite");
        assert!(!again.created);
        assert_eq!(
            std::fs::read_to_string(&target).expect("read"),
            "hello again"
        );
        // No temp file is left behind.
        let leftovers: Vec<_> = std::fs::read_dir(root.join("new"))
            .expect("dir")
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .contains("codedon-fsgate")
            })
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn binary_and_oversized_files_are_refused() {
        let (_dir, root) = tree();
        let binary = root.join("image.bin");
        std::fs::write(&binary, [0u8, 1, 2, 3]).expect("write");
        assert_eq!(
            read_text(&root, &binary, None, None)
                .expect_err("binary")
                .code,
            -31003
        );
        let big = root.join("big.txt");
        std::fs::write(&big, "x".repeat(FS_CAP_BYTES + 1)).expect("write");
        assert_eq!(
            read_text(&root, &big, None, None).expect_err("large").code,
            -31004
        );
        assert_eq!(
            write_text(
                &root,
                &root.join("too-big.txt"),
                &"x".repeat(FS_CAP_BYTES + 1)
            )
            .expect_err("large write")
            .code,
            -31004
        );
    }

    #[test]
    fn the_line_one_precedence_quirk_is_kept() {
        let (dir, root) = tree();
        let target = root.join("lines.txt");
        std::fs::write(&target, "a\nb\nc\nd").expect("write");
        let keep = read_text(&root, &target, Some(1), None).expect("read");
        assert_eq!(
            keep.content, "a\nb\nc\nd",
            "{{\"line\": 1}} must not window"
        );
        assert!(!keep.windowed);
        let window = read_text(&root, &target, Some(2), Some(2)).expect("read");
        assert_eq!(window.content, "b\nc\n");
        assert!(window.windowed);
        let _ = dir;
    }

    #[test]
    fn a_missing_file_is_not_found() {
        let (_dir, root) = tree();
        let refusal = read_text(&root, &root.join("missing.txt"), None, None).expect_err("missing");
        assert_eq!(refusal.code, -32002);
        assert!(Path::new(&root).exists());
    }

    #[test]
    fn a_relative_path_is_invalid_params() {
        let (_dir, root) = tree();
        let refusal = resolve(&root, Path::new("relative.txt")).expect_err("relative");
        assert_eq!(refusal.code, -32602);
    }
}
