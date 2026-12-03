//! The bounded filesystem walker shared by detection, extraction, search and the context pack.
//!
//! One walker, not five: the same exclusion set, the same symlink refusal, the same 1 MiB text
//! cap and the same binary/NUL sniff decide what a payload is. That is what makes "search only
//! finds catalogued files" true instead of aspirational — the indexer and the extractor call this
//! module, so a file the extractor excluded is never indexed.
//!
//! The walker is deliberately not `ignore`/gitignore-aware: a scrapbook is a snapshot of files a
//! licence gate cleared, so `.gitignore`d content is still upstream content. The build/cache
//! directory set below is the only directory exclusion, plus `.git` itself.

use std::fs;
use std::io::Read as _;
use std::path::Path;

use sha2::{Digest, Sha256};

/// The largest file any payload/index path accepts (1 MiB).
pub const MAX_TEXT_FILE_BYTES: u64 = 1024 * 1024;
/// The most directories/files one walk visits (a safety valve, never a completeness claim).
pub const MAX_WALK_ENTRIES: usize = 200_000;
/// The most files one candidate payload carries.
pub const MAX_PAYLOAD_FILES: usize = 600;
/// The most candidates one scan records.
pub const MAX_CANDIDATES: usize = 400;
/// The most documentation candidates one scan records.
pub const MAX_DOCS: usize = 80;

/// The excluded directory names (case-insensitive), matching the old `reposcrap` walker.
const EXCLUDED_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "target",
    "node_modules",
    "vendor",
    "dist",
    "build",
    "out",
    "coverage",
    ".next",
    ".turbo",
    ".cache",
    "cache",
    ".venv",
    "venv",
    "env",
    ".tox",
    ".mypy_cache",
    ".pytest_cache",
    ".ruff_cache",
    ".gradle",
    ".idea",
    ".vscode",
    ".codedon",
    "__pycache__",
    "jspm_packages",
    "bower_components",
];

/// Files whose name marks a credential store; a payload never copies them.
fn secret_shaped(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == ".env"
        || lower.starts_with(".env.")
        || lower == ".netrc"
        || lower == ".npmrc"
        || lower == ".git-credentials"
        || lower == "id_rsa"
        || lower == "id_dsa"
        || lower == "id_ecdsa"
        || lower == "id_ed25519"
        || lower.ends_with(".pem")
        || lower.ends_with(".key")
        || lower.ends_with(".p12")
        || lower.ends_with(".pfx")
}

/// One regular file the walker saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalkEntry {
    /// The forward-slash path relative to the walk root.
    pub path: String,
    /// The on-disk size.
    pub bytes: u64,
}

/// The walk result.
#[derive(Debug, Clone, Default)]
pub struct Walk {
    /// The regular files, in deterministic (sorted) order.
    pub files: Vec<WalkEntry>,
    /// True when [`MAX_WALK_ENTRIES`] stopped the walk.
    pub truncated: bool,
}

/// Walk every regular file below `root`, skipping excluded directories, symlinks and
/// credential-shaped names.
#[must_use]
pub fn walk(root: &Path) -> Walk {
    let mut walk = Walk::default();
    let mut stack: Vec<(std::path::PathBuf, String)> = vec![(root.to_path_buf(), String::new())];
    // Depth-first with sorted directory reads; the stack order alone does not matter because the
    // final file list is sorted.
    while let Some((directory, prefix)) = stack.pop() {
        let Ok(read) = fs::read_dir(&directory) else {
            continue;
        };
        let mut entries: Vec<_> = read.filter_map(Result::ok).collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let name = entry.file_name().to_string_lossy().to_string();
            let relative = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let Ok(metadata) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            let file_type = metadata.file_type();
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                if !is_excluded_dir(&name) {
                    stack.push((entry.path(), relative));
                }
                continue;
            }
            if !file_type.is_file() || secret_shaped(&name) {
                continue;
            }
            walk.files.push(WalkEntry {
                path: relative,
                bytes: metadata.len(),
            });
            if walk.files.len() >= MAX_WALK_ENTRIES {
                walk.truncated = true;
                walk.files.sort_by(|left, right| left.path.cmp(&right.path));
                return walk;
            }
        }
    }
    walk.files.sort_by(|left, right| left.path.cmp(&right.path));
    walk
}

