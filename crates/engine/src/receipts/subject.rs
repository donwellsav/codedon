//! Subject capture: the *change and its artefact*, not the transcript (research §7.2, defect D5).
//!
//! `artifact_sha256` is the SHA-256 of the canonical JSON manifest
//! `{"files":[{"path":"…","sha256":"…"}…]}` over the workspace's tracked + untracked-non-ignored
//! files (the old product's formula). The walker is core's `IgnoreProfile::index` walk and the
//! per-file hash is core's streaming digest, so the engine adds no second walker or hasher.
//!
//! Caps are explicit and fail closed: more than 20,000 files is `receipt_subject_too_large` rather
//! than a silently truncated binding.

use std::path::Path;

use codedon_model::AbsolutePath;
use codedon_receipt::model::{Baseline, BaselineCheck, Material, ReceiptSubject};
use sha2::Digest as _;

use crate::receipts::git::{GitError, RepoState};

/// The most files a subject may bind.
pub const MAX_SUBJECT_FILES: usize = 20_000;
/// The most materials a receipt lists (the manifest digest binds the rest).
pub const MAX_MATERIALS: usize = 500;
/// The most suite files the baseline pins.
pub const MAX_SUITE_FILES: usize = 500;
/// Files over this size are hashed as `sha256(prefix)` and named in the limitations.
pub const LARGE_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Why subject capture failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SubjectError {
    /// The workspace has more files than the cap.
    #[error("the workspace has more than {limit} files; subject capture refused")]
    TooLarge {
        /// The cap.
        limit: usize,
    },
    /// The workspace could not be read.
    #[error("the workspace could not be read: {0}")]
    Unreadable(String),
    /// Git was asked for the subject state and failed in a way that matters.
    #[error(transparent)]
    Git(#[from] GitError),
}

/// The captured subject and the facts that must be carried with it.
#[derive(Debug, Clone)]
pub struct CapturedSubject {
    /// The receipt subject block.
    pub subject: ReceiptSubject,
    /// The baseline suite pin, when test files were found.
    pub baseline: Option<Baseline>,
    /// Extra limitation sentences (large-file hashing, non-git workspaces).
    pub limitations: Vec<String>,
    /// The observed file manifest (bounded), for drift comparison.
    pub manifest: Vec<Material>,
}

fn hash_prefixed_file(path: &Path) -> Option<(String, u64)> {
    let metadata = std::fs::metadata(path).ok()?;
    let mut file = std::fs::File::open(path).ok()?;
    use std::io::Read as _;
    let mut prefix = Vec::new();
    file.by_ref()
        .take(LARGE_FILE_BYTES)
        .read_to_end(&mut prefix)
        .ok()?;
    let mut hasher = sha2::Sha256::new();
    hasher.update(&prefix);
    Some((hex::encode(hasher.finalize()), metadata.len()))
}

/// Capture against an already-read repo state (the async caller reads git on the runtime).
pub fn capture_with_repo(
    root: &AbsolutePath,
    repo: Option<&RepoState>,
) -> Result<CapturedSubject, SubjectError> {
    let profile = codedon_core::ignore::IgnoreProfile::index(true, LARGE_FILE_BYTES);
    let entries = codedon_core::ignore::walk_entries(root, &profile);
    let mut files: Vec<Material> = Vec::new();
    let mut limitations = Vec::new();
    let mut large_files = 0_usize;
    for entry in entries {
        if entry.is_dir {
            continue;
        }
        if files.len() >= MAX_SUBJECT_FILES {
            return Err(SubjectError::TooLarge {
                limit: MAX_SUBJECT_FILES,
            });
        }
        let path = &entry.absolute;
        let digest = match codedon_core::digest::digest_file(path) {
            Ok((digest, bytes)) if bytes <= LARGE_FILE_BYTES => digest.to_string(),
            _ => {
                let Some((digest, _bytes)) = hash_prefixed_file(path) else {
                    continue;
                };
                large_files += 1;
                format!("prefix:{LARGE_FILE_BYTES}:{digest}")
            }
        };
        files.push(Material {
            path: entry.relative.as_str().to_string(),
            sha256: digest,
        });
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    if large_files > 0 {
        limitations.push(format!(
            "{large_files} file(s) larger than {LARGE_FILE_BYTES} bytes were digested as \
             sha256(prefix):prefix:<bytes>; their full bytes are not bound"
        ));
    }
    let manifest_json = serde_json::json!({
        "files": files
            .iter()
            .map(|material| serde_json::json!({"path": material.path, "sha256": material.sha256}))
            .collect::<Vec<_>>(),
    });
    let mut hasher = sha2::Sha256::new();
    hasher.update(serde_json::to_vec(&manifest_json).unwrap_or_default());
    let artifact_sha256 = hex::encode(hasher.finalize());
    let (commit, tree, dirty) = match repo {
        Some(repo) => (repo.commit.clone(), repo.tree.clone(), repo.dirty),
        None => {
            limitations.push(
                "the workspace is not a git work tree; the receipt records no commit and cannot be \
                 attached to one"
                    .to_string(),
            );
            (None, None, true)
        }
    };
    let baseline = suite_pin(root);
    Ok(CapturedSubject {
        subject: ReceiptSubject {
            commit,
            tree,
            base_commit: None,
            dirty,
            artifact_sha256,
            materials: files.iter().take(MAX_MATERIALS).cloned().collect(),
        },
        baseline,
        limitations,
        manifest: files,
    })
}

fn is_test_file(path: &str) -> bool {
    let lowered = path.to_ascii_lowercase();
    lowered.starts_with("tests/")
        || lowered.contains("/tests/")
        || lowered.ends_with("_test.rs")
        || lowered.ends_with(".test.ts")
        || lowered.ends_with(".test.tsx")
        || lowered.ends_with(".spec.ts")
        || lowered.ends_with(".spec.tsx")
        || lowered.ends_with("_test.py")
        || lowered.starts_with("test_")
}

/// Pin the suite: the digest of its files, the files (bounded) and the skip markers found.
pub fn suite_pin(root: &AbsolutePath) -> Option<Baseline> {
    let profile = codedon_core::ignore::IgnoreProfile::index(true, LARGE_FILE_BYTES);
    let entries = codedon_core::ignore::walk_entries(root, &profile);
    let mut suite_files = Vec::new();
    let mut skip_markers = std::collections::BTreeSet::new();
    let mut hasher = sha2::Sha256::new();
    let mut digest_files = 0_usize;
    for entry in entries {
        if entry.is_dir {
            continue;
        }
        let path = entry.relative.as_str().to_string();
        if !is_test_file(&path) {
            continue;
        }
        let native = &entry.absolute;
        let Ok(bytes) = std::fs::read(native) else {
            continue;
        };
        hasher.update(path.as_bytes());
        hasher.update([0_u8]);
        hasher.update(&bytes);
        digest_files += 1;
        if suite_files.len() < MAX_SUITE_FILES {
            suite_files.push(path);
        }
        let text = String::from_utf8_lossy(&bytes);
        for marker in [
            "#[ignore",
            "#[cfg_attr(test, ignore",
            "test.skip(",
            "it.skip(",
            "describe.skip(",
            "@pytest.mark.skip",
            "pytest.mark.skipif",
        ] {
            if text.contains(marker) {
                skip_markers.insert(marker.to_string());
            }
        }
    }
    if digest_files == 0 {
        return None;
    }
    Some(Baseline {
        base_commit: None,
        checks: Vec::<BaselineCheck>::new(),
        captured_at: codedon_agents::clock::now(),
        captured_by: "codedon".to_string(),
        suite_sha256: Some(hex::encode(hasher.finalize())),
        suite_skip_markers: skip_markers.into_iter().collect(),
        suite_files,
        artifact_sha256: None,
    })
}

/// The suite digest over the current tree, for a re-check (same formula as [`suite_pin`]).
pub fn suite_digest(root: &AbsolutePath) -> Option<String> {
    suite_pin(root).and_then(|baseline| baseline.suite_sha256)
}

/// The manifest digest over the current tree, for a re-check (same formula as [`capture`]).
pub fn manifest_digest(root: &AbsolutePath) -> Option<(String, Vec<Material>)> {
    let profile = codedon_core::ignore::IgnoreProfile::index(true, LARGE_FILE_BYTES);
    let entries = codedon_core::ignore::walk_entries(root, &profile);
    let mut files = Vec::new();
    for entry in entries {
        if entry.is_dir {
            continue;
        }
        if files.len() >= MAX_SUBJECT_FILES {
            return None;
        }
        let path = &entry.absolute;
        let Ok((digest, bytes)) = codedon_core::digest::digest_file(path) else {
            continue;
        };
        let digest = if bytes <= LARGE_FILE_BYTES {
            digest.to_string()
        } else {
            let (prefix, _bytes) = hash_prefixed_file(path)?;
            format!("prefix:{LARGE_FILE_BYTES}:{prefix}")
        };
        files.push(Material {
            path: entry.relative.as_str().to_string(),
            sha256: digest,
        });
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    let manifest_json = serde_json::json!({
        "files": files
            .iter()
            .map(|material| serde_json::json!({"path": material.path, "sha256": material.sha256}))
            .collect::<Vec<_>>(),
    });
    let mut hasher = sha2::Sha256::new();
    hasher.update(serde_json::to_vec(&manifest_json).unwrap_or_default());
    let digest = hex::encode(hasher.finalize());
    let bounded = files.iter().take(MAX_MATERIALS).cloned().collect();
    Some((digest, bounded))
}

#[cfg(test)]
mod tests {
    use super::{is_test_file, suite_pin};

    #[test]
    fn the_test_file_heuristic_is_bounded_and_case_insensitive() {
        assert!(is_test_file("tests/header.rs"));
        assert!(is_test_file("src/foo_test.rs"));
        assert!(is_test_file("src/App.test.tsx"));
        assert!(is_test_file("src/App.spec.ts"));
        assert!(is_test_file("tests/test_parse.py"));
        assert!(!is_test_file("src/lib.rs"));
    }

    #[test]
    fn a_tree_without_test_files_has_no_suite_pin() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "pub fn f() {}").expect("write");
        let root =
            codedon_model::AbsolutePath::parse_host(&dir.path().to_string_lossy()).expect("root");
        assert!(suite_pin(&root).is_none());
    }

    #[test]
    fn the_suite_pin_digests_test_files_and_counts_skip_markers() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("tests")).expect("mkdir");
        std::fs::write(
            dir.path().join("tests").join("it.rs"),
            "#[test] fn a() {}\n#[ignore]\n#[test] fn b() {}",
        )
        .expect("write");
        let root =
            codedon_model::AbsolutePath::parse_host(&dir.path().to_string_lossy()).expect("root");
        let baseline = suite_pin(&root).expect("pin");
        assert_eq!(baseline.suite_files.len(), 1);
        assert_eq!(baseline.suite_skip_markers, vec!["#[ignore".to_string()]);
        assert!(baseline.suite_sha256.is_some());
    }
}
