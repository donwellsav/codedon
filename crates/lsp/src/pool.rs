//! The client pool: bounded, per-workspace, LRU-reaped language servers.
//!
//! Bounds are architecture §4.1 E5: **5 servers per root, 5 total, LRU, idle reap, process-tree
//! kill**. One [`LspPool`] exists per open workspace, so "per root" and "total" are the same bound
//! at this layer; the engine's workspace registry is the cross-root composition point.
//!
//! The pool is also where the *detection* result meets the *process*: `ensure` resolves the
//! language to a registry descriptor, runs the detector (cached), spawns, initializes, and caches
//! the client. A crash is reported and **never restarted silently** — the next request after the
//! user's restart (or the 30 s backoff in the engine route) starts a new process.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use codedon_model::AbsolutePath;
use tokio::sync::mpsc;

use crate::client::{ClientStats, DiagnosticsEvent, LspClient};
use crate::detect::{Detection, Detector};
use crate::error::LspError;
use crate::registry::{LspConfig, ServerDescriptor};
use crate::transport::ServerProcess;

/// How long an unused server may live before the idle reaper shuts it down (10 min).
pub const IDLE_REAP: Duration = Duration::from_secs(10 * 60);
/// The deadline for the `initialize` handshake.
pub const INITIALIZE_DEADLINE: Duration = Duration::from_secs(30);

/// The wire state of one server (`LspServerEntry.state`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerState {
    /// The registry knows it but detection found nothing usable.
    NotInstalled,
    /// Installed and probed, not started for this workspace yet.
    Available,
    /// A spawn/initialize is in flight.
    Starting,
    /// Running and initialized.
    Ready,
    /// It was running and exited (crash or kill); not restarted silently.
    Failed,
    /// The idle reaper shut it down.
    Reaped,
    /// The user switched it off in the LSP configuration.
    Disabled,
}

impl ServerState {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotInstalled => "not_installed",
            Self::Available => "available",
            Self::Starting => "starting",
            Self::Ready => "ready",
            Self::Failed => "failed",
            Self::Reaped => "reaped",
            Self::Disabled => "disabled",
        }
    }
}

/// One server's status, as `GET /v1/lsp/servers` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerEntry {
    /// The registry id.
    pub id: String,
    /// The languages it serves.
    pub languages: Vec<String>,
    /// The lifecycle state.
    pub state: ServerState,
    /// The probed version line.
    pub version: Option<String>,
    /// The OS pid while running.
    pub pid: Option<u32>,
    /// The install hint when not installed.
    pub install_hint: Option<String>,
    /// The last failure, when `failed`.
    pub last_error: Option<String>,
    /// The negotiated position encoding while ready.
    pub position_encoding: Option<String>,
    /// The client's counters while running.
    pub stats: Option<(u64, u64, u64, u64)>,
}

/// The diagnostics envelope the pool forwards to the engine (which publishes `lsp.diagnostics`).
#[derive(Debug, Clone, PartialEq)]
pub struct PoolDiagnostics {
    /// The server id that produced the batch.
    pub server: String,
    /// The batch.
    pub event: DiagnosticsEvent,
}

#[derive(Debug)]
struct Managed {
    client: LspClient,
    last_used_ms: i64,
    version: Option<String>,
}

/// One workspace's language-server pool.
pub struct LspPool {
    root: AbsolutePath,
    config: Mutex<LspConfig>,
    detector: Mutex<Detector>,
    servers: Mutex<HashMap<String, Managed>>,
    diagnostics_sink: Mutex<Option<mpsc::UnboundedSender<PoolDiagnostics>>>,
    event_counts: Arc<AtomicU64>,
}

impl std::fmt::Debug for LspPool {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LspPool")
            .field("root", &self.root.as_str())
            .field(
                "servers",
                &self.servers.lock().map(|map| map.len()).unwrap_or(0),
            )
            .finish()
    }
}

impl LspPool {
    /// Build a pool for one workspace root.
    #[must_use]
    pub fn new(root: AbsolutePath, config: LspConfig) -> Arc<Self> {
        let detector = Detector::new(config.clone());
        Arc::new(Self {
            root,
            config: Mutex::new(config),
            detector: Mutex::new(detector),
            servers: Mutex::new(HashMap::new()),
            diagnostics_sink: Mutex::new(None),
            event_counts: Arc::new(AtomicU64::new(0)),
        })
    }

