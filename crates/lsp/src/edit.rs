//! Edit safety: the preview/apply protocol for server-originated edits.
//!
//! This is the part of the previous engine the architecture explicitly called valuable (§4.1 E5),
//! turned into a two-step protocol:
//!
//! 1. **Preview** ([`EditPlans::preview`]) takes a `WorkspaceEdit` from the server, converts every
//!    `TextEdit` from UTF-16 to byte offsets against the file's **current** text through the
//!    document crate, reads each target's `sha256` through the confined fs boundary, refuses
//!    targets outside the root / in `.git`/`.codedon` / secret-classified, and returns a plan. It
//!    writes **nothing**.
//! 2. **Apply** ([`EditPlans::apply`]) re-reads every target under the boundary's write lock,
//!    compares each digest to the plan's `base_sha256`, and — before writing a byte — aborts the
//!    whole sweep with [`LspError::EditStale`] if any target changed. Writes are atomic; a write
//!    failure rolls back the files already written from the in-memory originals.
//!
//! Plans are single-use and expire after [`PLAN_TTL`]. `workspace/applyEdit` from a server is
//! answered `applied: false` (see `client`) and converted into this same plan by the engine, so
//! there is exactly one write path.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use codedon_core::boundary::WorkspaceFs;
use codedon_core::secret::SecretPolicy;
use codedon_model::{AbsolutePath, FileDigest, RootRelativePath};
use lsp_types::{DocumentChanges, TextDocumentEdit, TextEdit, WorkspaceEdit};
use uuid::Uuid;

use crate::client::file_uri_to_path;
use crate::error::LspError;

/// How long a plan stays applicable (research §4.6: 60 s).
pub const PLAN_TTL: std::time::Duration = std::time::Duration::from_secs(60);
/// The largest total edit payload a plan may contain (research §4.6: 8 MiB).
pub const MAX_PLAN_BYTES: u64 = 8 * 1024 * 1024;

/// One byte-range edit inside a planned file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangedEdit {
    /// Byte offset of the start (in the **original** text).
    pub byte_start: u32,
    /// Byte offset one past the end (in the original text).
    pub byte_end: u32,
    /// The replacement text.
    pub new_text: String,
}

/// One file the plan will write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedFile {
    /// The root-relative target path.
    pub path: RootRelativePath,
    /// The SHA-256 of the bytes the plan was computed against.
    pub base_sha256: String,
    /// The original text (for rollback).
    pub original: String,
    /// The full replacement text.
    pub replacement: String,
    /// True when the file did not exist and the plan creates it.
    pub create: bool,
    /// The individual edits, for the UI's preview.
    pub edits: Vec<RangedEdit>,
}

/// A target the plan refuses, with the stable reason the UI shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedEdit {
    /// The path as the server named it.
    pub path: String,
    /// `outside_root` | `vcs` | `secret` | `not_found` | `too_large` | `overlapping_edits` |
    /// `resource_operation_unsupported` | `invalid_utf16` | `binary`
    pub reason: &'static str,
}

/// The preview result (`LspEditPlan` on the wire).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditPlan {
    /// The single-use id (`plan_<uuid>`).
    pub plan_id: String,
    /// What the server called the edit.
    pub title: String,
    /// The files to write.
    pub edits: Vec<PlannedFile>,
    /// The total payload bytes.
    pub total_bytes: u64,
    /// The targets that were refused.
    pub refused: Vec<RefusedEdit>,
    /// When the plan was created (Unix ms), for the TTL.
    pub created_at_ms: i64,
}

/// What an apply did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyOutcome {
    /// The files written.
    pub applied: Vec<RootRelativePath>,
    /// The files whose replacement equalled the original (no write needed).
    pub unchanged: Vec<RootRelativePath>,
}

/// The plan store (one per engine).
#[derive(Debug, Default)]
pub struct EditPlans {
    plans: Mutex<HashMap<String, EditPlan>>,
}

