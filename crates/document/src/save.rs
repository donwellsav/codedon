//! The save/conflict decision — a pure function over the three facts that decide it.
//!
//! # The five outcomes (architecture §4.1 E1.2, research §3.4)
//!
//! | situation | decision | UI |
//! | --- | --- | --- |
//! | disk digest == the session's base | [`SaveDecision::Ok`] | clear dirty, new base, "saved" |
//! | disk changed, session base is the one served | [`Conflict`]`(External)` | clean buffer: reload; dirty: Merge / Reload (discard) / Overwrite (explicit) |
//! | the engine's served base/revision is not the request's | [`Conflict`]`(Base)` | re-read, never write |
//! | the file is gone | [`Conflict`]`(Deleted)` | Save re-creates (explicit) or Save As |
//!
//! `conflict_base` is only decidable with **engine-side** state: "the base is stale" is not a fact
//! about the disk. The engine keeps a bounded per-buffer registry
//! (`document_id → { revision, base, last_served_digest }`) and this function receives the entry it
//! holds; the crate stays free of the registry itself.
//!
//! # What this function never does
//!
//! It never merges, never overwrites and never reloads — it names the state. The UI's conflict
//! dialog and the engine's merge route are the actions; "no auto-overwrite of an externally changed
//! file, no silent reload of a dirty buffer, no silent re-encode of a lossy buffer" are properties of
//! the callers that this decision makes expressible.

use codedon_model::FileDigest;

/// The stamp of a file's bytes at a point in time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStamp {
    /// Byte length.
    pub size: u64,
    /// Last modification time in Unix milliseconds, when the platform reports one.
    pub modified_ms: Option<i64>,
    /// SHA-256 of the **file bytes** (not of the decoded text: a save changes bytes).
    pub digest: FileDigest,
}

/// The engine's record of what it last served for a buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionBase {
    /// Monotonic per-buffer revision, incremented on every successful save and every re-read.
    pub revision: u64,
    /// The stamp the engine served (and therefore the base the client holds).
    pub base: FileStamp,
}

/// What a save request claims.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveRequest {
    /// The revision the client's base came from.
    pub revision: u64,
    /// The digest the client believes the file has. `None` = unconditional write (an explicit
    /// overwrite/new file); the UI only sends this for the "Overwrite" action or a create.
    pub base_digest: Option<FileDigest>,
    /// True when the client intends to create a file that does not exist.
    pub create: bool,
}

/// Why a save conflicted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConflictKind {
    /// The file changed on disk since the client's base. `details.kind = "external"`.
    External,
    /// The engine no longer has the base the client expected (stale revision or served digest).
    /// `details.kind = "base"`.
    Base,
    /// The file no longer exists on disk. `details.kind = "deleted"`.
    Deleted,
}

impl ConflictKind {
    /// The wire label for `details.kind`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::External => "external",
            Self::Base => "base",
            Self::Deleted => "deleted",
        }
    }
}

/// The conflict facts the UI needs to render its dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    /// Which of the three conflicts this is.
    pub kind: ConflictKind,
    /// What the disk has now, when it still exists.
    pub disk: Option<FileStamp>,
    /// The digest the engine last served, when it has a session.
    pub served_digest: Option<FileDigest>,
}

/// The decision a save request receives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveDecision {
    /// The write may proceed; the engine performs it and returns the new stamp.
    Ok,
    /// Do not write. The UI (or the merge route) acts on the conflict.
    Conflict(Conflict),
}

/// Decide a save from the session registry, the request and the disk.
///
/// Order matters and is the research's: the **session** check runs first (`conflict_base` is about
/// the engine's state, not the disk), then the **disk** digest check (`conflict_external`), then the
/// create/deleted cases.
#[must_use]
pub fn decide(
    served: Option<&SessionBase>,
    request: &SaveRequest,
    disk: Option<&FileStamp>,
) -> SaveDecision {
    // A deleted file is its own state: the UI offers an explicit re-create, never a silent one.
    let Some(disk) = disk else {
        if request.create {
            // An explicit create of a missing file is a legitimate write.
            return SaveDecision::Ok;
        }
        return SaveDecision::Conflict(Conflict {
            kind: ConflictKind::Deleted,
            disk: None,
            served_digest: served.map(|session| session.base.digest.clone()),
        });
    };

    // The session must be the one the client's base came from. Without a session (engine restart,
    // eviction) the honest answer is "re-read and re-present", never a write.
    let Some(session) = served else {
        return SaveDecision::Conflict(Conflict {
            kind: ConflictKind::Base,
            disk: Some(disk.clone()),
            served_digest: None,
        });
    };
    if session.revision != request.revision {
        return SaveDecision::Conflict(Conflict {
            kind: ConflictKind::Base,
            disk: Some(disk.clone()),
            served_digest: Some(session.base.digest.clone()),
        });
    }

    // An unconditional save (an explicitly labelled overwrite) skips the digest comparison but still
    // required the session above, so a stale client cannot silently overwrite.
    if let Some(base) = &request.base_digest {
        if &session.base.digest != base {
            return SaveDecision::Conflict(Conflict {
                kind: ConflictKind::Base,
                disk: Some(disk.clone()),
                served_digest: Some(session.base.digest.clone()),
            });
        }
        if &disk.digest != base {
            return SaveDecision::Conflict(Conflict {
                kind: ConflictKind::External,
                disk: Some(disk.clone()),
                served_digest: Some(session.base.digest.clone()),
            });
        }
    }

    SaveDecision::Ok
}

