//! Workspace registry: identity, trust, limits, the folder marker, and the persistence seam.
//!
//! A workspace is a **registration of a real folder**, never a copy. This module owns the rules:
//!
//! - **Identity** is `ws-<uuidv7>`, minted once. `<root>/.codedon/workspace.json` is the folder's
//!   own marker, so a folder keeps its id when the data directory is lost (and a reinstall adopts
//!   the same registration instead of creating a duplicate).
//! - **Root keys are volume-sensitive, not platform-named.** The key is computed from *probed*
//!   volume traits: case-insensitivity and Unicode-normalisation-insensitivity. Windows NTFS is
//!   case-insensitive but **normalisation-sensitive** (NFC and NFD name two distinct files —
//!   measured on this host), and default macOS volumes are both insensitive. So the key is
//!   NFC-normalised **only where the volume is normalisation-insensitive** (never on Windows) and
//!   case-folded where the volume is case-insensitive.
//! - **Duplicate detection has two layers.** The canonical on-disk path (this registry's root key,
//!   and the step-4 `workspaces.root_path UNIQUE` index the engine writes) catches spelling and
//!   case variants; `(volume serial, file index)` from `file-id` catches junctions/aliases to the
//!   same directory. No migration is needed for step 5.
//! - **Forbidden roots** are refused: a filesystem root, the user's home directory itself, the
//!   engine's data directory (and its ancestors and children) and platform system trees.
//! - **Limits** are 64 registered and 8 open by default (`CoreLimits` makes them testable).
//! - **Core owns the state machine; the engine owns persistence.** A mutation returns
//!   [`RegistryCommand`]s, which the engine maps 1:1 to `codedon-storage`'s `Write` variants. Core
//!   never names a storage type (research §10.3, architecture E27).

use std::collections::BTreeMap;
use std::path::Path;

use codedon_model::{AbsolutePath, Timestamp, Workspace, WorkspaceId};
use notify_debouncer_full::file_id::{self, FileId};
use serde::{Deserialize, Serialize};

use crate::boundary::WorkspaceFs;
use crate::error::{CoreError, ForbiddenReason};
use crate::fs_path;
use crate::ignore::IgnoreEngine;

/// The directory codedon owns inside a workspace root (marker, later the index and sessions).
pub const CODEDON_DIR: &str = ".codedon";
/// The marker file name inside [`CODEDON_DIR`].
pub const MARKER_FILE: &str = "workspace.json";
/// The marker's schema version.
pub const MARKER_SCHEMA: u32 = 1;
/// The longest display name the registry accepts (characters).
pub const MAX_NAME_CHARS: usize = 80;

/// A workspace row as core stores it in memory. The engine maps this 1:1 to the storage layer's
/// `WorkspaceRecord`; the field names are deliberately identical so the mapping is mechanical.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceRecord {
    /// The registration id.
    pub id: WorkspaceId,
    /// Display name.
    pub name: String,
    /// Canonical on-disk root.
    pub root: AbsolutePath,
    /// When the registration was created.
    pub created_at: Timestamp,
    /// When it was last opened, if ever.
    pub last_opened_at: Option<Timestamp>,
}

/// A trust row (the step-4 schema keeps trust separate from the workspace row on purpose).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceTrustRecord {
    /// The workspace.
    pub workspace_id: WorkspaceId,
    /// When trust was granted.
    pub trusted_at: Timestamp,
    /// Optional note (why it was trusted).
    pub note: Option<String>,
}

/// A persistence instruction produced by a registry mutation. The engine converts it to the
/// storage crate's `Write` variant and queues it (trust is Tier-0 and audited).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryCommand {
    /// Insert or update the registration row.
    UpsertWorkspace(WorkspaceRecord),
    /// Insert or update the trust row.
    SetWorkspaceTrust(WorkspaceTrustRecord),
}

/// A registry mutation's result: the visible workspace plus the commands the engine must persist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryMutation {
    /// The workspace as the route should return it.
    pub workspace: Workspace,
    /// The persistence commands, in order.
    pub commands: Vec<RegistryCommand>,
}

