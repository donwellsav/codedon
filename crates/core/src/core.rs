//! The `Core` facade: the one object the engine holds.
//!
//! It ties together the registry, the confined filesystem boundary, the watcher supervisor and the
//! event bus, and it owns the **rules** the routes delegate to. It is deliberately synchronous
//! (filesystem syscalls and registry locking are blocking work); the engine calls the filesystem
//! methods from `spawn_blocking` and awaits storage persistence itself.
//!
//! ## The persistence seam
//!
//! Mutating methods return a [`RegistryMutation`]: the visible [`Workspace`] plus the
//! [`RegistryCommand`]s the engine must persist. Core never names a `codedon-storage` type, so the
//! DAG gate's `codedon-core → codedon-model` rule stays intact (research §10.3, architecture E27).
//! The engine maps `UpsertWorkspace`/`SetWorkspaceTrust` to the step-4 `Write` variants, queues
//! coalesced state writes, and executes the trust grant as Tier-0 plus an audit row.
//!
//! ## Startup
//!
//! The engine calls [`Core::load`] with the persisted rows **after** the storage writer is up and
//! **before** the router binds. Registered workspaces are not auto-opened: the engine must not spend
//! seconds walking folders the user did not ask for, and open state is deliberately not persisted
//! (research §10.7).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use codedon_model::{
    AbsolutePath, EventType, FileDigest, FileEntry, FileKind, RootRelativePath, Timestamp,
    Workspace, WorkspaceId, WorkspaceRoot,
};

use crate::boundary::{FsCaps, ListResult, ReadResult, RenameResult, WorkspaceFs, WriteResult};
use crate::error::{CoreError, LimitKind};
use crate::event::{EventBus, EventFilter, ReplayOutcome, RingStats};
use crate::fs_path;
use crate::ignore::IgnoreEngine;
use crate::registry::{
    MARKER_SCHEMA, Registry, RegistryMutation, VolumeTraits, WorkspaceMarker, WorkspaceRecord,
    WorkspaceState, WorkspaceTrustRecord, WorkspaceView, default_name, forbidden_reason,
    home_directory, probe_volume, root_key, volume_key,
};
use crate::secret::SecretPolicy;
use crate::watch::{WatcherStats, WatcherSupervisor};

/// The registry limits. Defaults are the researched product limits (research §10.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoreLimits {
    /// Maximum registered workspaces (64).
    pub max_workspaces: usize,
    /// Maximum concurrently open workspaces with a live watcher (8).
    pub max_open_workspaces: usize,
}

impl Default for CoreLimits {
    fn default() -> Self {
        Self {
            max_workspaces: 64,
            max_open_workspaces: 8,
        }
    }
}

/// Everything `Core::start` needs. The engine builds this from its resolved data directory and the
/// run's start timestamp.
#[derive(Debug, Clone)]
pub struct CoreConfig {
    /// The engine's own data directory (never a workspace root or ancestor).
    pub data_dir: AbsolutePath,
    /// The user's home directory, when known (home itself is not a workspace root).
    pub home: Option<AbsolutePath>,
    /// Registry limits.
    pub limits: CoreLimits,
    /// Filesystem caps.
    pub caps: FsCaps,
    /// This engine run's start timestamp (the `engine_restarted` cursor boundary).
    pub started_at: Timestamp,
}

impl CoreConfig {
    /// Build the production configuration for a data directory and run start.
    #[must_use]
    pub fn new(data_dir: AbsolutePath, started_at: Timestamp) -> Self {
        Self {
            data_dir,
            home: home_directory(),
            limits: CoreLimits::default(),
            caps: FsCaps::default(),
            started_at,
        }
    }
}

/// The observability surface the engine's `/v1/health` and `codedond doctor` report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreStats {
    /// Registered workspaces.
    pub registered_workspaces: usize,
    /// Open workspaces (live watchers).
    pub open_workspaces: usize,
    /// The event ring/subscriber counters.
    pub ring: RingStats,
    /// The watcher counters.
    pub watcher: WatcherStats,
}

/// The engine's domain layer. One per engine run, shared as `Arc<Core>`.
pub struct Core {
    config: CoreConfig,
    registry: Mutex<Registry>,
    bus: Arc<EventBus>,
    watcher: Arc<WatcherSupervisor>,
    volumes: Mutex<HashMap<String, VolumeTraits>>,
}

impl std::fmt::Debug for Core {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Core")
            .field("data_dir", &self.config.data_dir)
            .field("started_at", &self.config.started_at)
            .finish_non_exhaustive()
    }
}

impl Core {
    /// Start the bus and the watcher supervisor and return the engine's core.
    ///
    /// Must be called inside a tokio runtime (the watcher pump is a tokio task).
    pub fn start(config: CoreConfig) -> Result<Arc<Self>, CoreError> {
        let bus = EventBus::new(config.started_at);
        let watcher = WatcherSupervisor::start(Arc::clone(&bus))?;
        Ok(Arc::new(Self {
            config,
            registry: Mutex::new(Registry::default()),
            bus,
            watcher,
            volumes: Mutex::new(HashMap::new()),
        }))
    }

    /// The event bus (the engine renders SSE and live fan-out from it).
    #[must_use]
    pub fn bus(&self) -> &Arc<EventBus> {
        &self.bus
    }

    /// The resolved data directory (the engine's forbidden-root rule).
    #[must_use]
    pub fn data_dir(&self) -> &AbsolutePath {
        &self.config.data_dir
    }

