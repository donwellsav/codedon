//! Search-and-replace over a workspace (phases B8.3/B8.4): dry run by default, atomic apply.
//!
//! Ported semantics from the old product's `POST /api/files/replace` (`engine/src/replace.rs`):
//! a deterministic, ignore-aware walk that skips VCS/dependency/build/hidden entries, symlinks,
//! credential-shaped paths and content, binaries, and files over the 1 MiB edit cap; per-file match
//! counts plus bounded preview rows (`line`/`column`/matching line); applying writes through
//! `codedon-core`'s confined, atomic, `base_digest`-conditional write so a file changed between the
//! preview and the apply is refused (`file_conflict`) instead of overwritten.
//!
//! One documented difference (kept from the old port): a **regex** replacement's back-references use
//! Rust's `$1` / `${name}` syntax, not Python's `\1`. A literal replacement is literal in both.
//!
//! The module has no axum/response types: the route handler maps [`ReplaceOutcome`] onto the wire.

use codedon_api::{FileReplaceRequest, FileReplaceResponse};
use codedon_core::ignore::{IgnoreProfile, walk_entries};
use codedon_core::{Core, CoreError, secret};
use codedon_model::{FileDigest, RootRelativePath, host_style};
use regex::{NoExpand, Regex, RegexBuilder};

/// The replace route's failure vocabulary: a core/fs refusal or a query/glob refusal.
#[derive(Debug)]
pub enum ReplaceError {
    /// The workspace, path or write failed (mapped by the engine's one envelope).
    Core(CoreError),
    /// The query, regex or include glob is malformed (mapped to `search_query_invalid`).
    Query(String),
}

/// Files inspected per request when the client does not ask (the old default).
pub const REPLACE_MAX_FILES_DEFAULT: usize = 200;
/// The hard file cap (the old hard cap).
pub const REPLACE_MAX_FILES_HARD: usize = 2_000;
/// Matches counted per file (the old cap).
pub const REPLACE_MAX_MATCHES_PER_FILE: u32 = 1_000;
/// Query characters accepted (the old cap).
pub const REPLACE_MAX_QUERY_CHARS: usize = 2_000;
/// Preview rows returned per file (the UI renders the count plus a bounded sample).
pub const REPLACE_MAX_PREVIEW_ROWS: usize = 20;
/// Bytes accepted per file; larger files are skipped with `too_large` (the edit cap).
pub const REPLACE_MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Skipped rows reported (the rest are counted, never silently dropped).
pub const REPLACE_MAX_SKIPPED: usize = 200;
/// Characters kept from a matching line in a preview row.
pub const REPLACE_PREVIEW_CHARS: usize = 200;

/// The compiled matcher. Both modes go through `regex` so offsets are byte-accurate in the original
/// text; the only difference is whether the replacement expands `$1`-style references.
struct Matcher {
    pattern: Regex,
    expand: bool,
}

impl Matcher {
    fn build(find: &str, case_sensitive: bool, regex: bool) -> Result<Self, ReplaceError> {
        if find.is_empty() {
            return Err(ReplaceError::Query(
                "the find text must not be empty".to_string(),
            ));
        }
        if find.chars().count() > REPLACE_MAX_QUERY_CHARS {
            return Err(ReplaceError::Query(format!(
                "the find text is {} characters, over the {REPLACE_MAX_QUERY_CHARS} character cap",
                find.chars().count()
            )));
        }
        let source = if regex {
            find.to_string()
        } else {
            regex::escape(find)
        };
        let mut builder = RegexBuilder::new(&source);
        builder.case_insensitive(!case_sensitive);
        // A pathological regex must fail the request, not stall the worker.
        builder.size_limit(1 << 20);
        builder.dfa_size_limit(8 << 20);
        let pattern = builder.build().map_err(|error| {
            ReplaceError::Query(format!("the search pattern is not a valid regex: {error}"))
        })?;
        Ok(Self {
            pattern,
            expand: regex,
        })
    }

    /// Count matches, capped; `true` means the cap was hit.
    fn count(&self, text: &str, cap: u32) -> (u32, bool) {
        let mut count = 0_u32;
        for _ in self.pattern.find_iter(text) {
            count = count.saturating_add(1);
            if count > cap {
                return (cap, true);
            }
        }
        (count, false)
    }