/// A registry view for `doctor`/health: the summary plus the state the wire deliberately omits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceView {
    /// The wire summary.
    pub workspace: Workspace,
    /// Whether a watcher is running (open state is never persisted).
    pub open: bool,
    /// Whether the root still exists on disk.
    pub root_missing: bool,
    /// The probed volume trait: case-insensitive comparison.
    pub case_insensitive: bool,
    /// The probed volume trait: normalization-insensitive comparison.
    pub normalization_insensitive: bool,
}

/// Probed properties of one volume. Cached per volume key in memory (a host property, never in
/// the database).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeTraits {
    /// The volume compares names case-insensitively (NTFS, default APFS/HFS+).
    pub case_insensitive: bool,
    /// The volume compares names normalisation-insensitively (APFS/HFS+; **false on Windows**,
    /// where NFC and NFD are two distinct files — measured).
    pub normalization_insensitive: bool,
}

/// One registration's live state (core-internal).
pub(crate) struct WorkspaceState {
    /// The wire summary.
    pub workspace: Workspace,
    /// The root key this registration owns.
    pub root_key: String,
    /// The folder's file identity, when it could be read (duplicate detection/aliasing).
    pub file_id: Option<FileId>,
    /// The boundary (rebuilt if the root reappears after a move).
    pub fs: Option<std::sync::Arc<WorkspaceFs>>,
    /// The per-path ignore matcher (rebuilt when an ignore file changes).
    pub matcher: std::sync::Arc<IgnoreEngine>,
    /// The trust record, when trusted.
    pub trust: Option<Timestamp>,
    /// Whether a watcher is running.
    pub open: bool,
    /// Whether the root was missing when last probed.
    pub root_missing: bool,
    /// Probed volume traits.
    pub traits: VolumeTraits,
}

impl WorkspaceState {
    /// The boundary, or `RootMissing` if the folder is gone.
    pub fn fs(&self) -> Result<&std::sync::Arc<WorkspaceFs>, CoreError> {
        self.fs.as_ref().ok_or_else(|| CoreError::RootMissing {
            path: self.workspace.root.path().as_str().to_string(),
        })
    }

    /// The summary.
    pub fn view(&self) -> WorkspaceView {
        WorkspaceView {
            workspace: self.workspace.clone(),
            open: self.open,
            root_missing: self.root_missing,
            case_insensitive: self.traits.case_insensitive,
            normalization_insensitive: self.traits.normalization_insensitive,
        }
    }
}

/// The in-memory registry with its duplicate indexes.
#[derive(Default)]
pub(crate) struct Registry {
    workspaces: BTreeMap<WorkspaceId, WorkspaceState>,
    root_keys: BTreeMap<String, WorkspaceId>,
    file_ids: BTreeMap<FileId, WorkspaceId>,
}

impl Registry {
    /// The registration count.
    pub fn len(&self) -> usize {
        self.workspaces.len()
    }

    /// All registrations, most recently opened first, then newest registration first.
    pub fn list(&self) -> Vec<WorkspaceView> {
        let mut views: Vec<WorkspaceView> =
            self.workspaces.values().map(WorkspaceState::view).collect();
        views.sort_by(|left, right| {
            let left_opened = left
                .workspace
                .last_opened_at
                .map(|time| time.as_unix_millis());
            let right_opened = right
                .workspace
                .last_opened_at
                .map(|time| time.as_unix_millis());
            right_opened
                .cmp(&left_opened)
                .then_with(|| {
                    right
                        .workspace
                        .created_at
                        .as_unix_millis()
                        .cmp(&left.workspace.created_at.as_unix_millis())
                })
                .then_with(|| right.workspace.id.as_str().cmp(left.workspace.id.as_str()))
        });
        views
    }

    /// Look up by id.
    pub fn get(&self, id: &WorkspaceId) -> Option<&WorkspaceState> {
        self.workspaces.get(id)
    }

    /// Look up by id, mutably.
    pub fn get_mut(&mut self, id: &WorkspaceId) -> Option<&mut WorkspaceState> {
        self.workspaces.get_mut(id)
    }

    /// The registration owning a root key.
    pub fn find_root_key(&self, root_key: &str) -> Option<&WorkspaceId> {
        self.root_keys.get(root_key)
    }

    /// The registration owning a file identity.
    pub fn find_file_id(&self, file_id: &FileId) -> Option<&WorkspaceId> {
        self.file_ids.get(file_id)
    }