    /// The run's start timestamp.
    #[must_use]
    pub fn started_at(&self) -> Timestamp {
        self.config.started_at
    }

    /// The registry limits this engine was configured with (the `/v1/engine` limits view reads
    /// them, so a configured core cannot disagree with the routes it serves).
    #[must_use]
    pub fn limits(&self) -> CoreLimits {
        self.config.limits
    }

    /// The filesystem caps this engine was configured with.
    #[must_use]
    pub fn caps(&self) -> FsCaps {
        self.config.caps
    }

    // ── startup load ─────────────────────────────────────────────────────────────────────

    /// Load persisted registrations and trust rows at startup.
    ///
    /// Rows are canonical paths from the database (the engine reads them); a root that no longer
    /// exists is remembered with `root_missing` instead of being dropped, so the UI can show an
    /// honest "folder missing" state. A duplicate root already in the database is refused and
    /// reported (the caller logs/`doctor`s it) rather than silently merged.
    ///
    /// Returns human-readable issues for `doctor`/logs.
    pub fn load(
        &self,
        records: Vec<WorkspaceRecord>,
        trusts: Vec<WorkspaceTrustRecord>,
    ) -> Vec<String> {
        let mut issues = Vec::new();
        let trust_by_id: HashMap<WorkspaceId, WorkspaceTrustRecord> = trusts
            .into_iter()
            .map(|trust| (trust.workspace_id.clone(), trust))
            .collect();
        let mut registry = match self.registry.lock() {
            Ok(registry) => registry,
            Err(_) => return vec!["the workspace registry lock is poisoned".to_string()],
        };
        for record in records {
            let traits = self.volume_traits(&record.root);
            let key = root_key(&record.root, traits);
            if let Some(existing) = registry.find_root_key(&key) {
                issues.push(format!(
                    "registry_duplicate_root: {} is also registered as {} ({})",
                    record.id,
                    existing,
                    record.root.as_str()
                ));
                continue;
            }
            let fs = match WorkspaceFs::new(&record.root, traits.case_insensitive, self.config.caps)
            {
                Ok(fs) => Some(Arc::new(fs)),
                Err(_) => None,
            };
            let root_missing = fs.is_none();
            let matcher = match IgnoreEngine::new(&record.root, traits.case_insensitive) {
                Ok(matcher) => Arc::new(matcher),
                Err(_) => continue,
            };
            let file_id = file_id_of(&record.root);
            let trust = trust_by_id.get(&record.id).map(|trust| trust.trusted_at);
            let workspace = Workspace::new(
                record.id.clone(),
                record.name.clone(),
                WorkspaceRoot::new(record.root.clone()),
                trust.is_some(),
                record.created_at,
            )
            .opened_at_opt(record.last_opened_at);
            registry.insert(WorkspaceState {
                workspace,
                root_key: key,
                file_id,
                fs,
                matcher,
                trust,
                open: false,
                root_missing,
                traits,
            });
        }
        issues
    }

    // ── registry reads ───────────────────────────────────────────────────────────────────

    /// Every registration, most recently opened first.
    pub fn list_workspaces(&self) -> Result<Vec<Workspace>, CoreError> {
        let registry = self.registry.lock().map_err(|_| poisoned())?;
        Ok(registry
            .list()
            .into_iter()
            .map(|view| view.workspace)
            .collect())
    }

    /// `doctor`'s fuller registry view (open state, root presence, volume traits).
    pub fn workspace_views(&self) -> Result<Vec<WorkspaceView>, CoreError> {
        let registry = self.registry.lock().map_err(|_| poisoned())?;
        Ok(registry.list())
    }

    /// One registration.
    pub fn workspace(&self, id: &WorkspaceId) -> Result<Workspace, CoreError> {
        let registry = self.registry.lock().map_err(|_| poisoned())?;
        registry
            .get(id)
            .map(|state| state.workspace.clone())
            .ok_or_else(|| CoreError::UnknownWorkspace {
                workspace: id.as_str().to_string(),
            })
    }

    /// The confined filesystem boundary for one open workspace.
    ///
    /// Sharing the registered [`boundary::WorkspaceFs`] (not a new one) is what makes the LSP edit
    /// plan's apply path use the same per-workspace write lock as a document save: a save and a
    /// rename cannot interleave (research §4.6).
    pub fn workspace_boundary(
        &self,
        id: &WorkspaceId,
    ) -> Result<std::sync::Arc<WorkspaceFs>, CoreError> {
        let registry = self.registry.lock().map_err(|_| poisoned())?;
        let state = registry
            .get(id)
            .ok_or_else(|| CoreError::UnknownWorkspace {
                workspace: id.as_str().to_string(),
            })?;
        state.fs().map(std::sync::Arc::clone)
    }

    // ── registry mutations ───────────────────────────────────────────────────────────────