    fn replace(&self, text: &str, replacement: &str) -> String {
        if self.expand {
            self.pattern.replace_all(text, replacement).into_owned()
        } else {
            self.pattern
                .replace_all(text, NoExpand(replacement))
                .into_owned()
        }
    }
}

/// The include glob the walk applies (a relative glob; never a path outside the root).
struct Include {
    matcher: globset::GlobMatcher,
    basename_only: bool,
}

impl Include {
    fn compile(pattern: &str) -> Result<Self, ReplaceError> {
        let text = pattern.trim().replace('\\', "/");
        if text.is_empty() {
            return Err(ReplaceError::Query(
                "the include glob must not be empty".to_string(),
            ));
        }
        if text.starts_with('/')
            || text.starts_with('~')
            || (text.len() >= 2 && text.as_bytes()[1] == b':')
            || text.contains('\0')
        {
            return Err(ReplaceError::Query(
                "the include glob must be workspace-relative".to_string(),
            ));
        }
        if text.split('/').any(|segment| segment == "..") {
            return Err(ReplaceError::Query(
                "the include glob must not contain '..'".to_string(),
            ));
        }
        let glob = globset::GlobBuilder::new(&text)
            .backslash_escape(false)
            .build()
            .map_err(|error| {
                ReplaceError::Query(format!("the include glob is invalid: {error}"))
            })?;
        Ok(Self {
            matcher: glob.compile_matcher(),
            basename_only: !text.contains('/'),
        })
    }

    fn matches(&self, path: &RootRelativePath) -> bool {
        if self.matcher.is_match(path.as_str()) {
            return true;
        }
        if self.basename_only {
            return path
                .file_name()
                .is_some_and(|name| self.matcher.is_match(name));
        }
        false
    }
}

/// One preview row while streaming matches.
fn preview_row(text: &str, start: usize) -> (u32, u32, String) {
    let before = &text[..start];
    let line = before.matches('\n').count() as u32 + 1;
    let line_start = before.rfind('\n').map_or(0, |index| index + 1);
    let column = before[line_start..].chars().count() as u32 + 1;
    let line_end = text[line_start..]
        .find('\n')
        .map_or(text.len(), |index| line_start + index);
    let mut line_text = text[line_start..line_end]
        .trim_end_matches('\r')
        .to_string();
    if line_text.chars().count() > REPLACE_PREVIEW_CHARS {
        line_text = line_text
            .chars()
            .take(REPLACE_PREVIEW_CHARS)
            .collect::<String>()
            + "…";
    }
    (line, column, line_text)
}

/// What one inspected file produced (internal to the walk).
struct Inspected {
    path: RootRelativePath,
    matches: u32,
    changed: bool,
    digest_before: Option<FileDigest>,
    digest_after: Option<FileDigest>,
    preview: Vec<codedon_api::FileReplaceMatchView>,
}