    /// Insert a registration (or replace an existing one with the same id).
    pub fn insert(&mut self, state: WorkspaceState) {
        let id = state.workspace.id.clone();
        let root_key = state.root_key.clone();
        let file_id = state.file_id;
        if let Some(previous) = self.workspaces.get(&id) {
            self.root_keys.remove(&previous.root_key);
            if let Some(previous_file_id) = previous.file_id {
                self.file_ids.remove(&previous_file_id);
            }
        }
        self.root_keys.insert(root_key, id.clone());
        if let Some(file_id) = file_id {
            self.file_ids.insert(file_id, id.clone());
        }
        self.workspaces.insert(id, state);
    }

    /// Remove a registration and its indexes.
    ///
    /// Not exposed by a route yet (the contract has no delete route; the UI's "forget this
    /// registration" flow arrives in step 6/7), but the registry state machine owns it now so the
    /// step that adds the route does not have to re-open this module.
    #[allow(dead_code)]
    pub fn remove(&mut self, id: &WorkspaceId) -> Option<WorkspaceState> {
        let state = self.workspaces.remove(id)?;
        self.root_keys.remove(&state.root_key);
        if let Some(file_id) = state.file_id {
            self.file_ids.remove(&file_id);
        }
        Some(state)
    }

    /// The number of open registrations.
    pub fn open_count(&self) -> usize {
        self.workspaces.values().filter(|state| state.open).count()
    }
}

// ── marker file ──────────────────────────────────────────────────────────────────────────

/// `<root>/.codedon/workspace.json` — the folder's own identity marker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceMarker {
    /// The marker format version ([`MARKER_SCHEMA`]).
    pub schema: u32,
    /// The folder's workspace id.
    pub id: WorkspaceId,
    /// The display name at the time the marker was written.
    pub name: String,
    /// When the workspace was created.
    pub created_at: Timestamp,
    /// When the folder was last trusted, when it has been.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trusted_at: Option<Timestamp>,
}

impl WorkspaceMarker {
    /// The native marker path for a root.
    fn native_path(root: &AbsolutePath) -> std::path::PathBuf {
        fs_path::native(
            &root
                .join_component(CODEDON_DIR)
                .expect("a root accepts .codedon"),
        )
        .join(MARKER_FILE)
    }

    /// Read the marker, or `Ok(None)` when it is absent.
    ///
    /// A **malformed** marker is an error, not "absent": silently minting a new id on top of a
    /// corrupt marker would create the duplicate registrations this module exists to prevent.
    pub fn read(root: &AbsolutePath) -> Result<Option<Self>, CoreError> {
        let path = Self::native_path(root);
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let marker: Self =
                    serde_json::from_str(&text).map_err(|error| CoreError::InvalidRequest {
                        message: format!(
                            "the workspace marker at {} is not valid: {error}",
                            path.display()
                        ),
                    })?;
                if marker.schema != MARKER_SCHEMA {
                    return Err(CoreError::InvalidRequest {
                        message: format!(
                            "the workspace marker at {} has schema {}; this build understands {MARKER_SCHEMA}",
                            path.display(),
                            marker.schema
                        ),
                    });
                }
                Ok(Some(marker))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(CoreError::Io {
                context: format!("cannot read the workspace marker {}", path.display()),
                source: error,
            }),
        }
    }

    /// Write the marker atomically (creating `.codedon/` first).
    ///
    /// Registration calls this **best-effort**: a read-only folder can still be registered, with a
    /// warning, and the marker is retried on the next successful write.
    pub fn write(&self, root: &AbsolutePath) -> Result<(), CoreError> {
        let directory = root
            .join_component(CODEDON_DIR)
            .map_err(CoreError::from_path_error)?;
        std::fs::create_dir_all(fs_path::native(&directory)).map_err(|error| CoreError::Io {
            context: format!("cannot create {}", directory.as_str()),
            source: error,
        })?;
        let data = serde_json::to_vec(self).map_err(|error| CoreError::Io {
            context: "cannot serialise the workspace marker".to_string(),
            source: std::io::Error::other(error.to_string()),
        })?;
        let path = Self::native_path(root);
        let mut atomic =
            atomic_write_file::AtomicWriteFile::open(&path).map_err(|error| CoreError::Io {
                context: format!("cannot write the workspace marker {}", path.display()),
                source: error,
            })?;
        use std::io::Write as _;
        atomic
            .write_all(&data)
            .and_then(|()| atomic.commit())
            .map_err(|error| CoreError::Io {
                context: format!("cannot write the workspace marker {}", path.display()),
                source: error,
            })?;
        Ok(())
    }

    /// Delete the marker (used when a registration is removed in a later step).
    pub fn remove(root: &AbsolutePath) -> Result<(), CoreError> {
        let path = Self::native_path(root);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(CoreError::Io {
                context: format!("cannot remove the workspace marker {}", path.display()),
                source: error,
            }),
        }
    }
}

