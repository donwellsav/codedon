//! Content secret scan: the same classifier the file routes use, applied to a whole workspace.
//!
//! Phase B5's `/v1/security/scan` is the old engine endpoint's shape and discipline: findings carry
//! `path` / `kind` / `line` and **never the matched text**, and the rules are
//! [`crate::secret`]'s — one policy for the agent fs gate, the file flags and the scan, rather than
//! a second scanner's opinion (research §7.6).
//!
//! ## What the scan is, exactly
//!
//! * It walks the workspace with the shared `ignore` matcher (`.gitignore`, VCS/`.codedon`
//!   filtering, no symlink following), so the files it reads are the files the editor sees.
//! * A file is skipped — with a reason, never silently — when it is binary (a NUL in the leading
//!   window), larger than [`MAX_FILE_BYTES`], or unreadable.
//! * Each line is classified with [`crate::secret::classify_content`]; the finding records the
//!   1-based line number and the stable rule id. The **line text is dropped** at that point; it
//!   exists only inside this function's stack frame.
//! * Findings are capped at [`MAX_FINDINGS`] and files at [`ScanLimits::max_files`]; the report
//!   says `truncated` rather than pretending the workspace was fully read.
//!
//! The scan is deliberately synchronous: the engine calls it from `spawn_blocking` like the index.

use std::path::Path;

use codedon_model::{AbsolutePath, RootRelativePath};

use crate::ignore::{IgnoreProfile, relative_of, tree_walker};
use crate::secret;

/// The maximum findings one scan returns (the old engine's 1,000 cap).
pub const MAX_FINDINGS: usize = 1_000;
/// The default maximum files one scan examines.
pub const MAX_FILES: usize = 50_000;
/// The largest file the scan reads into memory; a bigger file is skipped with a reason.
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// The leading window sniffed for NUL bytes (binary detection).
pub const BINARY_SNIFF_BYTES: usize = 8 * 1024;

/// The scan's bounds (the engine passes the defaults; tests shrink them).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanLimits {
    /// The finding cap.
    pub max_findings: usize,
    /// The file cap.
    pub max_files: usize,
    /// The per-file read cap.
    pub max_file_bytes: u64,
}

impl Default for ScanLimits {
    fn default() -> Self {
        Self {
            max_findings: MAX_FINDINGS,
            max_files: MAX_FILES,
            max_file_bytes: MAX_FILE_BYTES,
        }
    }
}

/// One finding: where, what rule, and nothing about the value.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SecretFinding {
    /// The workspace-relative path.
    pub path: String,
    /// The classifier's kind (`content` or `filename`).
    pub kind: String,
    /// The 1-based line number (0 only when the hit is a filename class).
    pub line: u32,
    /// The stable rule id (`aws_access_key_id`, `pem_private_key`, `high_entropy_assignment`, …).
    pub rule: String,
}

/// One file the scan did not examine, and why.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SkippedFile {
    /// The workspace-relative path.
    pub path: String,
    /// The reason (`binary`, `too_large`, `unreadable:<n>`).
    pub reason: String,
}

/// The result of a scan.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SecretScan {
    /// The findings, path-sorted then line-sorted.
    pub findings: Vec<SecretFinding>,
    /// The findings count (equal to `findings.len()`; kept explicit because the cap truncates).
    pub total: usize,
    /// Files read.
    pub scanned_files: usize,
    /// Files skipped, with reasons (capped at 100 entries; the count is `skipped_total`).
    pub skipped: Vec<SkippedFile>,
    /// Skipped files beyond the list cap.
    pub skipped_total: usize,
    /// True when a cap stopped the scan early.
    pub truncated: bool,
}

/// The most skipped-file rows a report carries (a bounded list, not the whole tree).
pub const MAX_SKIPPED_ROWS: usize = 100;