/// True when a directory name is in the exclusion set.
#[must_use]
pub fn is_excluded_dir(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    EXCLUDED_DIRS.contains(&lower.as_str())
}

/// A binary-file verdict by extension (the cheap half; the NUL sniff runs on read).
#[must_use]
pub fn binary_suffix(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let Some(extension) = lower.rsplit('.').next() else {
        return false;
    };
    matches!(
        extension,
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "bmp"
            | "ico"
            | "svgz"
            | "pdf"
            | "zip"
            | "gz"
            | "tgz"
            | "bz2"
            | "xz"
            | "zst"
            | "7z"
            | "rar"
            | "tar"
            | "jar"
            | "war"
            | "whl"
            | "so"
            | "dylib"
            | "dll"
            | "a"
            | "lib"
            | "exe"
            | "bin"
            | "o"
            | "obj"
            | "class"
            | "pyc"
            | "pyo"
            | "wasm"
            | "woff"
            | "woff2"
            | "ttf"
            | "otf"
            | "eot"
            | "mp3"
            | "mp4"
            | "mov"
            | "avi"
            | "wav"
            | "ogg"
            | "flac"
            | "sqlite"
            | "db"
            | "lz4"
            | "br"
            | "map"
    )
}

/// Read a regular file with a hard byte cap. Returns `None` when it is too large, unreadable, a
/// symlink, binary by suffix, or contains a NUL in its first 8 KiB.
#[must_use]
pub fn read_text(path: &Path, relative: &str) -> Option<String> {
    if binary_suffix(relative) {
        return None;
    }
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.file_type().is_file() || metadata.len() > MAX_TEXT_FILE_BYTES {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
    file.read_to_end(&mut bytes).ok()?;
    if bytes.iter().take(8192).any(|byte| *byte == 0) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Read raw bytes for a payload file with the same rules as [`read_text`] but returning bytes.
#[must_use]
pub fn read_payload(path: &Path, relative: &str) -> Option<Vec<u8>> {
    if binary_suffix(relative) {
        return None;
    }
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.file_type().is_file() || metadata.len() > MAX_TEXT_FILE_BYTES {
        return None;
    }
    fs::read(path).ok()
}

/// Lowercase SHA-256 hex of bytes.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Count the lines and the heuristic test markers in one source text.
///
/// Rust: literal `#[test]`; JS/TS: `it(` / `test(`; Python: `def test_`. These are lower bounds,
/// not a test inventory (a macro- or table-generated test is not counted).
#[must_use]
pub fn lines_and_tests(language: &str, text: &str) -> (u64, u64) {
    let lines = u64::try_from(text.lines().count()).unwrap_or(u64::MAX);
    let tests = match language {
        "rust" => count_marker(text, "#[test]"),
        "javascript" | "typescript" => count_marker(text, "it(") + count_marker(text, "test("),
        "python" => count_marker(text, "def test_"),
        _ => 0,
    };
    (lines, tests)
}

fn count_marker(text: &str, marker: &str) -> u64 {
    u64::try_from(text.matches(marker).count()).unwrap_or(u64::MAX)
}

/// The language label for a path (the catalogue's `language` column).
#[must_use]
pub fn language_of(path: &str) -> Option<&'static str> {
    let lower = path.to_ascii_lowercase();
    let extension = lower.rsplit('.').next()?;
    Some(match extension {
        "rs" => "rust",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "ts" | "mts" | "cts" | "tsx" => "typescript",
        "py" | "pyi" => "python",
        "md" | "markdown" => "markdown",
        "toml" => "toml",
        "json" => "json",
        "yml" | "yaml" => "yaml",
        "go" => "go",
        "c" | "h" => "c",
        "cc" | "cpp" | "hpp" | "cxx" => "cpp",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "rb" => "ruby",
        "sh" | "bash" | "ps1" => "shell",
        "html" | "htm" => "html",
        "css" => "css",
        _ => return None,
    })
}

/// True when a path is one of the documentation files a scan records.
#[must_use]
pub fn is_doc_path(relative: &str) -> bool {
    let lower = relative.to_ascii_lowercase();
    if !(lower.ends_with(".md") || lower.ends_with(".markdown")) {
        return false;
    }
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    let root_level = !lower.contains('/');
    let under_docs = lower.starts_with("docs/") || lower.contains("/docs/");
    let reference = [
        "rfcs/",
        "rfc/",
        "adr/",
        "architecture/",
        "design/",
        "specs/",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix) || lower.contains(&format!("/{prefix}")));
    root_level || under_docs || reference || name.starts_with("readme")
}