    /// Build a pool with an injected detector (tests: a fake server on a temp PATH).
    #[must_use]
    pub fn with_detector(root: AbsolutePath, config: LspConfig, detector: Detector) -> Arc<Self> {
        Arc::new(Self {
            root,
            config: Mutex::new(config),
            detector: Mutex::new(detector),
            servers: Mutex::new(HashMap::new()),
            diagnostics_sink: Mutex::new(None),
            event_counts: Arc::new(AtomicU64::new(0)),
        })
    }

    /// The workspace root.
    #[must_use]
    pub fn root(&self) -> &AbsolutePath {
        &self.root
    }

    /// The configuration this pool is currently using (a clone).
    #[must_use]
    pub fn config(&self) -> LspConfig {
        self.config
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Replace the configuration (a settings change) and reset the detection cache.
    ///
    /// Running servers get the new `workspace/configuration` answer immediately and a
    /// `workspace/didChangeConfiguration` push (the notification a server uses to refresh its
    /// in-memory settings); a reconfigure alone would leave a server's process argv/env as-is,
    /// which is why the engine also restarts servers whose start arguments changed.
    pub fn reconfigure(&self, config: LspConfig) {
        let configuration: Vec<(String, crate::configuration::Configuration)> = self
            .servers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .map(|id| (id.clone(), config.configuration(id)))
            .collect();
        *self.config.lock().unwrap_or_else(PoisonError::into_inner) = config.clone();
        *self.detector.lock().unwrap_or_else(PoisonError::into_inner) = Detector::new(config);
        for (id, configuration) in configuration {
            let client = self
                .servers
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&id)
                .map(|managed| managed.client.clone());
            if let Some(client) = client {
                client.set_configuration(configuration);
                client.did_change_configuration();
            }
        }
    }

    /// Forget every cached detection probe (the "detect servers" action).
    pub fn invalidate_detection(&self) {
        self.detector
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .invalidate();
    }

    /// True when the server serves `language` and is enabled.
    #[must_use]
    pub fn accepts_language(&self, language: &str) -> bool {
        self.descriptor_for_language(language).is_some()
    }

    /// Install the diagnostics sink (the engine's `lsp.diagnostics` publisher).
    pub fn set_diagnostics_sink(&self, sink: mpsc::UnboundedSender<PoolDiagnostics>) {
        *self
            .diagnostics_sink
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(sink);
    }

    /// How many diagnostics batches have been forwarded (tests).
    #[must_use]
    pub fn diagnostics_count(&self) -> u64 {
        self.event_counts.load(Ordering::Relaxed)
    }

    /// The running server ids.
    #[must_use]
    pub fn running(&self) -> Vec<String> {
        self.servers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .cloned()
            .collect()
    }