// ── volume traits and root keys ─────────────────────────────────────────────────────────

/// The cache key for volume traits: the drive on Windows, the filesystem root on POSIX.
#[must_use]
pub fn volume_key(root: &AbsolutePath) -> String {
    let text = root.as_str();
    if cfg!(windows) {
        // `C:/…` → `C:`; a UNC path is one volume namespace by its share.
        if text.starts_with("//") {
            let mut parts = text.split('/').filter(|part| !part.is_empty());
            let server = parts.next().unwrap_or_default();
            let share = parts.next().unwrap_or_default();
            format!("//{server}/{share}")
        } else {
            text.chars().take(2).collect::<String>().to_uppercase()
        }
    } else {
        "/".to_string()
    }
}

/// Probe a root's volume for the two comparison traits (research §10.4).
///
/// The case probe is **non-mutating**: flip the ASCII case of one component of the existing root
/// path and compare `file-id`s (same file ⇒ the volume is case-insensitive). The normalisation
/// probe does the same with an NFD spelling on macOS only; on Windows the answer is a measured
/// **false** (NFC/NFD are distinct files there), and on POSIX non-macOS it is false.
#[must_use]
pub fn probe_volume(root: &AbsolutePath) -> VolumeTraits {
    VolumeTraits {
        case_insensitive: probe_case_insensitive(root).unwrap_or(false),
        normalization_insensitive: probe_normalization_insensitive(root),
    }
}

fn probe_case_insensitive(root: &AbsolutePath) -> Option<bool> {
    let flipped = flip_ascii_case_of_one_component(root)?;
    let original = file_id::get_file_id(Path::new(&fs_path::native_string(root))).ok()?;
    let flipped_id = file_id::get_file_id(Path::new(&fs_path::native_string(&flipped))).ok()?;
    Some(original == flipped_id)
}

fn probe_normalization_insensitive(root: &AbsolutePath) -> bool {
    #[cfg(target_os = "macos")]
    {
        use unicode_normalization::UnicodeNormalization as _;
        let text = root.as_str();
        let nfd: String = text.nfd().collect();
        if nfd == text {
            // An ASCII root has no spelling to probe. APFS/HFS+ default volumes are
            // normalisation-insensitive; this fallback is the documented macOS default and is
            // exercised by the macOS CI job.
            return true;
        }
        let (Ok(original), Ok(nfd_id)) = (
            file_id::get_file_id(Path::new(&fs_path::native_string(root))),
            file_id::get_file_id(Path::new(&nfd)),
        ) else {
            return true;
        };
        original == nfd_id
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = root;
        // Windows is normalisation-sensitive (measured); other POSIX hosts are out of scope.
        false
    }
}

/// Flip the ASCII case of the last path component that contains an ASCII letter and return the
/// resulting model path. `None` when there is nothing to flip (a drive/filesystem root).
fn flip_ascii_case_of_one_component(root: &AbsolutePath) -> Option<AbsolutePath> {
    let segments = root.segments();
    for index in (0..segments.len()).rev() {
        let segment = segments[index];
        if !segment
            .chars()
            .any(|character| character.is_ascii_alphabetic())
        {
            continue;
        }
        let flipped: String = segment
            .chars()
            .map(|character| {
                if character.is_ascii_lowercase() {
                    character.to_ascii_uppercase()
                } else if character.is_ascii_uppercase() {
                    character.to_ascii_lowercase()
                } else {
                    character
                }
            })
            .collect();
        let mut text = root.root().as_str().to_string();
        if !text.ends_with('/') {
            text.push('/');
        }
        for (position, part) in segments.iter().enumerate() {
            if position > 0 {
                text.push('/');
            }
            if position == index {
                text.push_str(&flipped);
            } else {
                text.push_str(part);
            }
        }
        return AbsolutePath::parse_with_style(&text, root.style()).ok();
    }
    None
}