    /// Register a folder.
    ///
    /// Canonicalises the requested path (the display/storage form is the on-disk case, never the
    /// client's string), refuses forbidden roots, duplicates (canonical/root-key/file-id), the
    /// registration limit, adopts or mints the marker id, writes the marker best-effort, and
    /// publishes `workspace.created`.
    pub fn create_workspace(
        &self,
        requested: &AbsolutePath,
        name: Option<&str>,
        trust: bool,
    ) -> Result<RegistryMutation, CoreError> {
        let canonical = canonicalize_root(requested)?;
        if let Some(reason) =
            forbidden_reason(&canonical, &self.config.data_dir, self.config.home.as_ref())
        {
            return Err(CoreError::RootForbidden {
                path: canonical.as_str().to_string(),
                reason,
            });
        }
        let traits = self.volume_traits(&canonical);
        let key = root_key(&canonical, traits);
        let file_id = file_id_of(&canonical);
        let marker = WorkspaceMarker::read(&canonical)?;
        let fs = Arc::new(WorkspaceFs::new(
            &canonical,
            traits.case_insensitive,
            self.config.caps,
        )?);
        let matcher = Arc::new(IgnoreEngine::new(&canonical, traits.case_insensitive)?);
        let now = now_timestamp()?;

        let (id, created_at, workspace) = {
            let mut registry = self.registry.lock().map_err(|_| poisoned())?;
            if let Some(existing) = registry.find_root_key(&key) {
                return Err(duplicate(existing, &canonical));
            }
            if let Some(file_id) = file_id
                && let Some(existing) = registry.find_file_id(&file_id)
            {
                return Err(duplicate(existing, &canonical));
            }
            if registry.len() >= self.config.limits.max_workspaces {
                return Err(CoreError::Limit {
                    limit: LimitKind::RegisteredWorkspaces,
                    current: registry.len(),
                    max: self.config.limits.max_workspaces,
                });
            }
            let (id, created_at) = match &marker {
                Some(marker) => {
                    if let Some(existing) = registry.get(&marker.id) {
                        return Err(CoreError::DuplicateRoot {
                            existing: existing.workspace.id.as_str().to_string(),
                            requested: canonical.as_str().to_string(),
                        });
                    }
                    (marker.id.clone(), marker.created_at)
                }
                None => (WorkspaceId::mint(), now),
            };
            let name = name
                .map(str::to_string)
                .or_else(|| marker.as_ref().map(|marker| marker.name.clone()))
                .unwrap_or_else(|| default_name(&canonical));
            let name = truncate_name(&name);
            let workspace = Workspace::new(
                id.clone(),
                name,
                WorkspaceRoot::new(canonical.clone()),
                trust,
                created_at,
            );
            let trust = trust.then_some(now);
            registry.insert(WorkspaceState {
                workspace: workspace.clone(),
                root_key: key,
                file_id,
                fs: Some(Arc::clone(&fs)),
                matcher: Arc::clone(&matcher),
                trust,
                open: false,
                root_missing: false,
                traits,
            });
            (id, created_at, workspace)
        };
        let _ = (fs, matcher);
        // The marker is the folder's own identity: best-effort, because a read-only folder can
        // still be registered (the retry happens on the next successful write).
        let marker = WorkspaceMarker {
            schema: MARKER_SCHEMA,
            id: id.clone(),
            name: workspace.name.clone(),
            created_at,
            trusted_at: if trust { Some(now) } else { None },
        };
        if let Err(error) = marker.write(&canonical) {
            tracing::warn!(
                code = error.code(),
                error = %error,
                root = %canonical,
                "core.workspace_marker_write_failed"
            );
        }
        let mut commands = persist_upsert(&workspace);
        if trust {
            commands.push(crate::registry::RegistryCommand::SetWorkspaceTrust(
                WorkspaceTrustRecord {
                    workspace_id: workspace.id.clone(),
                    trusted_at: now,
                    note: None,
                },
            ));
        }
        self.bus.publish_workspace_event(
            &workspace.id,
            &workspace.name,
            EventType::WorkspaceCreated,
        )?;
        Ok(RegistryMutation {
            workspace,
            commands,
        })
    }

    /// Open a workspace: register its watcher, mark `last_opened_at`, publish `workspace.opened`.
    pub fn open_workspace(&self, id: &WorkspaceId) -> Result<RegistryMutation, CoreError> {
        let now = now_timestamp()?;
        let (workspace, root, matcher, case_insensitive, was_open) = {
            let mut registry = self.registry.lock().map_err(|_| poisoned())?;
            let open_count = registry.open_count();
            let state = registry
                .get_mut(id)
                .ok_or_else(|| CoreError::UnknownWorkspace {
                    workspace: id.as_str().to_string(),
                })?;
            if state.open {
                let workspace = state.workspace.clone().opened_at(now);
                state.workspace = workspace.clone();
                (
                    workspace,
                    state.workspace.root.path().clone(),
                    Arc::clone(&state.matcher),
                    state.traits.case_insensitive,
                    true,
                )
            } else {
                if open_count >= self.config.limits.max_open_workspaces {
                    return Err(CoreError::Limit {
                        limit: LimitKind::OpenWorkspaces,
                        current: open_count,
                        max: self.config.limits.max_open_workspaces,
                    });
                }
                state.open = true;
                state.workspace = state.workspace.clone().opened_at(now);
                if state.root_missing {
                    // A folder that was missing at load may have come back.
                    if let Ok(fs) = WorkspaceFs::new(
                        state.workspace.root.path(),
                        state.traits.case_insensitive,
                        self.config.caps,
                    ) {
                        state.fs = Some(Arc::new(fs));
                        state.root_missing = false;
                    }
                }
                (
                    state.workspace.clone(),
                    state.workspace.root.path().clone(),
                    Arc::clone(&state.matcher),
                    state.traits.case_insensitive,
                    false,
                )
            }
        };
        if !was_open {
            if let Err(error) =
                self.watcher
                    .watch_root(id.clone(), &root, Arc::clone(&matcher), case_insensitive)
            {
                tracing::warn!(
                    code = error.code(),
                    error = %error,
                    workspace = %id,
                    "core.watcher_start_failed"
                );
                self.watcher.mark_failed(
                    id.clone(),
                    &root,
                    Arc::clone(&matcher),
                    case_insensitive,
                    error.to_string(),
                );
            }
            self.bus.publish_workspace_event(
                &workspace.id,
                &workspace.name,
                EventType::WorkspaceOpened,
            )?;
        }
        let commands = persist_upsert(&workspace);
        Ok(RegistryMutation {
            workspace,
            commands,
        })
    }