    /// Find the registry descriptor for a language, honouring a user's explicit server choice.
    #[must_use]
    pub fn descriptor_for_language(&self, language: &str) -> Option<&'static ServerDescriptor> {
        let config = self.config.lock().unwrap_or_else(PoisonError::into_inner);
        crate::registry::servers_for_language(language)
            .into_iter()
            .find(|server| config.is_enabled(server.id) && config.override_for(server.id).is_some())
            .or_else(|| {
                crate::registry::servers_for_language(language)
                    .into_iter()
                    .find(|server| config.is_enabled(server.id))
            })
    }

    /// The status list: every registry entry that serves `language` (or every entry for `None`).
    pub fn entries(&self, language: Option<&str>) -> Vec<ServerEntry> {
        let running = self.servers.lock().unwrap_or_else(PoisonError::into_inner);
        let mut entries = Vec::new();
        for descriptor in crate::registry::REGISTRY {
            if let Some(language) = language
                && !descriptor.languages.contains(&language)
            {
                continue;
            }
            if let Some(managed) = running.get(descriptor.id) {
                let stats = managed.client.stats().snapshot();
                entries.push(ServerEntry {
                    id: descriptor.id.to_string(),
                    languages: descriptor
                        .languages
                        .iter()
                        .map(|language| (*language).to_string())
                        .collect(),
                    state: if managed.client.is_closed() {
                        ServerState::Failed
                    } else {
                        ServerState::Ready
                    },
                    version: managed.version.clone(),
                    pid: Some(managed.client.process().pid()),
                    install_hint: None,
                    last_error: if managed.client.is_closed() {
                        Some(managed.client.process().stderr_tail())
                    } else {
                        None
                    },
                    position_encoding: managed
                        .client
                        .encoding()
                        .map(|encoding| encoding.as_str().to_string()),
                    stats: Some(stats),
                });
                continue;
            }
            if !self
                .config
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_enabled(descriptor.id)
            {
                entries.push(ServerEntry {
                    id: descriptor.id.to_string(),
                    languages: descriptor
                        .languages
                        .iter()
                        .map(|language| (*language).to_string())
                        .collect(),
                    state: ServerState::Disabled,
                    version: None,
                    pid: None,
                    install_hint: None,
                    last_error: None,
                    position_encoding: None,
                    stats: None,
                });
                continue;
            }
            let detection = self
                .detector
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .detect(descriptor.id);
            entries.push(match &detection {
                Detection::Available { version, .. } => ServerEntry {
                    id: descriptor.id.to_string(),
                    languages: descriptor
                        .languages
                        .iter()
                        .map(|language| (*language).to_string())
                        .collect(),
                    state: ServerState::Available,
                    version: version.clone(),
                    pid: None,
                    install_hint: None,
                    last_error: None,
                    position_encoding: None,
                    stats: None,
                },
                Detection::Unavailable { reason } => ServerEntry {
                    id: descriptor.id.to_string(),
                    languages: descriptor
                        .languages
                        .iter()
                        .map(|language| (*language).to_string())
                        .collect(),
                    state: ServerState::NotInstalled,
                    version: None,
                    pid: None,
                    install_hint: Some(descriptor.install_hint.to_string()),
                    last_error: Some(reason.clone()),
                    position_encoding: None,
                    stats: None,
                },
            });
        }
        entries
    }

    /// Ensure a server for `language` is running, returning its client.
    pub async fn ensure_for_language(&self, language: &str) -> Result<LspClient, LspError> {
        let Some(descriptor) = self.descriptor_for_language(language) else {
            return Err(LspError::ServerNotFound {
                id: format!("language:{language}"),
            });
        };
        self.ensure(descriptor.id).await
    }

    /// Ensure one server can answer a workspace-scoped request (`workspace/symbol`): the first
    /// enabled registry server that starts wins. Errors carry the last server's failure.
    pub async fn ensure_any(&self) -> Result<LspClient, LspError> {
        let enabled: Vec<&'static ServerDescriptor> = {
            let config = self.config.lock().unwrap_or_else(PoisonError::into_inner);
            crate::registry::REGISTRY
                .iter()
                .filter(|server| config.is_enabled(server.id))
                .collect()
        };
        let mut last = LspError::ServerNotFound {
            id: "workspace".to_string(),
        };
        for descriptor in enabled {
            match self.ensure(descriptor.id).await {
                Ok(client) => return Ok(client),
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    /// Ensure one registry server is running, returning its client.
    pub async fn ensure(&self, id: &str) -> Result<LspClient, LspError> {
        if !self
            .config
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_enabled(id)
        {
            return Err(LspError::ServerDisabled { id: id.to_string() });
        }
        {
            let servers = self.servers.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(managed) = servers.get(id)
                && !managed.client.is_closed()
            {
                let client = managed.client.clone();
                drop(servers);
                self.touch(id);
                return Ok(client);
            }
        }
        // A closed entry is removed (never restarted silently: the caller asked now).
        self.servers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
        self.enforce_total_bound().await?;
        let detection = self
            .detector
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .detect(id);
        let Detection::Available { argv, version, .. } = detection else {
            return Err(LspError::ServerNotFound { id: id.to_string() });
        };
        let root_path = self.root_path();
        let environment = {
            let config = self.config.lock().unwrap_or_else(PoisonError::into_inner);
            let mut env = std::collections::BTreeMap::new();
            if let Some(override_) = config.override_for(id) {
                env.clone_from(&override_.env);
            }
            env
        };
        let (process, stdin, stdout) =
            ServerProcess::spawn(&argv, Some(root_path.as_path()), &environment)?;
        let process = Arc::new(process);
        let client = LspClient::start(Arc::clone(&process), stdin, stdout);
        let (diagnostics_tx, mut diagnostics_rx) = mpsc::unbounded_channel();
        client.set_diagnostics_sink(diagnostics_tx);
        let sink = self
            .diagnostics_sink
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let server_id = id.to_string();
        let counters = Arc::clone(&self.event_counts);
        tokio::spawn(async move {
            while let Some(event) = diagnostics_rx.recv().await {
                if let Some(sink) = &sink
                    && sink
                        .send(PoolDiagnostics {
                            server: server_id.clone(),
                            event,
                        })
                        .is_err()
                {
                    break;
                }
                counters.fetch_add(1, Ordering::Relaxed);
            }
        });
        let initialization_options = self
            .config
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .override_for(id)
            .and_then(|override_| override_.initialization_options.clone());
        let configuration = self
            .config
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .configuration(id);
        client.set_configuration(configuration);
        let outcome = client
            .initialize(
                Some(root_path.as_path()),
                initialization_options,
                INITIALIZE_DEADLINE,
            )
            .await;
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(error) => {
                process.kill_tree().await;
                return Err(error);
            }
        };
        let _ = outcome;
        // rust-analyzer does not fetch `workspace/configuration` during the handshake; it fetches
        // it when the client says the configuration changed. Without this push it would run with
        // its own defaults (which is exactly why its code lenses never appeared before this round).
        client.did_change_configuration();
        self.servers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                id.to_string(),
                Managed {
                    client: client.clone(),
                    last_used_ms: crate::detect::now_millis(),
                    version,
                },
            );
        Ok(client)
    }

    fn root_path(&self) -> std::path::PathBuf {
        std::path::PathBuf::from(self.root.as_str())
    }

    fn touch(&self, id: &str) {
        let mut servers = self.servers.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(managed) = servers.get_mut(id) {
            managed.last_used_ms = crate::detect::now_millis();
        }
    }

    /// Shutdown + remove, then start again (the restart route).
    pub async fn restart(&self, id: &str) -> Result<LspClient, LspError> {
        self.stop(id).await;
        self.invalidate_detection();
        self.ensure(id).await
    }

    /// Shut one server down (idempotent).
    pub async fn stop(&self, id: &str) {
        let managed = self
            .servers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
        if let Some(managed) = managed {
            managed.client.shutdown().await;
        }
    }

    /// Reap servers idle past [`IDLE_REAP`]; returns the reaped ids.
    pub async fn reap_idle(&self) -> Vec<String> {
        let now = crate::detect::now_millis();
        let reaped: Vec<String> = {
            let servers = self.servers.lock().unwrap_or_else(PoisonError::into_inner);
            servers
                .iter()
                .filter(|(_, managed)| {
                    now.saturating_sub(managed.last_used_ms)
                        > i64::try_from(IDLE_REAP.as_millis()).unwrap_or(i64::MAX)
                })
                .map(|(id, _)| id.clone())
                .collect()
        };
        for id in &reaped {
            self.stop(id).await;
        }
        reaped
    }

    /// Shut every server down (workspace close / engine shutdown).
    pub async fn shutdown_all(&self) {
        let ids: Vec<String> = self
            .servers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .cloned()
            .collect();
        for id in ids {
            self.stop(&id).await;
        }
    }

    /// The pool bound: a new server evicts the least-recently-used one at the cap.
    async fn enforce_total_bound(&self) -> Result<(), LspError> {
        loop {
            let victim = {
                let servers = self.servers.lock().unwrap_or_else(PoisonError::into_inner);
                let limit = self
                    .config
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .max_servers_total
                    .max(1);
                if servers.len() < limit {
                    return Ok(());
                }
                servers
                    .iter()
                    .min_by_key(|(_, managed)| managed.last_used_ms)
                    .map(|(id, _)| id.clone())
            };
            match victim {
                Some(victim) => {
                    tracing::info!(server = victim, "lsp.pool_evict");
                    self.stop(&victim).await;
                }
                None => return Ok(()),
            }
        }
    }

    /// The stats of a running server (tests).
    #[must_use]
    pub fn stats(&self, id: &str) -> Option<Arc<ClientStats>> {
        self.servers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .map(|managed| Arc::clone(managed.client.stats()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pool_reports_the_registry_and_detection_without_spawning() {
        let temp = tempfile::TempDir::new().expect("temp");
        let root = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root");
        let pool = LspPool::new(root, LspConfig::default());
        let entries = pool.entries(Some("rust"));
        assert!(entries.iter().any(|entry| entry.id == "rust-analyzer"));
        for entry in &entries {
            assert!(
                matches!(
                    entry.state,
                    ServerState::Available | ServerState::NotInstalled
                ),
                "{entry:?}"
            );
            if entry.state == ServerState::NotInstalled {
                assert!(entry.install_hint.is_some());
            }
        }
        assert!(pool.running().is_empty(), "status must not spawn");
    }

    #[test]
    fn the_language_mapping_finds_a_server_per_language() {
        let temp = tempfile::TempDir::new().expect("temp");
        let root = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root");
        let pool = LspPool::new(root, LspConfig::default());
        for language in ["rust", "python", "go", "typescript", "cpp", "bash"] {
            assert!(
                pool.descriptor_for_language(language).is_some(),
                "{language}"
            );
        }
        assert!(pool.descriptor_for_language("brainfuck").is_none());
    }
}