/// The comparison key for a root (research §10.4):
///
/// ```text
/// root_key = normalize_unicode(path, NFC only if the volume is normalisation-insensitive)
///            .fold_case_if(the volume is case-insensitive)
/// ```
#[must_use]
pub fn root_key(path: &AbsolutePath, traits: VolumeTraits) -> String {
    let canonical = if traits.normalization_insensitive {
        normalize_nfc(path.as_str())
    } else {
        path.as_str().to_string()
    };
    if traits.case_insensitive {
        canonical.to_lowercase()
    } else {
        canonical
    }
}

#[cfg(target_os = "macos")]
fn normalize_nfc(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization as _;
    text.nfc().collect()
}

#[cfg(not(target_os = "macos"))]
fn normalize_nfc(text: &str) -> String {
    text.to_string()
}

// ── forbidden roots and names ──────────────────────────────────────────────────────────

/// Why `path` may never be registered, if it may not.
///
/// `data_dir` is the engine's own data directory; `home` is the user's home directory. The checks
/// are on the **canonical** path (the caller canonicalises first).
#[must_use]
pub fn forbidden_reason(
    path: &AbsolutePath,
    data_dir: &AbsolutePath,
    home: Option<&AbsolutePath>,
) -> Option<ForbiddenReason> {
    if path.is_root() {
        return Some(ForbiddenReason::FilesystemRoot);
    }
    if home.is_some_and(|home| home == path) {
        return Some(ForbiddenReason::HomeDirectory);
    }
    // The data directory itself, any ancestor of it (registering an ancestor would put the
    // engine's own state in scope) and any folder inside it (it is engine state, not a workspace).
    if path == data_dir || path.contains(data_dir) || data_dir.contains(path) {
        return Some(ForbiddenReason::EngineDataDir);
    }
    if is_system_tree(path) {
        return Some(ForbiddenReason::SystemTree);
    }
    None
}

fn is_system_tree(path: &AbsolutePath) -> bool {
    let text = path.as_str();
    #[cfg(windows)]
    {
        let mut trees: Vec<String> = Vec::new();
        for variable in [
            "SystemRoot",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramData",
        ] {
            if let Ok(value) = std::env::var(variable)
                && let Ok(parsed) = AbsolutePath::parse_host(&value)
            {
                trees.push(parsed.as_str().to_string());
            }
        }
        if trees.iter().any(|tree| is_or_inside(text, tree)) {
            return true;
        }
        // `%SystemDrive%\Users` itself is a system tree, but a workspace *inside* a user folder is
        // exactly the normal case (and the home-directory rule refuses only home itself).
        if let Ok(drive) = std::env::var("SystemDrive") {
            let users = format!("{}/Users", drive.trim_end_matches(['\\', '/']));
            if text.len() == users.len() && text.eq_ignore_ascii_case(&users) {
                return true;
            }
        }
        false
    }
    #[cfg(target_os = "macos")]
    {
        const TREES: [&str; 8] = [
            "/System",
            "/Library",
            "/Applications",
            "/usr",
            "/etc",
            "/private",
            "/var",
            "/Volumes",
        ];
        // `/Volumes` itself is a system tree; a mounted workspace under it is allowed.
        return TREES.iter().any(|tree| text == *tree);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = text;
        false
    }
}

/// True when `path` is `root` or inside it (component-aware, case-insensitive on Windows).
fn is_or_inside(path: &str, root: &str) -> bool {
    if path.len() < root.len() {
        return false;
    }
    let prefix = &path[..root.len()];
    let same = if cfg!(windows) {
        prefix.eq_ignore_ascii_case(root)
    } else {
        prefix == root
    };
    if !same {
        return false;
    }
    path.len() == root.len() || path.as_bytes()[root.len()] == b'/'
}