/// Replace across one workspace (or one file), dry run by default.
///
/// Returns [`ReplaceError::Core`] when the workspace/path itself is the problem (unknown workspace,
/// untrusted on apply, a missing single file, a symlink) and [`ReplaceError::Query`] when the query
/// or include glob is malformed.
pub fn replace(
    core: &Core,
    request: &FileReplaceRequest,
) -> Result<FileReplaceResponse, ReplaceError> {
    let matcher = Matcher::build(&request.find, request.case_sensitive, request.regex)?;
    let include = match request.include.as_deref() {
        Some(pattern) if request.path.is_none() => Some(Include::compile(pattern)?),
        _ => None,
    };
    let fs = core
        .workspace_boundary(&request.workspace)
        .map_err(ReplaceError::Core)?;
    let cap = request
        .max_files
        .map_or(REPLACE_MAX_FILES_DEFAULT, |value| {
            usize::try_from(value).unwrap_or(REPLACE_MAX_FILES_DEFAULT)
        })
        .clamp(1, REPLACE_MAX_FILES_HARD);
    let per_file_cap = request
        .max_matches_per_file
        .map_or(REPLACE_MAX_MATCHES_PER_FILE, |value| {
            value.clamp(1, REPLACE_MAX_MATCHES_PER_FILE)
        });

    let mut candidates: Vec<RootRelativePath> = Vec::new();
    let mut skipped: Vec<codedon_api::FileReplaceSkipView> = Vec::new();
    let mut skipped_overflow = 0_u64;
    let mut truncated = false;

    if let Some(path) = &request.path {
        candidates.push(path.clone());
    } else {
        let profile = IgnoreProfile::index(fs.case_insensitive(), REPLACE_MAX_FILE_BYTES);
        let mut files = 0_usize;
        for entry in walk_entries(fs.root(), &profile) {
            if entry.is_dir {
                continue;
            }
            if secret::classify_path(&entry.relative, fs.case_insensitive()).is_some() {
                push_skip(
                    &mut skipped,
                    &mut skipped_overflow,
                    entry.relative,
                    "secret",
                );
                continue;
            }
            if let Some(include) = &include
                && !include.matches(&entry.relative)
            {
                continue;
            }
            if files >= cap {
                truncated = true;
                break;
            }
            files += 1;
            candidates.push(entry.relative);
        }
    }

    let mut inspected: Vec<Inspected> = Vec::new();
    for path in candidates {
        match inspect(
            core,
            &request.workspace,
            &path,
            &matcher,
            per_file_cap,
            request,
        ) {
            Ok(None) => {}
            Ok(Some(found)) => inspected.push(found),
            Err(ReadSkip::Skip(reason)) => {
                push_skip(&mut skipped, &mut skipped_overflow, path, reason)
            }
            Err(ReadSkip::Fatal(error)) => return Err(ReplaceError::Core(error)),
        }
    }

    let files: Vec<codedon_api::FileReplaceFileView> = inspected
        .iter()
        .map(|found| codedon_api::FileReplaceFileView {
            path: found.path.clone(),
            matches: found.matches,
            changed: found.changed,
            digest_before: found.digest_before.clone(),
            digest_after: found.digest_after.clone(),
            preview: found.preview.clone(),
        })
        .collect();
    let total_matches = inspected
        .iter()
        .map(|found| u64::from(found.matches))
        .sum::<u64>();
    let files_changed = inspected.iter().filter(|found| found.changed).count() as u64;
    if skipped_overflow > 0 {
        truncated = true;
    }
    Ok(FileReplaceResponse {
        files,
        skipped,
        total_matches,
        files_changed,
        dry_run: request.dry_run,
        truncated,
    })
}

fn push_skip(
    skipped: &mut Vec<codedon_api::FileReplaceSkipView>,
    overflow: &mut u64,
    path: RootRelativePath,
    reason: &str,
) {
    if skipped.len() >= REPLACE_MAX_SKIPPED {
        *overflow = overflow.saturating_add(1);
        return;
    }
    skipped.push(codedon_api::FileReplaceSkipView {
        path,
        reason: reason.to_string(),
    });
}