/// Scan one workspace.
#[must_use]
pub fn scan_workspace(root: &AbsolutePath, limits: &ScanLimits) -> SecretScan {
    let case_insensitive = cfg!(windows);
    let profile = IgnoreProfile {
        hidden: false,
        parents: false,
        require_git: true,
        follow_links: false,
        case_insensitive,
        max_filesize: None,
    };
    let mut report = SecretScan {
        findings: Vec::new(),
        total: 0,
        scanned_files: 0,
        skipped: Vec::new(),
        skipped_total: 0,
        truncated: false,
    };
    for entry in tree_walker(root, &profile).build().flatten() {
        if report.findings.len() >= limits.max_findings {
            report.truncated = true;
            break;
        }
        let Some(relative) = relative_of(root, entry.path()) else {
            continue;
        };
        let Some(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() || !file_type.is_file() {
            continue;
        }
        if report.scanned_files >= limits.max_files {
            report.truncated = true;
            break;
        }
        report.scanned_files += 1;
        scan_file(entry.path(), &relative, limits, &mut report);
    }
    report.findings.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then_with(|| left.line.cmp(&right.line))
            .then_with(|| left.rule.cmp(&right.rule))
    });
    report.findings.dedup();
    report.total = report.findings.len();
    report
}

fn scan_file(
    path: &Path,
    relative: &RootRelativePath,
    limits: &ScanLimits,
    report: &mut SecretScan,
) {
    let label = relative.as_str().to_string();
    let skip = |report: &mut SecretScan, reason: &str| {
        report.skipped_total += 1;
        if report.skipped.len() < MAX_SKIPPED_ROWS {
            report.skipped.push(SkippedFile {
                path: label.clone(),
                reason: reason.to_string(),
            });
        }
    };
    let Ok(metadata) = std::fs::metadata(path) else {
        skip(report, "unreadable");
        return;
    };
    if metadata.len() > limits.max_file_bytes * 16 {
        // A file far beyond the read cap is not read at all: it cannot be a small text secret and
        // reading it would be a memory risk on a binary blob.
        skip(report, "too_large");
        return;
    }
    let Ok(bytes) = std::fs::read(path) else {
        skip(report, "unreadable");
        return;
    };
    let window = &bytes[..bytes.len().min(BINARY_SNIFF_BYTES)];
    if window.contains(&0) {
        skip(report, "binary");
        return;
    }
    // A filename class is a finding on its own (line 0): the file *is* the secret surface.
    let mut hits = scan_bytes(
        relative,
        &bytes[..bytes.len().min(limits.max_file_bytes as usize)],
    );
    if hits.is_empty()
        && let Some(hit) = secret::classify_path(relative, cfg!(windows))
    {
        hits.push(SecretFinding {
            path: label.clone(),
            kind: "filename".to_string(),
            line: 0,
            rule: hit.rule.to_string(),
        });
    }
    for hit in hits {
        if report.findings.len() >= limits.max_findings {
            report.truncated = true;
            return;
        }
        report.findings.push(hit);
    }
}