#[cfg(test)]
mod tests {
    use super::{ConflictKind, FileStamp, SaveDecision, SaveRequest, SessionBase, decide};
    use codedon_model::FileDigest;

    fn digest(seed: u8) -> FileDigest {
        let hex: String = std::iter::repeat_n(format!("{seed:02x}"), 32).collect();
        FileDigest::parse(&hex).expect("digest")
    }

    fn stamp(seed: u8) -> FileStamp {
        FileStamp {
            size: u64::from(seed),
            modified_ms: Some(1_700_000_000_000),
            digest: digest(seed),
        }
    }

    fn served(seed: u8, revision: u64) -> SessionBase {
        SessionBase {
            revision,
            base: stamp(seed),
        }
    }

    fn request(seed: u8, revision: u64) -> SaveRequest {
        SaveRequest {
            revision,
            base_digest: Some(digest(seed)),
            create: false,
        }
    }

    #[test]
    fn a_matching_disk_and_session_is_ok() {
        let session = served(1, 3);
        assert_eq!(
            decide(Some(&session), &request(1, 3), Some(&stamp(1))),
            SaveDecision::Ok
        );
    }

    #[test]
    fn a_changed_disk_is_conflict_external() {
        let session = served(1, 3);
        match decide(Some(&session), &request(1, 3), Some(&stamp(2))) {
            SaveDecision::Conflict(conflict) => {
                assert_eq!(conflict.kind, ConflictKind::External);
                assert_eq!(conflict.disk, Some(stamp(2)));
                assert_eq!(conflict.served_digest, Some(digest(1)));
            }
            other => panic!("expected external conflict, got {other:?}"),
        }
    }

    #[test]
    fn a_stale_revision_or_digest_is_conflict_base_even_when_the_disk_agrees() {
        for (served, request) in [
            (Some(served(1, 2)), request(1, 3)),
            (Some(served(1, 3)), request(2, 3)),
            (None, request(1, 3)),
        ] {
            match decide(served.as_ref(), &request, Some(&stamp(1))) {
                SaveDecision::Conflict(conflict) => {
                    assert_eq!(conflict.kind, ConflictKind::Base, "{served:?} {request:?}");
                }
                other => panic!("expected base conflict, got {other:?}"),
            }
        }
    }

    #[test]
    fn a_deleted_file_is_its_own_state_and_create_is_explicit() {
        let session = served(1, 3);
        match decide(Some(&session), &request(1, 3), None) {
            SaveDecision::Conflict(conflict) => {
                assert_eq!(conflict.kind, ConflictKind::Deleted);
                assert!(conflict.disk.is_none());
            }
            other => panic!("expected deleted, got {other:?}"),
        }
        let create = SaveRequest {
            revision: 0,
            base_digest: None,
            create: true,
        };
        assert_eq!(decide(None, &create, None), SaveDecision::Ok);
    }

    #[test]
    fn an_unconditional_overwrite_still_needs_a_current_session() {
        let unconditional = SaveRequest {
            revision: 3,
            base_digest: None,
            create: false,
        };
        assert_eq!(
            decide(Some(&served(1, 3)), &unconditional, Some(&stamp(9))),
            SaveDecision::Ok,
            "an explicitly labelled overwrite ignores the disk digest"
        );
        assert!(matches!(
            decide(Some(&served(1, 2)), &unconditional, Some(&stamp(9))),
            SaveDecision::Conflict(_)
        ));
    }

    #[test]
    fn conflict_labels_are_the_contracts_details_kind() {
        assert_eq!(ConflictKind::External.label(), "external");
        assert_eq!(ConflictKind::Base.label(), "base");
        assert_eq!(ConflictKind::Deleted.label(), "deleted");
    }
}