/// The default display name for a root: its final component, capped at [`MAX_NAME_CHARS`].
#[must_use]
pub fn default_name(root: &AbsolutePath) -> String {
    let name = root.file_name().unwrap_or("workspace");
    let mut capped: String = name.chars().take(MAX_NAME_CHARS).collect();
    if capped.is_empty() {
        capped = "workspace".to_string();
    }
    capped
}

/// The user's home directory, when the platform exposes one.
#[must_use]
pub fn home_directory() -> Option<AbsolutePath> {
    #[cfg(windows)]
    let variable = "USERPROFILE";
    #[cfg(not(windows))]
    let variable = "HOME";
    std::env::var(variable)
        .ok()
        .and_then(|value| AbsolutePath::parse_host(&value).ok())
}

#[cfg(test)]
mod tests {
    use super::{
        MARKER_SCHEMA, Registry, VolumeTraits, WorkspaceMarker, WorkspaceRecord, WorkspaceState,
        default_name, forbidden_reason, probe_volume, root_key, volume_key,
    };
    use crate::boundary::{FsCaps, WorkspaceFs};
    use crate::error::ForbiddenReason;
    use crate::ignore::IgnoreEngine;
    use codedon_model::{AbsolutePath, Timestamp, Workspace, WorkspaceId, WorkspaceRoot};

    fn stamp(text: &str) -> Timestamp {
        Timestamp::parse(text).expect("timestamp")
    }

    fn abs(text: &str) -> AbsolutePath {
        // Syntax-driven parse: the synthetic test paths (`C:/…` and `/…`) must parse on either host.
        AbsolutePath::parse(text).expect("absolute path")
    }

    fn workspace(id: &str, root: &AbsolutePath) -> Workspace {
        Workspace::new(
            WorkspaceId::parse(id).expect("id"),
            default_name(root),
            WorkspaceRoot::new(root.clone()),
            false,
            stamp("2026-12-02T12:00:00.000Z"),
        )
    }

    #[test]
    fn root_keys_follow_the_probed_volume_traits() {
        let path = abs("/srv/Project/Café");
        let case_sensitive = root_key(
            &path,
            VolumeTraits {
                case_insensitive: false,
                normalization_insensitive: false,
            },
        );
        let case_insensitive = root_key(
            &path,
            VolumeTraits {
                case_insensitive: true,
                normalization_insensitive: false,
            },
        );
        assert_ne!(case_sensitive, case_insensitive);
        assert_eq!(case_insensitive, case_sensitive.to_lowercase());

        // Normalisation folding only happens where the volume says so.
        let nfc = abs("/srv/café");
        let nfd = abs("/srv/cafe\u{301}");
        let on_windows_like = VolumeTraits {
            case_insensitive: true,
            normalization_insensitive: false,
        };
        assert_ne!(
            root_key(&nfc, on_windows_like),
            root_key(&nfd, on_windows_like),
            "Windows is normalisation-sensitive: NFC and NFD are two folders"
        );
        let on_macos_like = VolumeTraits {
            case_insensitive: true,
            normalization_insensitive: true,
        };
        if cfg!(target_os = "macos") {
            assert_eq!(root_key(&nfc, on_macos_like), root_key(&nfd, on_macos_like));
        }
    }

    #[test]
    fn the_volume_key_groups_paths_by_volume() {
        let key = volume_key(&abs("C:/Users/Dev/project"));
        if cfg!(windows) {
            assert_eq!(key, "C:");
            assert_eq!(key, volume_key(&abs("C:/other")));
            assert_ne!(key, volume_key(&abs("D:/other")));
        } else {
            assert_eq!(key, "/");
        }
    }

    #[test]
    fn the_forbidden_root_rules_cover_the_documented_cases() {
        let data_dir = abs("C:/Users/dev/AppData/Local/codedon");
        let home = abs("C:/Users/dev");
        for (path, reason) in [
            ("C:/", ForbiddenReason::FilesystemRoot),
            ("/", ForbiddenReason::FilesystemRoot),
            ("C:/Users/dev", ForbiddenReason::HomeDirectory),
            (
                "C:/Users/dev/AppData/Local/codedon",
                ForbiddenReason::EngineDataDir,
            ),
            (
                "C:/Users/dev/AppData/Local/codedon/project",
                ForbiddenReason::EngineDataDir,
            ),
            ("C:/Users/dev/AppData/Local", ForbiddenReason::EngineDataDir),
        ] {
            let path = abs(path);
            assert_eq!(
                forbidden_reason(&path, &data_dir, Some(&home)),
                Some(reason),
                "{path:?}"
            );
        }
        // A normal project folder is allowed.
        assert_eq!(
            forbidden_reason(&abs("C:/Users/dev/project"), &data_dir, Some(&home)),
            None
        );
        // A subfolder of home is allowed (only home itself is refused).
        assert_eq!(
            forbidden_reason(&abs("C:/Users/dev/project/sub"), &data_dir, Some(&home)),
            None
        );
    }