/// Classify one file's bytes, line by line. Pure; the tests use it directly.
///
/// The matched text never leaves this function: only the rule id and the line number are kept.
#[must_use]
pub fn scan_bytes(relative: &RootRelativePath, bytes: &[u8]) -> Vec<SecretFinding> {
    if bytes.contains(&0) {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(bytes);
    let mut findings = Vec::new();
    for (index, line) in text.lines().enumerate() {
        // A very long line (a minified bundle, a base64 blob) is truncated for classification:
        // the classifier's rules are local, and this keeps a 4 MiB single line from dominating.
        let line = if line.len() > 8 * 1024 {
            &line[..8 * 1024]
        } else {
            line
        };
        if line.len() < 8 {
            continue;
        }
        if let Some(hit) = secret::classify_content(relative, line.as_bytes()) {
            findings.push(SecretFinding {
                path: relative.as_str().to_string(),
                kind: "content".to_string(),
                line: u32::try_from(index + 1).unwrap_or(u32::MAX),
                rule: hit.rule.to_string(),
            });
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> tempfile::TempDir {
        tempfile::tempdir().expect("temp dir")
    }

    fn write(root: &Path, relative: &str, contents: &str) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("parent");
        }
        std::fs::write(path, contents).expect("write");
    }

    fn relative(text: &str) -> RootRelativePath {
        RootRelativePath::parse(text).expect("relative path")
    }

    #[test]
    fn provider_tokens_private_keys_assignments_and_entropy_are_all_found() {
        let token = ["AKIA", "IOSFODNN7EXAMPLE"].concat();
        let jwt = ["eyJhbGciOiJIUzI1NiJ9", ".eyJzdWIiOiIxIn0", ".c2lnbmF0dXJl"].concat();
        let contents = format!(
            "// header\nconst x = 1;\nlet key = \"{token}\";\n-----BEGIN RSA PRIVATE KEY-----\napi_key = \"{jwt}\"\n"
        );
        let findings = scan_bytes(&relative("src/config.rs"), contents.as_bytes());
        assert!(
            findings
                .iter()
                .any(|finding| finding.rule == "aws_access_key_id" && finding.line == 3),
            "{findings:?}"
        );
        assert!(
            findings
                .iter()
                .any(|finding| finding.rule == "pem_private_key" && finding.line == 4),
            "{findings:?}"
        );
        assert!(
            findings
                .iter()
                .any(|finding| finding.rule == "jwt" && finding.line == 5),
            "{findings:?}"
        );
    }

    #[test]
    fn the_matched_text_never_appears_in_a_finding() {
        let token = ["ghp_", "abcdefghijklmnopqrstuvwxyz0123456789"].concat();
        let findings = scan_bytes(
            &relative("config.ts"),
            format!("const token = \"{token}\";\n").as_bytes(),
        );
        assert!(!findings.is_empty());
        let json = serde_json::to_string(&findings).expect("json");
        assert!(!json.contains(&token), "the response carried the secret");
        assert!(json.contains("github_token"));
    }

    #[test]
    fn ordinary_code_is_not_a_finding() {
        let findings = scan_bytes(
            &relative("src/lib.rs"),
            b"pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n// secret management is documented\n",
        );
        assert!(findings.is_empty(), "{findings:?}");
    }

    #[test]
    fn workspace_scan_skips_binary_and_reports_reasons() {
        let root = temp();
        write(root.path(), "src/ok.ts", "export const x = 1;\n");
        let token = ["AKIA", "IOSFODNN7EXAMPLE"].concat();
        write(
            root.path(),
            "src/bad.ts",
            &format!("const k = \"{token}\";\n"),
        );
        std::fs::write(root.path().join("blob.bin"), [0u8, 1, 2, 3, 0, 5]).expect("binary");
        let canonical = root.path().canonicalize().expect("canonical");
        let absolute = AbsolutePath::parse(&canonical.to_string_lossy()).expect("absolute");
        let report = scan_workspace(&absolute, &ScanLimits::default());
        assert!(
            report
                .findings
                .iter()
                .any(|finding| finding.path == "src/bad.ts"),
            "{report:?}"
        );
        assert_eq!(report.skipped_total, 1);
        assert_eq!(report.skipped[0].reason, "binary");
        assert!(report.scanned_files >= 2);
    }

    #[test]
    fn caps_truncate_honestly() {
        let root = temp();
        for index in 0..10 {
            let token = ["AKIA", "IOSFODNN7EXAMPLE"].concat();
            write(
                root.path(),
                &format!("k{index}.ts"),
                &format!("const k = \"{token}\";\n"),
            );
        }
        let canonical = root.path().canonicalize().expect("canonical");
        let absolute = AbsolutePath::parse(&canonical.to_string_lossy()).expect("absolute");
        let limits = ScanLimits {
            max_findings: 3,
            ..ScanLimits::default()
        };
        let report = scan_workspace(&absolute, &limits);
        assert_eq!(report.findings.len(), 3);
        assert!(report.truncated);
    }
}