/// True when a documentation path is reference material (RFCs, ADRs, architecture notes).
#[must_use]
pub fn is_reference_doc(relative: &str) -> bool {
    let lower = relative.to_ascii_lowercase();
    [
        "rfcs/",
        "rfc/",
        "adr/",
        "architecture/",
        "design/",
        "specs/",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix) || lower.contains(&format!("/{prefix}")))
}

/// True when a path looks generated (a header marker or a path heuristic) — a context-pack risk.
#[must_use]
pub fn looks_generated(path: &str, text: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    if lower.contains(".generated.")
        || lower.contains("/generated/")
        || lower.ends_with(".min.js")
        || lower.ends_with(".min.css")
        || lower.ends_with("_pb2.py")
    {
        return true;
    }
    let head: String = text
        .lines()
        .take(5)
        .collect::<Vec<_>>()
        .join("\n")
        .to_ascii_lowercase();
    head.contains("code generated") || head.contains("do not edit") || head.contains("@generated")
}

/// The deterministic candidate slug (`[a-z0-9-]`, no leading/trailing dash).
#[must_use]
pub fn slug(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut dash = false;
    for character in text.chars() {
        if character.is_ascii_alphanumeric() {
            for lowered in character.to_lowercase() {
                out.push(lowered);
            }
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "candidate".to_string()
    } else {
        out
    }
}

/// Normalise a relative path to forward slashes with no `./` prefix.
#[must_use]
pub fn normalise(relative: &str) -> String {
    relative
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_end_matches('/')
        .to_string()
}

/// True when a relative path stays inside its root (`..` and absolute paths refused).
#[must_use]
pub fn stays_inside(relative: &str) -> bool {
    if relative.is_empty() {
        return true;
    }
    if relative.starts_with('/') || relative.starts_with('\\') {
        return false;
    }
    if relative.len() > 1 && relative.as_bytes().get(1) == Some(&b':') {
        return false;
    }
    relative
        .split(['/', '\\'])
        .all(|part| part != ".." && part != ".")
}

#[cfg(test)]
mod tests {
    use super::{is_doc_path, language_of, lines_and_tests, normalise, slug, stays_inside};

    #[test]
    fn path_rules_are_stable_and_confined() {
        assert!(stays_inside("src/lib.rs"));
        assert!(stays_inside(""));
        assert!(!stays_inside("../secret"));
        assert!(!stays_inside("/etc/passwd"));
        assert!(!stays_inside("C:/windows"));
        assert_eq!(normalise("./docs/./guide.md/"), "docs/./guide.md");
        assert_eq!(slug("Crate Foo_Bar"), "crate-foo-bar");
        assert_eq!(slug("---"), "candidate");
        assert!(is_doc_path("README.md"));
        assert!(is_doc_path("docs/guide.md"));
        assert!(is_doc_path("rfcs/0001-arch.md"));
        assert!(!is_doc_path("src/lib.rs"));
        assert_eq!(language_of("src/lib.rs"), Some("rust"));
        assert_eq!(language_of("web/app.tsx"), Some("typescript"));
        assert_eq!(
            lines_and_tests("rust", "fn a() {}\n#[test]\nfn t() {}\n"),
            (3, 1)
        );
    }
}