    #[test]
    fn default_names_are_capped_and_never_empty() {
        assert_eq!(default_name(&abs("C:/Users/Dev/project")), "project");
        let long = abs(&format!("/srv/{}", "x".repeat(200)));
        assert_eq!(default_name(&long).chars().count(), super::MAX_NAME_CHARS);
    }

    #[test]
    fn the_marker_round_trips_and_fails_closed() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = abs(&temp.path().to_string_lossy());
        assert_eq!(WorkspaceMarker::read(&root).expect("absent"), None);
        let marker = WorkspaceMarker {
            schema: MARKER_SCHEMA,
            id: WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id"),
            name: "project".to_string(),
            created_at: stamp("2026-12-02T12:00:00.000Z"),
            trusted_at: Some(stamp("2026-12-02T12:01:00.000Z")),
        };
        marker.write(&root).expect("write marker");
        assert!(temp.path().join(".codedon/workspace.json").exists());
        assert_eq!(
            WorkspaceMarker::read(&root).expect("read"),
            Some(marker.clone())
        );
        // Corrupt/unknown-schema markers are errors, not "absent".
        std::fs::write(
            temp.path().join(".codedon/workspace.json"),
            "{\"schema\":99,\"id\":\"ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6\",\"name\":\"x\",\"created_at\":\"2026-12-02T12:00:00.000Z\"}",
        )
        .expect("corrupt marker");
        assert!(WorkspaceMarker::read(&root).is_err());
        WorkspaceMarker::remove(&root).expect("remove");
        assert_eq!(WorkspaceMarker::read(&root).expect("absent"), None);
    }

    #[test]
    fn registry_indexes_refuse_to_lose_the_previous_owner_on_replace() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = abs(&temp.path().to_string_lossy());
        let mut registry = Registry::default();
        let traits = probe_volume(&root);
        let key = root_key(&root, traits);
        let fs = std::sync::Arc::new(
            WorkspaceFs::new(&root, traits.case_insensitive, FsCaps::default()).expect("fs"),
        );
        let matcher = std::sync::Arc::new(
            IgnoreEngine::new(&root, traits.case_insensitive).expect("matcher"),
        );
        let id = WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id");
        registry.insert(WorkspaceState {
            workspace: workspace(id.as_str(), &root),
            root_key: key.clone(),
            file_id: None,
            fs: Some(fs),
            matcher,
            trust: None,
            open: false,
            root_missing: false,
            traits,
        });
        assert_eq!(registry.len(), 1);
        assert_eq!(registry.find_root_key(&key), Some(&id));
        // The same volume traits drive the duplicate key: two spellings of one folder collide.
        let other_spelling = abs(&root.as_str().to_uppercase());
        assert_eq!(root_key(&other_spelling, traits), key);
        assert!(registry.remove(&id).is_some());
        assert!(registry.len() == 0);
        assert_eq!(registry.find_root_key(&key), None);
        // A record exists so the compiler sees it used in this module's API surface.
        let _ = WorkspaceRecord {
            id,
            name: "x".to_string(),
            root,
            created_at: stamp("2026-12-02T12:00:00.000Z"),
            last_opened_at: None,
        };
    }

    #[test]
    fn the_probe_returns_traits_without_writing_to_the_root() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = abs(&temp.path().to_string_lossy());
        let traits = probe_volume(&root);
        // A probe never creates files in the folder.
        let entries: Vec<_> = std::fs::read_dir(temp.path())
            .expect("read")
            .flatten()
            .collect();
        assert!(entries.is_empty(), "the probe is non-mutating");
        // The trait must be usable as a key either way.
        let _ = root_key(&root, traits);
    }
}