impl EditPlans {
    /// A fresh, empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The number of live plans (tests).
    #[must_use]
    pub fn len(&self) -> usize {
        self.plans
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// True when no plan is live.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Build a plan from a server `WorkspaceEdit`. Writes nothing.
    pub fn preview(
        &self,
        root: &AbsolutePath,
        fs: &WorkspaceFs,
        title: impl Into<String>,
        edit: &WorkspaceEdit,
    ) -> Result<EditPlan, LspError> {
        let mut planned: Vec<PlannedFile> = Vec::new();
        let mut refused: Vec<RefusedEdit> = Vec::new();
        let mut total_bytes = 0_u64;

        if let Some(changes) = &edit.changes {
            for (uri, edits) in changes {
                consider(
                    root,
                    fs,
                    uri.as_str(),
                    edits,
                    &mut planned,
                    &mut refused,
                    &mut total_bytes,
                );
            }
        }
        if let Some(changes) = &edit.document_changes {
            match changes {
                DocumentChanges::Edits(edits) => {
                    for TextDocumentEdit {
                        text_document,
                        edits,
                        ..
                    } in edits
                    {
                        let text_edits = text_edits_of(edits);
                        consider(
                            root,
                            fs,
                            text_document.uri.as_str(),
                            &text_edits,
                            &mut planned,
                            &mut refused,
                            &mut total_bytes,
                        );
                    }
                }
                DocumentChanges::Operations(operations) => {
                    for operation in operations {
                        match operation {
                            lsp_types::DocumentChangeOperation::Edit(edit) => {
                                let text_edits = text_edits_of(&edit.edits);
                                consider(
                                    root,
                                    fs,
                                    edit.text_document.uri.as_str(),
                                    &text_edits,
                                    &mut planned,
                                    &mut refused,
                                    &mut total_bytes,
                                );
                            }
                            lsp_types::DocumentChangeOperation::Op(operation) => {
                                // Resource operations are refused in step 8: there is no single
                                // boundary primitive for create/delete/rename with rollback yet,
                                // and a half-applied resource op is exactly the failure mode this
                                // protocol exists to prevent.
                                let path = match operation {
                                    lsp_types::ResourceOp::Create(create) => {
                                        create.uri.as_str().to_string()
                                    }
                                    lsp_types::ResourceOp::Rename(rename) => {
                                        rename.old_uri.as_str().to_string()
                                    }
                                    lsp_types::ResourceOp::Delete(delete) => {
                                        delete.uri.as_str().to_string()
                                    }
                                };
                                refused.push(RefusedEdit {
                                    path,
                                    reason: "resource_operation_unsupported",
                                });
                            }
                        }
                    }
                }
            }
        }

        if total_bytes > MAX_PLAN_BYTES {
            return Err(LspError::EditTargetRefused {
                path: planned
                    .first()
                    .map(|file| file.path.as_str().to_string())
                    .unwrap_or_default(),
                reason: "too_large".to_string(),
            });
        }
        let plan = EditPlan {
            plan_id: format!("plan_{}", Uuid::new_v4()),
            title: title.into(),
            edits: planned,
            total_bytes,
            refused,
            created_at_ms: crate::detect::now_millis(),
        };
        self.plans
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(plan.plan_id.clone(), plan.clone());
        Ok(plan)
    }

    /// Apply a plan: verify every digest first, then write atomically, rolling back on failure.
    pub fn apply(
        &self,
        root: &AbsolutePath,
        fs: &WorkspaceFs,
        plan_id: &str,
    ) -> Result<ApplyOutcome, LspError> {
        let plan = {
            let mut plans = self.plans.lock().unwrap_or_else(PoisonError::into_inner);
            // Single use: consuming it at the start means a double-apply is `lsp_edit_plan_expired`
            // and a retry always needs a fresh preview with fresh digests.
            plans.remove(plan_id).ok_or_else(|| LspError::PlanExpired {
                plan_id: plan_id.to_string(),
            })?
        };
        if crate::detect::now_millis().saturating_sub(plan.created_at_ms)
            > i64::try_from(PLAN_TTL.as_millis()).unwrap_or(i64::MAX)
        {
            return Err(LspError::PlanExpired {
                plan_id: plan.plan_id,
            });
        }
        // Phase 1: verify every target's digest **before** writing anything.
        for file in &plan.edits {
            let stamp = fs.file_stamp(&file.path)?;
            let Some(stamp) = stamp else {
                return Err(LspError::EditStale {
                    path: file.path.as_str().to_string(),
                });
            };
            if stamp.digest.as_str() != file.base_sha256 {
                return Err(LspError::EditStale {
                    path: file.path.as_str().to_string(),
                });
            }
        }
        // Phase 2: write. On a failure, restore what was written from the in-memory originals.
        let mut applied: Vec<RootRelativePath> = Vec::new();
        let mut unchanged: Vec<RootRelativePath> = Vec::new();
        for file in &plan.edits {
            if file.replacement == file.original && !file.create {
                unchanged.push(file.path.clone());
                continue;
            }
            let base = FileDigest::parse(&file.base_sha256).ok();
            let result = fs.write_capped(
                &file.path,
                file.replacement.as_bytes(),
                base.as_ref(),
                file.create,
                SecretPolicy::Refuse,
                MAX_PLAN_BYTES,
            );
            match result {
                Ok(_) => applied.push(file.path.clone()),
                Err(error) => {
                    rollback(fs, &plan, &applied);
                    return Err(LspError::Core(error));
                }
            }
        }
        let _ = root;
        Ok(ApplyOutcome { applied, unchanged })
    }
}

/// Flatten the two edit shapes LSP allows inside a document change.
fn text_edits_of(
    edits: &[lsp_types::OneOf<TextEdit, lsp_types::AnnotatedTextEdit>],
) -> Vec<TextEdit> {
    edits
        .iter()
        .map(|edit| match edit {
            lsp_types::OneOf::Left(text_edit) => text_edit.clone(),
            lsp_types::OneOf::Right(annotated) => annotated.text_edit.clone(),
        })
        .collect()
}

/// Consider one document's edits: plan them or record the refusal. Never writes.
fn consider(
    root: &AbsolutePath,
    fs: &WorkspaceFs,
    uri: &str,
    edits: &[TextEdit],
    planned: &mut Vec<PlannedFile>,
    refused: &mut Vec<RefusedEdit>,
    total_bytes: &mut u64,
) {
    let Some(path) = workspace_relative_path(root, uri) else {
        refused.push(RefusedEdit {
            path: uri.to_string(),
            reason: "outside_root",
        });
        return;
    };
    match plan_file(fs, &path, edits) {
        Ok(file) => {
            *total_bytes = total_bytes.saturating_add(file.replacement.len() as u64);
            planned.push(file);
        }
        Err(reason) => refused.push(RefusedEdit {
            path: path.as_str().to_string(),
            reason,
        }),
    }
}

/// Restore the files written so far from the plan's originals.
fn rollback(fs: &WorkspaceFs, plan: &EditPlan, applied: &[RootRelativePath]) {
    for path in applied.iter().rev() {
        if let Some(file) = plan.edits.iter().find(|file| &file.path == path) {
            let _ = fs.write_capped(
                path,
                file.original.as_bytes(),
                None,
                false,
                SecretPolicy::Warn,
                MAX_PLAN_BYTES,
            );
        }
    }
}

/// Convert one URI to a workspace-relative path, refusing anything outside the root.
fn workspace_relative_path(root: &AbsolutePath, uri: &str) -> Option<RootRelativePath> {
    let path = file_uri_to_path(uri)?;
    if path.is_absolute() {
        let native_root = std::path::Path::new(root.as_str());
        let relative = path.strip_prefix(native_root).ok()?;
        let text = relative
            .components()
            .map(|component| component.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        RootRelativePath::parse(&text).ok()
    } else {
        RootRelativePath::parse(&path.to_string_lossy()).ok()
    }
}

/// Compute one file's plan: read it, convert the UTF-16 edit ranges to bytes, splice.
fn plan_file(
    fs: &WorkspaceFs,
    path: &RootRelativePath,
    edits: &[TextEdit],
) -> Result<PlannedFile, &'static str> {
    let read = fs
        .read(path, None, SecretPolicy::Refuse)
        .map_err(|error| match error {
            codedon_core::CoreError::NotFound { .. } => "not_found",
            codedon_core::CoreError::SecretRefused { .. } => "secret",
            codedon_core::CoreError::VcsInternal { .. } => "vcs",
            codedon_core::CoreError::Binary { .. } => "binary",
            codedon_core::CoreError::EncodingUnsupported { .. } => "invalid_utf16",
            codedon_core::CoreError::TooLarge { .. } => "too_large",
            _ => "not_found",
        })?;
    if read.truncated {
        return Err("too_large");
    }
    let Some(digest) = read.entry.meta.digest else {
        return Err("not_found");
    };
    let text = read.content;
    let index = codedon_document::LineIndex::new(&text);
    let mut ranged: Vec<RangedEdit> = Vec::with_capacity(edits.len());
    for edit in edits {
        let start = utf16_byte(
            &index,
            &text,
            edit.range.start.line,
            edit.range.start.character,
        )
        .ok_or("invalid_utf16")?;
        let end = utf16_byte(&index, &text, edit.range.end.line, edit.range.end.character)
            .ok_or("invalid_utf16")?;
        if start > end {
            return Err("invalid_utf16");
        }
        ranged.push(RangedEdit {
            byte_start: start,
            byte_end: end,
            new_text: edit.new_text.clone(),
        });
    }
    ranged.sort_by_key(|edit| (edit.byte_start, edit.byte_end));
    for pair in ranged.windows(2) {
        if pair[0].byte_end > pair[1].byte_start {
            return Err("overlapping_edits");
        }
    }
    let mut replacement = text.clone();
    for edit in ranged.iter().rev() {
        let start = usize::try_from(edit.byte_start).map_err(|_| "too_large")?;
        let end = usize::try_from(edit.byte_end).map_err(|_| "too_large")?;
        if !replacement.is_char_boundary(start) || !replacement.is_char_boundary(end) {
            return Err("invalid_utf16");
        }
        replacement.replace_range(start..end, &edit.new_text);
    }
    Ok(PlannedFile {
        path: path.clone(),
        base_sha256: digest.as_str().to_string(),
        original: text,
        replacement,
        create: false,
        edits: ranged,
    })
}

fn utf16_byte(
    index: &codedon_document::LineIndex,
    text: &str,
    line: u32,
    character: u32,
) -> Option<u32> {
    index
        .position_to_byte(text, codedon_document::Position::new(line, character))
        .ok()
        .map(|byte| byte.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use codedon_core::boundary::FsCaps;
    use lsp_types::{
        OptionalVersionedTextDocumentIdentifier, Position as LspPosition, Range as LspRange,
        TextDocumentEdit, Uri,
    };

    fn root_and_fs(temp: &tempfile::TempDir) -> (AbsolutePath, WorkspaceFs) {
        std::fs::create_dir_all(temp.path().join(".git")).expect("git");
        let root = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root");
        let fs = WorkspaceFs::new(&root, false, FsCaps::default()).expect("fs");
        (root, fs)
    }

    fn edit_for(text_document_uri: &str, edits: Vec<TextEdit>) -> WorkspaceEdit {
        WorkspaceEdit {
            changes: None,
            document_changes: Some(DocumentChanges::Edits(vec![TextDocumentEdit {
                text_document: OptionalVersionedTextDocumentIdentifier {
                    uri: text_document_uri.parse().expect("uri"),
                    version: None,
                },
                edits: edits.into_iter().map(lsp_types::OneOf::Left).collect(),
            }])),
            change_annotations: None,
        }
    }

    fn range(start: (u32, u32), end: (u32, u32)) -> LspRange {
        LspRange {
            start: LspPosition {
                line: start.0,
                character: start.1,
            },
            end: LspPosition {
                line: end.0,
                character: end.1,
            },
        }
    }

    #[test]
    fn preview_then_apply_edits_and_verifies_the_digest() {
        let temp = tempfile::TempDir::new().expect("temp");
        let (root, fs) = root_and_fs(&temp);
        std::fs::write(temp.path().join("a.rs"), "fn old() {}\n").expect("write");
        let uri = crate::client::path_to_file_uri(&temp.path().join("a.rs"));
        let plans = EditPlans::new();
        let edit = edit_for(
            &uri,
            vec![TextEdit {
                range: range((0, 3), (0, 6)),
                new_text: "new".to_string(),
            }],
        );
        let plan = plans
            .preview(&root, &fs, "Rename old to new", &edit)
            .expect("preview");
        assert!(plan.refused.is_empty());
        assert_eq!(plan.edits.len(), 1);
        assert_eq!(plan.edits[0].replacement, "fn new() {}\n");
        std::fs::write(temp.path().join("a.rs"), "fn old() {}\n").expect("rewrite");

        let outcome = plans.apply(&root, &fs, &plan.plan_id).expect("apply");
        assert_eq!(outcome.applied.len(), 1);
        assert_eq!(
            std::fs::read_to_string(temp.path().join("a.rs")).expect("read"),
            "fn new() {}\n"
        );
        // Single use.
        assert!(matches!(
            plans.apply(&root, &fs, &plan.plan_id),
            Err(LspError::PlanExpired { .. })
        ));
    }

    #[test]
    #[allow(clippy::mutable_key_type)] // lsp_types::Uri is a newtype with an atomically-refcounted inner string; the test builds a plain map
    fn a_stale_target_aborts_the_whole_sweep_before_writing() {
        let temp = tempfile::TempDir::new().expect("temp");
        let (root, fs) = root_and_fs(&temp);
        std::fs::write(temp.path().join("a.rs"), "fn a() {}\n").expect("a");
        std::fs::write(temp.path().join("b.rs"), "fn b() {}\n").expect("b");
        let plans = EditPlans::new();
        let mut changes: std::collections::HashMap<Uri, Vec<TextEdit>> =
            std::collections::HashMap::new();
        changes.insert(
            crate::client::path_to_file_uri(&temp.path().join("a.rs"))
                .parse()
                .expect("uri"),
            vec![TextEdit {
                range: range((0, 0), (0, 2)),
                new_text: "pub".to_string(),
            }],
        );
        changes.insert(
            crate::client::path_to_file_uri(&temp.path().join("b.rs"))
                .parse()
                .expect("uri"),
            vec![TextEdit {
                range: range((0, 0), (0, 2)),
                new_text: "pub".to_string(),
            }],
        );
        let edit = WorkspaceEdit {
            changes: Some(changes),
            document_changes: None,
            change_annotations: None,
        };
        let plan = plans.preview(&root, &fs, "bulk", &edit).expect("preview");
        // Change one target after the preview.
        std::fs::write(temp.path().join("b.rs"), "fn b_changed() {}\n").expect("b2");
        let outcome = plans.apply(&root, &fs, &plan.plan_id);
        assert!(
            matches!(outcome, Err(LspError::EditStale { .. })),
            "{outcome:?}"
        );
        assert_eq!(
            std::fs::read_to_string(temp.path().join("a.rs")).expect("a"),
            "fn a() {}\n",
            "no file may be written when a target is stale"
        );
    }

    #[test]
    #[allow(clippy::mutable_key_type)] // see a_stale_target_aborts_the_whole_sweep_before_writing
    fn outside_root_vcs_and_secret_targets_are_refused() {
        let temp = tempfile::TempDir::new().expect("temp");
        let (root, fs) = root_and_fs(&temp);
        std::fs::write(temp.path().join(".git/config"), "[core]\n").expect("git");
        std::fs::write(temp.path().join(".env"), "SECRET=1\n").expect("env");
        let plans = EditPlans::new();
        let outside = crate::client::path_to_file_uri(std::path::Path::new(if cfg!(windows) {
            "C:\\outside\\x.rs"
        } else {
            "/outside/x.rs"
        }));
        let git = crate::client::path_to_file_uri(&temp.path().join(".git").join("config"));
        let secret = crate::client::path_to_file_uri(&temp.path().join(".env"));
        let mut changes: std::collections::HashMap<Uri, Vec<TextEdit>> =
            std::collections::HashMap::new();
        for uri in [outside, git, secret] {
            changes.insert(
                uri.parse().expect("uri"),
                vec![TextEdit {
                    range: range((0, 0), (0, 0)),
                    new_text: "x".to_string(),
                }],
            );
        }
        let edit = WorkspaceEdit {
            changes: Some(changes),
            document_changes: None,
            change_annotations: None,
        };
        let plan = plans
            .preview(&root, &fs, "refused", &edit)
            .expect("preview");
        assert!(plan.edits.is_empty());
        let reasons: Vec<&str> = plan.refused.iter().map(|refused| refused.reason).collect();
        assert!(reasons.contains(&"outside_root"), "{reasons:?}");
        assert!(reasons.contains(&"vcs"), "{reasons:?}");
        assert!(reasons.contains(&"secret"), "{reasons:?}");
    }

    #[test]
    fn resource_operations_are_refused_not_half_applied() {
        let temp = tempfile::TempDir::new().expect("temp");
        let (root, fs) = root_and_fs(&temp);
        let plans = EditPlans::new();
        let edit = WorkspaceEdit {
            changes: None,
            document_changes: Some(DocumentChanges::Operations(vec![
                lsp_types::DocumentChangeOperation::Op(lsp_types::ResourceOp::Create(
                    lsp_types::CreateFile {
                        uri: crate::client::path_to_file_uri(&temp.path().join("new.rs"))
                            .parse()
                            .expect("uri"),
                        options: None,
                        annotation_id: None,
                    },
                )),
            ])),
            change_annotations: None,
        };
        let plan = plans.preview(&root, &fs, "create", &edit).expect("preview");
        assert!(plan.edits.is_empty());
        assert_eq!(plan.refused[0].reason, "resource_operation_unsupported");
        assert!(!temp.path().join("new.rs").exists());
    }

    #[test]
    fn an_expired_plan_is_refused() {
        let temp = tempfile::TempDir::new().expect("temp");
        let (root, fs) = root_and_fs(&temp);
        std::fs::write(temp.path().join("a.rs"), "fn a() {}\n").expect("a");
        let plans = EditPlans::new();
        let uri = crate::client::path_to_file_uri(&temp.path().join("a.rs"));
        let edit = edit_for(
            &uri,
            vec![TextEdit {
                range: range((0, 0), (0, 2)),
                new_text: "pub".to_string(),
            }],
        );
        let mut plan = plans.preview(&root, &fs, "x", &edit).expect("preview");
        plan.created_at_ms = 0;
        plans
            .plans
            .lock()
            .expect("lock")
            .insert(plan.plan_id.clone(), plan.clone());
        assert!(matches!(
            plans.apply(&root, &fs, &plan.plan_id),
            Err(LspError::PlanExpired { .. })
        ));
    }
}