    /// Close a workspace: stop its watcher, forget the open state, publish `workspace.closed`.
    pub fn close_workspace(&self, id: &WorkspaceId) -> Result<Workspace, CoreError> {
        let workspace = {
            let mut registry = self.registry.lock().map_err(|_| poisoned())?;
            let state = registry
                .get_mut(id)
                .ok_or_else(|| CoreError::UnknownWorkspace {
                    workspace: id.as_str().to_string(),
                })?;
            if !state.open {
                // Closing a closed workspace is idempotent, not an error.
                return Ok(state.workspace.clone());
            }
            state.open = false;
            state.workspace.clone()
        };
        if let Err(error) = self.watcher.unwatch_root(id) {
            tracing::warn!(code = error.code(), error = %error, workspace = %id, "core.unwatch_failed");
        }
        self.bus.publish_workspace_event(
            &workspace.id,
            &workspace.name,
            EventType::WorkspaceClosed,
        )?;
        Ok(workspace)
    }

    /// Grant trust after registration (the revision-3 trust route).
    ///
    /// Trust is audited by the engine (the `SetWorkspaceTrust` command is Tier-0); it is recorded in
    /// the marker best-effort and is never inferred from a path.
    pub fn grant_trust(&self, id: &WorkspaceId) -> Result<RegistryMutation, CoreError> {
        let now = now_timestamp()?;
        let workspace = {
            let mut registry = self.registry.lock().map_err(|_| poisoned())?;
            let state = registry
                .get_mut(id)
                .ok_or_else(|| CoreError::UnknownWorkspace {
                    workspace: id.as_str().to_string(),
                })?;
            state.trust = Some(now);
            let mut updated = state.workspace.clone();
            updated.trusted = true;
            state.workspace = updated;
            let workspace = state.workspace.clone();
            let _ = WorkspaceMarker {
                schema: MARKER_SCHEMA,
                id: workspace.id.clone(),
                name: workspace.name.clone(),
                created_at: workspace.created_at,
                trusted_at: Some(now),
            }
            .write(workspace.root.path());
            workspace
        };
        let commands = vec![crate::registry::RegistryCommand::SetWorkspaceTrust(
            WorkspaceTrustRecord {
                workspace_id: workspace.id.clone(),
                trusted_at: now,
                note: None,
            },
        )];
        Ok(RegistryMutation {
            workspace,
            commands,
        })
    }

    // ── filesystem surface ──────────────────────────────────────────────────────────────

    fn workspace_fs(
        &self,
        id: &WorkspaceId,
    ) -> Result<(Arc<WorkspaceFs>, Arc<IgnoreEngine>), CoreError> {
        let registry = self.registry.lock().map_err(|_| poisoned())?;
        let state = registry
            .get(id)
            .ok_or_else(|| CoreError::UnknownWorkspace {
                workspace: id.as_str().to_string(),
            })?;
        let fs = Arc::clone(state.fs()?);
        Ok((fs, Arc::clone(&state.matcher)))
    }

    /// Metadata for one entry (the leaf is never followed).
    pub fn stat(&self, id: &WorkspaceId, path: &RootRelativePath) -> Result<FileEntry, CoreError> {
        let (fs, _) = self.workspace_fs(id)?;
        fs.metadata(path)
    }

    /// One directory level.
    pub fn list(
        &self,
        id: &WorkspaceId,
        path: &RootRelativePath,
        max_entries: Option<u32>,
    ) -> Result<ListResult, CoreError> {
        let (fs, matcher) = self.workspace_fs(id)?;
        fs.list(path, max_entries, &matcher)
    }

    /// Read a UTF-8 text file with the user-facing secret policy (flag, never block).
    pub fn read(
        &self,
        id: &WorkspaceId,
        path: &RootRelativePath,
        max_bytes: Option<u32>,
    ) -> Result<ReadResult, CoreError> {
        self.read_with_policy(id, path, max_bytes, SecretPolicy::Warn)
    }

    /// Read with an explicit secret policy (the agent fs gate uses [`SecretPolicy::Refuse`]).
    pub fn read_with_policy(
        &self,
        id: &WorkspaceId,
        path: &RootRelativePath,
        max_bytes: Option<u32>,
        policy: SecretPolicy,
    ) -> Result<ReadResult, CoreError> {
        let (fs, _) = self.workspace_fs(id)?;
        // A workspace without a live watcher is still readable: reads do not need trust.
        fs.read(path, max_bytes, policy)
    }

    /// Atomically create or replace a file (trust required; events published after the write).
    pub fn write(
        &self,
        id: &WorkspaceId,
        path: &RootRelativePath,
        content: &str,
        base_digest: Option<&FileDigest>,
        create: bool,
    ) -> Result<WriteResult, CoreError> {
        self.write_with_policy(id, path, content, base_digest, create, SecretPolicy::Warn)
    }