enum ReadSkip {
    /// A skip with a stable reason (`binary`, `secret`, `too_large`, `not_utf8`, `unreadable`).
    Skip(&'static str),
    /// The workspace/path itself is wrong: a missing single-file target or an unknown workspace.
    Fatal(CoreError),
}

/// Read one file, count matches, build preview rows, and (when applying) rewrite it atomically.
///
/// `Ok(None)` means no match (the file is omitted from the response, like the old product).
fn inspect(
    core: &Core,
    workspace: &codedon_model::WorkspaceId,
    path: &RootRelativePath,
    matcher: &Matcher,
    per_file_cap: u32,
    request: &FileReplaceRequest,
) -> Result<Option<Inspected>, ReadSkip> {
    let read = match core.read(workspace, path, Some(REPLACE_MAX_FILE_BYTES as u32)) {
        Ok(read) => read,
        Err(error) => return Err(classify_read_error(error)),
    };
    if read.truncated {
        return Err(ReadSkip::Skip("too_large"));
    }
    if secret::classify_content(path, read.content.as_bytes()).is_some() {
        return Err(ReadSkip::Skip("secret"));
    }
    let (matches, capped) = matcher.count(&read.content, per_file_cap);
    if matches == 0 {
        return Ok(None);
    }
    let preview = matcher
        .pattern
        .find_iter(&read.content)
        .take(REPLACE_MAX_PREVIEW_ROWS)
        .map(|matched| {
            let (line, column, text) = preview_row(&read.content, matched.start());
            codedon_api::FileReplaceMatchView { line, column, text }
        })
        .collect();
    let new_text = matcher.replace(&read.content, &request.replace);
    let changed = new_text != read.content;
    if request.dry_run || !changed {
        return Ok(Some(Inspected {
            path: path.clone(),
            matches,
            changed,
            digest_before: read.entry.meta.digest.clone(),
            digest_after: None,
            preview,
        }));
    }
    let digest_before = read.entry.meta.digest.clone();
    let written = core
        .write(workspace, path, &new_text, digest_before.as_ref(), false)
        .map_err(ReadSkip::Fatal)?;
    let _ = capped;
    Ok(Some(Inspected {
        path: path.clone(),
        matches,
        changed: written.changed,
        digest_before,
        digest_after: written.entry.meta.digest.clone(),
        preview,
    }))
}

fn classify_read_error(error: CoreError) -> ReadSkip {
    match &error {
        CoreError::Binary { .. } => ReadSkip::Skip("binary"),
        CoreError::EncodingUnsupported { .. } => ReadSkip::Skip("not_utf8"),
        CoreError::SecretRefused { .. } => ReadSkip::Skip("secret"),
        CoreError::TooLarge { .. } => ReadSkip::Skip("too_large"),
        CoreError::NotFound { .. } | CoreError::UnknownWorkspace { .. } => ReadSkip::Fatal(error),
        _ => ReadSkip::Skip("unreadable"),
    }
}

/// Build a root-relative path for a child name in a directory (the rename-batch route's helper).
pub fn join_child(dir: &RootRelativePath, name: &str) -> Result<RootRelativePath, CoreError> {
    if name.contains('/') || name.contains('\\') {
        return Err(CoreError::InvalidPath {
            message: "a rename row is a name, not a path".to_string(),
        });
    }
    let child = RootRelativePath::parse_with_style(name, host_style()).map_err(|error| {
        CoreError::InvalidPath {
            message: error.to_string(),
        }
    })?;
    dir.join(&child).map_err(CoreError::from_path_error)
}

#[cfg(test)]
mod tests {
    use super::{Include, Matcher, join_child, preview_row};

    #[test]
    fn literal_matching_is_case_insensitive_and_literal() {
        let matcher = Matcher::build("a.b", false, false).expect("matcher");
        assert_eq!(matcher.count("A.B and axb and a.b", 10).0, 2);
        assert_eq!(matcher.replace("A.B axb", "x"), "x axb");
        let sensitive = Matcher::build("a.b", true, false).expect("matcher");
        assert_eq!(sensitive.count("A.B axb a.b", 10).0, 1);
    }

    #[test]
    fn literal_replacement_does_not_expand_dollar_signs() {
        let matcher = Matcher::build("price", false, false).expect("matcher");
        assert_eq!(matcher.replace("price", "$1"), "$1");
    }

    #[test]
    fn regex_matching_expands_capture_groups() {
        let matcher = Matcher::build(r"([a-z]+)@([a-z]+)", true, true).expect("matcher");
        assert_eq!(matcher.replace("a@b", "$2:$1"), "b:a");
        assert!(Matcher::build("(", false, true).is_err());
    }

    #[test]
    fn preview_rows_report_one_based_line_and_character_column() {
        let text = "one\ntwo needle\r\nthree";
        let start = text.find("needle").expect("needle");
        let (line, column, preview) = preview_row(text, start);
        assert_eq!((line, column), (2, 5));
        assert_eq!(preview, "two needle");
    }

    #[test]
    fn include_globs_are_relative_and_basename_aware() {
        let include = Include::compile("*.rs").expect("glob");
        assert!(
            include.matches(&codedon_model::RootRelativePath::parse("src/main.rs").expect("p"))
        );
        assert!(
            !include.matches(&codedon_model::RootRelativePath::parse("src/main.ts").expect("p"))
        );
        let include = Include::compile("src/**/*.rs").expect("glob");
        assert!(include.matches(&codedon_model::RootRelativePath::parse("src/a/b.rs").expect("p")));
        assert!(
            !include.matches(&codedon_model::RootRelativePath::parse("tests/a.rs").expect("p"))
        );
        assert!(Include::compile("../x").is_err());
        assert!(Include::compile("/etc/x").is_err());
    }

    #[test]
    fn child_paths_are_root_relative() {
        let dir = codedon_model::RootRelativePath::parse("src").expect("dir");
        let child = join_child(&dir, "main.rs").expect("child");
        assert_eq!(child.as_str(), "src/main.rs");
        assert!(join_child(&dir, "a/b").is_err());
    }
}