    /// Write with an explicit secret policy (the agent fs gate uses [`SecretPolicy::Refuse`]).
    pub fn write_with_policy(
        &self,
        id: &WorkspaceId,
        path: &RootRelativePath,
        content: &str,
        base_digest: Option<&FileDigest>,
        create: bool,
        policy: SecretPolicy,
    ) -> Result<WriteResult, CoreError> {
        let (fs, _) = self.workspace_fs(id)?;
        self.require_trust(id)?;
        let result = fs.write(path, content.as_bytes(), base_digest, create, policy)?;
        let event_type = if result.created {
            EventType::FileCreated
        } else {
            EventType::FileChanged
        };
        let digest = result.entry.meta.digest.clone();
        let kind = result.entry.kind;
        self.bus
            .publish_file_event(id.clone(), path.clone(), kind, event_type, digest, None)?;
        Ok(result)
    }

    /// Read a file completely for the editor (the document layer owns encoding; the bytes are raw).
    ///
    /// The step-7 document routes pass the large-file tier cap; a larger file is refused before any
    /// read, never truncated.
    pub fn read_document(
        &self,
        id: &WorkspaceId,
        path: &RootRelativePath,
        max_bytes: u64,
    ) -> Result<crate::boundary::DocumentBytes, CoreError> {
        let (fs, _) = self.workspace_fs(id)?;
        fs.read_document(path, max_bytes, SecretPolicy::Warn)
    }

    /// Read one bounded, line-aligned window (the T3 streamed viewer).
    pub fn read_window(
        &self,
        id: &WorkspaceId,
        path: &RootRelativePath,
        start_byte: u64,
        max_bytes: u64,
    ) -> Result<crate::boundary::WindowRead, CoreError> {
        let (fs, _) = self.workspace_fs(id)?;
        fs.read_window(path, start_byte, max_bytes, SecretPolicy::Warn)
    }

    /// The identity of a file's bytes (size, mtime, SHA-256) without decoding it — the
    /// save/conflict stamp. `Ok(None)` means the file is gone (a save state, not an error).
    pub fn file_stamp(
        &self,
        id: &WorkspaceId,
        path: &RootRelativePath,
    ) -> Result<Option<crate::boundary::FileStamp>, CoreError> {
        let (fs, _) = self.workspace_fs(id)?;
        fs.file_stamp(path)
    }
    /// Atomically write a document's encoded bytes with the large-file cap (trust required; the
    /// same event and lock path as [`Core::write_with_policy`]).
    pub fn write_document(
        &self,
        id: &WorkspaceId,
        path: &RootRelativePath,
        bytes: &[u8],
        base_digest: Option<&FileDigest>,
        create: bool,
        max_bytes: u64,
    ) -> Result<WriteResult, CoreError> {
        let (fs, _) = self.workspace_fs(id)?;
        self.require_trust(id)?;
        let result = fs.write_capped(
            path,
            bytes,
            base_digest,
            create,
            SecretPolicy::Warn,
            max_bytes,
        )?;
        let event_type = if result.created {
            EventType::FileCreated
        } else {
            EventType::FileChanged
        };
        let digest = result.entry.meta.digest.clone();
        let kind = result.entry.kind;
        self.bus
            .publish_file_event(id.clone(), path.clone(), kind, event_type, digest, None)?;
        Ok(result)
    }

    /// Rename/move inside the workspace (trust required; publishes `file.renamed`).
    pub fn rename(
        &self,
        id: &WorkspaceId,
        from: &RootRelativePath,
        to: &RootRelativePath,
        overwrite: bool,
    ) -> Result<RenameResult, CoreError> {
        let (fs, _) = self.workspace_fs(id)?;
        self.require_trust(id)?;
        let result = fs.rename(from, to, overwrite, SecretPolicy::Warn)?;
        self.bus.publish_file_event(
            id.clone(),
            to.clone(),
            result.entry.kind,
            EventType::FileRenamed,
            None,
            Some(from.clone()),
        )?;
        Ok(result)
    }

    /// Create a directory inside the workspace (phase B8.3; trust required; publishes
    /// `file.created` for the new entry).
    pub fn mkdir(
        &self,
        id: &WorkspaceId,
        path: &RootRelativePath,
        parents: bool,
    ) -> Result<FileEntry, CoreError> {
        let (fs, _) = self.workspace_fs(id)?;
        self.require_trust(id)?;
        let entry = fs.mkdir(path, parents)?;
        self.bus.publish_file_event(
            id.clone(),
            path.clone(),
            FileKind::Directory,
            EventType::FileCreated,
            entry.meta.digest.clone(),
            None,
        )?;
        Ok(entry)
    }

    /// Delete a file or directory inside the workspace (phase B8.3; trust required; publishes
    /// `file.deleted`).
    pub fn remove(
        &self,
        id: &WorkspaceId,
        path: &RootRelativePath,
        recursive: bool,
    ) -> Result<FileKind, CoreError> {
        let (fs, _) = self.workspace_fs(id)?;
        self.require_trust(id)?;
        let kind = fs.remove(path, recursive)?;
        self.bus.publish_file_event(
            id.clone(),
            path.clone(),
            kind,
            EventType::FileDeleted,
            None,
            None,
        )?;
        Ok(kind)
    }

    fn require_trust(&self, id: &WorkspaceId) -> Result<(), CoreError> {
        let registry = self.registry.lock().map_err(|_| poisoned())?;
        let state = registry
            .get(id)
            .ok_or_else(|| CoreError::UnknownWorkspace {
                workspace: id.as_str().to_string(),
            })?;
        if state.trust.is_none() {
            return Err(CoreError::WorkspaceNotTrusted {
                workspace: id.as_str().to_string(),
            });
        }
        Ok(())
    }

    // ── events ───────────────────────────────────────────────────────────────────────────

    /// Replay retained frames after a cursor (the JSON replay route and the SSE handler's replay
    /// phase).
    pub fn replay(
        &self,
        cursor: Option<&codedon_model::EventId>,
        filter: &EventFilter,
        limit: usize,
    ) -> Result<ReplayOutcome, CoreError> {
        self.bus.replay(cursor, filter, limit)
    }

    // ── observability / lifecycle ───────────────────────────────────────────────────────

    /// Counters for `/v1/health` (step 6) and `doctor`.
    pub fn stats(&self) -> Result<CoreStats, CoreError> {
        let registry = self.registry.lock().map_err(|_| poisoned())?;
        Ok(CoreStats {
            registered_workspaces: registry.len(),
            open_workspaces: registry.open_count(),
            ring: self.bus.stats(),
            watcher: self.watcher.stats(),
        })
    }

    /// Force a watcher rescan now (doctor/test hook; the overflow path does this itself).
    pub fn rescan_all(&self) {
        self.watcher.rescan_all();
    }

    /// Stop the watcher supervisor. Called after the HTTP drain and before storage shutdown.
    pub fn shutdown(&self) {
        self.watcher.shutdown(std::time::Duration::from_secs(1));
    }

    fn volume_traits(&self, root: &AbsolutePath) -> VolumeTraits {
        let key = volume_key(root);
        if let Ok(volumes) = self.volumes.lock()
            && let Some(traits) = volumes.get(&key)
        {
            return *traits;
        }
        let traits = probe_volume(root);
        if let Ok(mut volumes) = self.volumes.lock() {
            volumes.insert(key, traits);
        }
        traits
    }
}

fn canonicalize_root(requested: &AbsolutePath) -> Result<AbsolutePath, CoreError> {
    let native = fs_path::native(requested);
    match std::fs::canonicalize(&native) {
        Ok(canonical) => {
            let path = fs_path::model_path(&canonical).map_err(|error| CoreError::InvalidPath {
                message: error.to_string(),
            })?;
            let metadata = std::fs::metadata(&canonical).map_err(|error| CoreError::Io {
                context: format!("cannot inspect the workspace root {}", requested.as_str()),
                source: error,
            })?;
            if !metadata.is_dir() {
                return Err(CoreError::RootNotDir {
                    path: requested.as_str().to_string(),
                });
            }
            Ok(path)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(CoreError::RootMissing {
            path: requested.as_str().to_string(),
        }),
        Err(error) => Err(CoreError::Io {
            context: format!("cannot resolve the workspace root {}", requested.as_str()),
            source: error,
        }),
    }
}

fn file_id_of(root: &AbsolutePath) -> Option<notify_debouncer_full::file_id::FileId> {
    notify_debouncer_full::file_id::get_file_id(std::path::Path::new(&fs_path::native_string(root)))
        .ok()
}

fn duplicate(existing: &WorkspaceId, requested: &AbsolutePath) -> CoreError {
    CoreError::DuplicateRoot {
        existing: existing.as_str().to_string(),
        requested: requested.as_str().to_string(),
    }
}

fn persist_upsert(workspace: &Workspace) -> Vec<crate::registry::RegistryCommand> {
    vec![crate::registry::RegistryCommand::UpsertWorkspace(
        WorkspaceRecord {
            id: workspace.id.clone(),
            name: workspace.name.clone(),
            root: workspace.root.path().clone(),
            created_at: workspace.created_at,
            last_opened_at: workspace.last_opened_at,
        },
    )]
}

fn truncate_name(name: &str) -> String {
    let trimmed = name.trim();
    let mut capped: String = trimmed
        .chars()
        .take(crate::registry::MAX_NAME_CHARS)
        .collect();
    if capped.is_empty() {
        capped = "workspace".to_string();
    }
    capped
}

fn now_timestamp() -> Result<Timestamp, CoreError> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| CoreError::Clock {
            source: codedon_model::TimestampError::OutOfRange,
        })?;
    let millis = i64::try_from(elapsed.as_millis()).map_err(|_| CoreError::Clock {
        source: codedon_model::TimestampError::OutOfRange,
    })?;
    Timestamp::from_unix_millis(millis).map_err(|source| CoreError::Clock { source })
}

fn poisoned() -> CoreError {
    CoreError::Io {
        context: "the workspace registry lock is poisoned".to_string(),
        source: std::io::Error::other("poisoned"),
    }
}

/// `Workspace::opened_at` is optional-chaining sugar the model does not expose; this keeps
/// `Core::load` readable without adding a model method only core uses.
trait OpenedAtOpt {
    fn opened_at_opt(self, at: Option<Timestamp>) -> Self;
}

impl OpenedAtOpt for Workspace {
    fn opened_at_opt(mut self, at: Option<Timestamp>) -> Self {
        self.last_opened_at = at;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::{Core, CoreConfig, CoreLimits};
    use crate::error::CoreError;
    use crate::secret::SecretPolicy;
    use codedon_model::{
        AbsolutePath, EventType, FileKind, RootRelativePath, Timestamp, WorkspaceId,
    };

    fn stamp() -> Timestamp {
        Timestamp::parse("2026-12-02T12:00:00.000Z").expect("timestamp")
    }

    struct Fixture {
        _data: tempfile::TempDir,
        _root: tempfile::TempDir,
        core: std::sync::Arc<Core>,
        data_dir: AbsolutePath,
        root: AbsolutePath,
    }

    fn fixture_with_limits(limits: CoreLimits) -> Fixture {
        let data = tempfile::TempDir::new().expect("data dir");
        let root = tempfile::TempDir::new().expect("root dir");
        // `%TEMP%` can be a junction (notably on GitHub's Windows runners); compare the canonical
        // paths, as `create_workspace` does, or the data-dir rule sees two different strings.
        let canonical = |path: &std::path::Path| {
            std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
        };
        let data_dir =
            AbsolutePath::parse_host(&canonical(data.path()).to_string_lossy()).expect("path");
        let root_path =
            AbsolutePath::parse_host(&canonical(root.path()).to_string_lossy()).expect("path");
        std::fs::create_dir_all(root.path().join("src")).expect("src");
        std::fs::write(root.path().join("src/main.rs"), b"fn main() {}\n").expect("write");
        std::fs::write(root.path().join("README.md"), b"# project\n").expect("write");
        let mut config = CoreConfig::new(data_dir.clone(), stamp());
        config.home = None;
        config.limits = limits;
        let core = Core::start(config).expect("core");
        Fixture {
            _data: data,
            _root: root,
            core,
            data_dir,
            root: root_path,
        }
    }

    fn fixture() -> Fixture {
        fixture_with_limits(CoreLimits::default())
    }

    fn rel(text: &str) -> RootRelativePath {
        RootRelativePath::parse(text).expect("path")
    }

    async fn create(fixture: &Fixture, name: &str, trust: bool) -> WorkspaceId {
        let workspace = fixture
            .core
            .create_workspace(&fixture.root, Some(name), trust)
            .expect("create")
            .workspace;
        workspace.id
    }

    #[tokio::test]
    async fn registration_listing_and_marker_adoption_round_trip() {
        let fixture = fixture();
        let id = create(&fixture, "project", true).await;
        let workspaces = fixture.core.list_workspaces().expect("list");
        assert_eq!(workspaces.len(), 1);
        assert_eq!(workspaces[0].id, id);
        assert_eq!(workspaces[0].name, "project");
        assert!(workspaces[0].trusted);
        // The marker exists and is adopted by a second registration attempt: the duplicate is
        // refused with the existing id (never silently re-pointed).
        let error = fixture
            .core
            .create_workspace(&fixture.root, None, false)
            .expect_err("duplicate");
        assert!(matches!(error, CoreError::DuplicateRoot { .. }));
        assert_eq!(error.code(), "workspace_exists");
    }

    #[tokio::test]
    async fn forbidden_roots_and_missing_roots_are_refused() {
        let fixture = fixture();
        let error = fixture
            .core
            .create_workspace(&fixture.data_dir, None, false)
            .expect_err("data dir");
        assert!(matches!(
            error,
            CoreError::RootForbidden {
                reason: crate::error::ForbiddenReason::EngineDataDir,
                ..
            }
        ));
        let missing = fixture.root.join_component("does-not-exist").expect("path");
        let error = fixture
            .core
            .create_workspace(&missing, None, false)
            .expect_err("missing");
        assert!(matches!(error, CoreError::RootMissing { .. }));
        // A file is not a directory.
        let file = fixture.root.join_component("README.md").expect("path");
        let error = fixture
            .core
            .create_workspace(&file, None, false)
            .expect_err("file");
        assert!(matches!(error, CoreError::RootNotDir { .. }));
    }

    #[tokio::test]
    async fn limits_are_enforced() {
        let fixture = fixture_with_limits(CoreLimits {
            max_workspaces: 1,
            max_open_workspaces: 1,
        });
        let _first = create(&fixture, "one", false).await;
        let second = fixture.root.join_component("src").expect("path");
        // `src` is a *different* folder (subdirectory), and the registration cap is reached.
        let error = fixture
            .core
            .create_workspace(&second, None, false)
            .expect_err("cap");
        assert!(matches!(
            error,
            CoreError::Limit {
                limit: crate::error::LimitKind::RegisteredWorkspaces,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn trust_gates_writes_and_reads_stay_allowed() {
        let fixture = fixture();
        let id = create(&fixture, "project", false).await;
        // Reads are allowed without trust.
        let read = fixture
            .core
            .read(&id, &rel("README.md"), None)
            .expect("read");
        assert_eq!(read.content, "# project\n");
        let error = fixture
            .core
            .write(&id, &rel("README.md"), "x", None, false)
            .expect_err("untrusted");
        assert_eq!(error.code(), "workspace_not_trusted");
        let mutation = fixture.core.grant_trust(&id).expect("trust");
        assert!(mutation.workspace.trusted);
        assert_eq!(mutation.commands.len(), 1);
        fixture
            .core
            .write(&id, &rel("README.md"), "# project\n", None, false)
            .expect("write after trust");
    }

    #[tokio::test]
    async fn open_and_close_register_and_stop_the_watcher() {
        let fixture = fixture();
        let id = create(&fixture, "project", true).await;
        let opened = fixture.core.open_workspace(&id).expect("open");
        assert!(opened.workspace.last_opened_at.is_some());
        let stats = fixture.core.stats().expect("stats");
        assert_eq!(stats.open_workspaces, 1);
        assert_eq!(stats.watcher.roots.len(), 1);
        assert_eq!(
            stats.watcher.roots[0].backend,
            crate::watch::WatcherBackend::Native
        );
        let closed = fixture.core.close_workspace(&id).expect("close");
        assert_eq!(closed.id, id);
        assert_eq!(fixture.core.stats().expect("stats").open_workspaces, 0);
        // Close is idempotent.
        fixture.core.close_workspace(&id).expect("close twice");
    }

    #[tokio::test]
    async fn fs_operations_publish_the_route_events_and_verify_writes() {
        let fixture = fixture();
        let id = create(&fixture, "project", true).await;
        let written = fixture
            .core
            .write(&id, &rel("src/new.rs"), "pub fn new() {}\n", None, true)
            .expect("write");
        assert!(written.created && written.changed);
        let digest = written.entry.meta.digest.clone().expect("digest");
        // The route write publishes file.created with the digest.
        let outcome = fixture
            .core
            .replay(None, &crate::event::EventFilter::default(), 100)
            .expect("replay");
        let created = outcome.entries.iter().find_map(|entry| match &entry.frame {
            crate::event::Frame::Event(envelope)
                if envelope.event_type() == EventType::FileCreated =>
            {
                match envelope.payload() {
                    codedon_model::EventPayload::File(payload)
                        if payload.path.as_str() == "src/new.rs" =>
                    {
                        Some(payload.digest.clone())
                    }
                    _ => None,
                }
            }
            _ => None,
        });
        assert_eq!(created, Some(Some(digest)));
        // The watcher echo is deduped: one event, not two.
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
        let outcome = fixture
            .core
            .replay(None, &crate::event::EventFilter::default(), 100)
            .expect("replay");
        let count = outcome
            .entries
            .iter()
            .filter(|entry| {
                matches!(
                    (&entry.frame, entry.event_type()),
                    (crate::event::Frame::Event(_), Some(EventType::FileCreated))
                ) && entry.event_type() == Some(EventType::FileCreated)
                    && match &entry.frame {
                        crate::event::Frame::Event(envelope) => match envelope.payload() {
                            codedon_model::EventPayload::File(payload) => {
                                payload.path.as_str() == "src/new.rs"
                            }
                            _ => false,
                        },
                        _ => false,
                    }
            })
            .count();
        assert_eq!(count, 1, "route write + watcher echo collapse to one event");
        let renamed = fixture
            .core
            .rename(&id, &rel("src/new.rs"), &rel("src/lib.rs"), false)
            .expect("rename");
        assert_eq!(renamed.entry.kind, FileKind::File);
        let listed = fixture.core.list(&id, &rel("src"), None).expect("list");
        assert!(
            listed
                .entries
                .iter()
                .any(|entry| entry.path.as_str() == "src/lib.rs")
        );
        // The listing flags sensitive files and reports sensitivity through stat.
        fixture
            .core
            .write(&id, &rel(".env"), "TOKEN=abc\n", None, true)
            .expect("write env");
        let stat = fixture.core.stat(&id, &rel(".env")).expect("stat");
        assert!(stat.meta.sensitive);
        // The user policy allows reading it; the agent policy refuses.
        let user = fixture
            .core
            .read_with_policy(&id, &rel(".env"), None, SecretPolicy::Warn)
            .expect("user read");
        assert!(user.entry.meta.sensitive);
        assert!(matches!(
            fixture
                .core
                .read_with_policy(&id, &rel(".env"), None, SecretPolicy::Refuse),
            Err(CoreError::SecretRefused { .. })
        ));
    }

    #[tokio::test]
    async fn persisted_rows_load_into_the_registry_and_duplicates_are_reported() {
        let fixture = fixture();
        let id = create(&fixture, "project", true).await;
        let workspace = fixture.core.workspace(&id).expect("workspace");
        let record = crate::registry::WorkspaceRecord {
            id: workspace.id.clone(),
            name: workspace.name.clone(),
            root: workspace.root.path().clone(),
            created_at: workspace.created_at,
            last_opened_at: workspace.last_opened_at,
        };
        let trust = crate::registry::WorkspaceTrustRecord {
            workspace_id: workspace.id.clone(),
            trusted_at: stamp(),
            note: None,
        };
        // A second core (the "next engine run") loads the rows.
        let data = tempfile::TempDir::new().expect("data");
        let data_dir = AbsolutePath::parse_host(&data.path().to_string_lossy()).expect("path");
        let mut config = CoreConfig::new(data_dir, stamp());
        config.home = None;
        let next = Core::start(config).expect("core");
        let issues = next.load(vec![record.clone(), record], vec![trust]);
        assert_eq!(issues.len(), 1, "the duplicate row is reported");
        assert!(issues[0].contains("registry_duplicate_root"));
        let workspaces = next.list_workspaces().expect("list");
        assert_eq!(workspaces.len(), 1);
        assert!(workspaces[0].trusted);
        next.shutdown();
        fixture.core.shutdown();
    }

    #[test]
    fn the_production_limits_are_the_researched_numbers() {
        let limits = CoreLimits::default();
        assert_eq!(limits.max_workspaces, 64);
        assert_eq!(limits.max_open_workspaces, 8);
    }
}
