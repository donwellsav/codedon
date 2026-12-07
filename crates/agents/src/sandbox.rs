//! Staged copies, the sandbox tier probe, and the honest tier that can be claimed.
//!
//! **What ships at step 10 (t2):** a staged copy of the workspace, the engine `fs/*` gate over the
//! stage tree, and the Windows Job Object (tree kill + the limits `win32job 2.1.0` exposes; see
//! [`crate::spawn`]). **Network is open and stated.** AppContainer/`sandbox-exec` network denial is
//! a step-12 out-of-workspace helper: it needs `unsafe` FFI, and `[workspace.lints.rust]
//! unsafe_code = "forbid"` cannot be overridden (`research E130/E131`).
//!
//! The tier is **derived from the probe** ([`probe`]), never configured: a session whose requested
//! tier is unavailable runs at the lower tier and says so, and a probe row that says `record` is
//! reported as `record` — `pass:true` on a `record` row means "recorded honestly", not "contained".

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use codedon_model::SandboxTier;
use serde::{Deserialize, Serialize};
use sha2::Digest as _;

use crate::AgentError;
use crate::AgentErrorCode;

/// The staged-tree file cap.
pub const STAGE_MAX_FILES: u64 = 50_000;
/// The staged-tree byte cap.
pub const STAGE_MAX_BYTES: u64 = 200 * 1024 * 1024;
/// Directories a staged copy never duplicates (reproducible or VCS internals; recorded).
pub const STAGE_SKIP_DIRS: &[&str] = &[".git", ".hg", ".svn", "node_modules", "target", ".venv"];

/// Agent stages live outside the B3 `/v1/stages` root, because the B3 orphan reaper owns
/// `<data>/stages` and would otherwise delete a live staged agent's tree.
pub const AGENT_STAGE_ROOT: &str = "agent-stages";

/// A staged copy of a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stage {
    /// `stage-<ulid>`.
    pub id: String,
    /// `<data>/agent-stages/<id>/tree`.
    pub tree: PathBuf,
    /// The trusted workspace root the stage came from (recorded for diff/apply).
    pub root: PathBuf,
    /// Files copied.
    pub files: u64,
    /// Bytes copied.
    pub bytes: u64,
    /// Directories skipped by policy.
    pub skipped: Vec<String>,
    /// The request timestamp the copy started (log correlation).
    pub created_at: String,
}

/// Create a staged copy under `<data>/agent-stages/<id>/tree`, bounded by [`STAGE_MAX_FILES`] and
/// [`STAGE_MAX_BYTES`].
pub fn create_stage(data_dir: &Path, root: &Path, _root_name: &str) -> Result<Stage, AgentError> {
    let id = format!("stage-{}", uuid::Uuid::now_v7());
    let tree = data_dir.join(AGENT_STAGE_ROOT).join(&id).join("tree");
    std::fs::create_dir_all(&tree).map_err(|error| {
        AgentError::new(
            AgentErrorCode::StageFailed,
            format!("cannot create the stage directory: {error}"),
        )
    })?;
    let mut files = 0u64;
    let mut bytes = 0u64;
    let mut skipped = Vec::new();
    copy_tree(root, &tree, &mut files, &mut bytes, &mut skipped)?;
    Ok(Stage {
        id,
        tree,
        root: root.to_path_buf(),
        files,
        bytes,
        skipped,
        created_at: crate::clock::now().format(),
    })
}

fn copy_tree(
    source: &Path,
    target: &Path,
    files: &mut u64,
    bytes: &mut u64,
    skipped: &mut Vec<String>,
) -> Result<(), AgentError> {
    let entries = std::fs::read_dir(source).map_err(|error| {
        AgentError::new(
            AgentErrorCode::StageFailed,
            format!("cannot read `{}`: {error}", source.display()),
        )
    })?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if file_type.is_symlink() {
            skipped.push(name);
            continue;
        }
        if file_type.is_dir() {
            if STAGE_SKIP_DIRS.contains(&name.as_str()) {
                skipped.push(name);
                continue;
            }
            let destination = target.join(&name);
            std::fs::create_dir_all(&destination).map_err(|error| {
                AgentError::new(
                    AgentErrorCode::StageFailed,
                    format!("cannot create `{}`: {error}", destination.display()),
                )
            })?;
            copy_tree(&path, &destination, files, bytes, skipped)?;
            continue;
        }
        if !file_type.is_file() {
            skipped.push(name);
            continue;
        }
        let size = entry.metadata().map(|metadata| metadata.len()).unwrap_or(0);
        if *files + 1 > STAGE_MAX_FILES || *bytes + size > STAGE_MAX_BYTES {
            return Err(AgentError::new(
                AgentErrorCode::StageFailed,
                format!(
                    "the staged copy exceeds its bound ({} files / {} bytes)",
                    STAGE_MAX_FILES, STAGE_MAX_BYTES
                ),
            ));
        }
        std::fs::copy(&path, target.join(&name)).map_err(|error| {
            AgentError::new(
                AgentErrorCode::StageFailed,
                format!("cannot copy `{}`: {error}", path.display()),
            )
        })?;
        *files += 1;
        *bytes += size;
    }
    Ok(())
}

/// The changed paths between the stage and the real root (stage-relative, forward slashes).
#[must_use]
pub fn changed_paths(stage: &Stage) -> Vec<String> {
    let mut changed = BTreeSet::new();
    collect_stage_paths(&stage.tree, &stage.tree, &mut |relative, path| {
        let real = stage
            .root
            .join(relative.replace('/', std::path::MAIN_SEPARATOR_STR));
        if !real.is_file() || digest_of(path) != digest_of(&real) {
            changed.insert(relative.to_string());
        }
    });
    collect_stage_paths(&stage.root, &stage.root, &mut |relative, path| {
        let staged = stage
            .tree
            .join(relative.replace('/', std::path::MAIN_SEPARATOR_STR));
        if !staged.exists() {
            let name = relative.split('/').next().unwrap_or_default();
            if !STAGE_SKIP_DIRS.contains(&name) {
                changed.insert(relative.to_string());
            }
        }
        let _ = path;
    });
    changed.into_iter().collect()
}

fn collect_stage_paths(root: &Path, directory: &Path, visit: &mut impl FnMut(&str, &Path)) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            let name = entry.file_name();
            if STAGE_SKIP_DIRS.contains(&name.to_string_lossy().as_ref()) {
                continue;
            }
            collect_stage_paths(root, &path, visit);
        } else if file_type.is_file() {
            let Ok(relative) = path.strip_prefix(root) else {
                continue;
            };
            let relative = relative.to_string_lossy().replace('\\', "/");
            visit(&relative, &path);
        }
    }
}

fn digest_of(path: &Path) -> String {
    let mut hasher = sha2::Sha256::new();
    if let Ok(mut file) = std::fs::File::open(path) {
        let mut buffer = [0u8; 64 * 1024];
        loop {
            match file.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => hasher.update(&buffer[..count]),
                Err(_) => break,
            }
        }
    }
    hex::encode(hasher.finalize())
}

/// Apply the stage's changed files to the trusted root through an atomic replace.
pub fn apply_stage(stage: &Stage) -> Result<Vec<String>, AgentError> {
    let changed = changed_paths(stage);
    for relative in &changed {
        let source = stage
            .tree
            .join(relative.replace('/', std::path::MAIN_SEPARATOR_STR));
        let target = stage
            .root
            .join(relative.replace('/', std::path::MAIN_SEPARATOR_STR));
        if !source.is_file() {
            // A deletion: remove the real file when it exists.
            let _ = std::fs::remove_file(&target);
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                AgentError::new(
                    AgentErrorCode::StageFailed,
                    format!("cannot create `{}`: {error}", parent.display()),
                )
            })?;
        }
        let bytes = std::fs::read(&source).map_err(|error| {
            AgentError::new(
                AgentErrorCode::StageFailed,
                format!("cannot read the staged file: {error}"),
            )
        })?;
        let temp = target.with_file_name(format!(".codedon-apply-{}.tmp", uuid::Uuid::now_v7()));
        std::fs::write(&temp, &bytes).map_err(|error| {
            AgentError::new(
                AgentErrorCode::StageFailed,
                format!("cannot write the applied file: {error}"),
            )
        })?;
        std::fs::rename(&temp, &target).map_err(|error| {
            let _ = std::fs::remove_file(&temp);
            AgentError::new(
                AgentErrorCode::StageFailed,
                format!("cannot replace `{}`: {error}", target.display()),
            )
        })?;
    }
    Ok(changed)
}

/// Discard a stage (idle reap **discards**, never applies).
pub fn discard_stage(stage: &Stage) -> Result<(), AgentError> {
    let directory = stage.tree.parent().unwrap_or(&stage.tree);
    std::fs::remove_dir_all(directory).map_err(|error| {
        AgentError::new(
            AgentErrorCode::StageFailed,
            format!("cannot discard the stage: {error}"),
        )
    })
}

/// One probe observation. `pass:true` on a `record` expectation means "recorded honestly".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeRow {
    /// The observation id (`stage_write`, `outside_write_engine`, `outside_write_os`, `network`,
    /// `process_limit`, `memory_limit`).
    pub id: String,
    /// The expectation (`allow`, `deny`, `record`, `limited`).
    pub expected: String,
    /// What was observed.
    pub observed: String,
    /// Whether the observation matched the expectation (a `record` row passes by being recorded).
    pub pass: bool,
    /// A sentence the UI can show.
    pub detail: String,
}

/// The probe report carried by `POST /v1/agents/probe` and every session's tier badge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeReport {
    /// The rows, in the documented order.
    pub rows: Vec<ProbeRow>,
    /// The tier derived from the rows.
    pub tier: SandboxTier,
    /// The backend name (`staged`, `staged+job`, `staged+sandbox-exec`).
    pub backend: String,
    /// What the tier can do.
    pub capabilities: SandboxCapabilities,
    /// What it cannot do (shown next to the badge, not a footnote).
    pub limitations: Vec<String>,
    /// When the probe ran.
    pub measured_at: String,
}

/// What the tier's backend can enforce.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxCapabilities {
    /// The `fs/*` gate confines engine-mediated writes.
    pub fs: bool,
    /// Network is denied (always false at step 10).
    pub network_denied: bool,
    /// OS process limits are applied (some limits on Windows t2).
    pub process_limits: bool,
}

/// Run the probe. Bounded and side-effect free outside a temporary stage.
#[must_use]
pub fn probe(data_dir: &Path) -> ProbeReport {
    let mut rows = Vec::new();
    // 1. A throw-away staged tree accepts writes. The probe never copies the data directory into
    // itself (that would recurse); it creates the stage directory and writes one file.
    let stage_dir = data_dir
        .join(AGENT_STAGE_ROOT)
        .join(format!("stage-probe-{}", uuid::Uuid::now_v7()));
    let stage_write_ok = (|| {
        std::fs::create_dir_all(&stage_dir).ok()?;
        let target = stage_dir.join("probe.txt");
        std::fs::write(&target, b"probe").ok()?;
        let read = std::fs::read(&target).ok()?;
        std::fs::remove_file(&target).ok()?;
        Some(read == b"probe")
    })()
    .unwrap_or(false);
    let _ = std::fs::remove_dir_all(&stage_dir);
    rows.push(ProbeRow {
        id: "stage_write".to_string(),
        expected: "allow".to_string(),
        observed: if stage_write_ok { "allow" } else { "deny" }.to_string(),
        pass: stage_write_ok,
        detail: if stage_write_ok {
            "the staged tree accepts reads/writes/removes".to_string()
        } else {
            "the staged tree refused a write".to_string()
        },
    });

    // 2. The engine's own staged resolver refuses an outside path.
    let outside = data_dir.join("outside-probe");
    let engine_gate_denies = crate::fs_gate::resolve(data_dir, &outside).is_err();
    rows.push(ProbeRow {
        id: "outside_write_engine".to_string(),
        expected: "deny".to_string(),
        observed: if engine_gate_denies { "deny" } else { "allow" }.to_string(),
        pass: engine_gate_denies,
        detail: "the engine's fs/* gate answers; it does not constrain the adapter's own file APIs"
            .to_string(),
    });

    // 3. What the OS backend does about an adapter's own write: not enforced at t2.
    rows.push(ProbeRow {
        id: "outside_write_os".to_string(),
        expected: "record".to_string(),
        observed: "record".to_string(),
        pass: true,
        detail: "the OS backend does not confine the adapter's own file APIs at this tier"
            .to_string(),
    });

    // 4. Network: a real control connection; at t2 it succeeds, which is recorded, not denied.
    let network_observed = match std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([1, 1, 1, 1], 80)),
        Duration::from_secs(2),
    ) {
        Ok(_) => "allow",
        Err(_) => "record",
    };
    rows.push(ProbeRow {
        id: "network".to_string(),
        expected: "record".to_string(),
        observed: network_observed.to_string(),
        pass: true,
        detail: "network access is open at this tier; denying it needs the step-12 helper"
            .to_string(),
    });

    // 5/6. Process and memory limits: recorded from the spawn guard's applied limits.
    let job_available = crate::spawn::job_available();
    let limits = crate::spawn::requested_limits(codedon_model::AgentPolicy::WorkspaceWrite);
    rows.push(ProbeRow {
        id: "process_limit".to_string(),
        expected: "record".to_string(),
        observed: if job_available { "limited" } else { "record" }.to_string(),
        pass: true,
        detail: format!(
            "the policy requests {} processes; {}",
            limits.0,
            if job_available {
                "the Job Object applies kill-on-close and the working-set cap"
            } else {
                "the Job Object is unavailable on this host, so no OS limit is applied"
            }
        ),
    });
    rows.push(ProbeRow {
        id: "memory_limit".to_string(),
        expected: "record".to_string(),
        observed: if job_available { "limited" } else { "record" }.to_string(),
        pass: true,
        detail: format!(
            "the policy requests {} bytes of job memory; only the working-set cap is applied",
            limits.1
        ),
    });

    let tier = if cfg!(windows) && job_available {
        SandboxTier::T2
    } else {
        SandboxTier::T1
    };
    ProbeReport {
        rows,
        tier,
        backend: if tier == SandboxTier::T2 {
            "staged+job".to_string()
        } else {
            "staged".to_string()
        },
        capabilities: SandboxCapabilities {
            fs: true,
            network_denied: false,
            process_limits: job_available,
        },
        limitations: tier_limitations(tier),
        measured_at: crate::clock::now().format(),
    }
}

/// The limitations sentence list for a tier (the UI shows these next to the badge).
#[must_use]
pub fn tier_limitations(tier: SandboxTier) -> Vec<String> {
    let mut limitations = vec![
        "a staged copy contains engine-mediated writes; the adapter's own file APIs are not \
         confined by the OS at this tier"
            .to_string(),
        "process limits are best-effort: the Job Object applies kill-on-close and a working-set \
         cap, not process-count or CPU limits"
            .to_string(),
        "network access is OPEN at this tier".to_string(),
    ];
    if let Some(reason) = SandboxTier::T3.unavailable_reason() {
        limitations.push(format!("t3 (network denied) is unavailable: {reason}"));
    }
    if let Some(reason) = SandboxTier::T4.unavailable_reason() {
        limitations.push(format!("t4 (kernel jail) is unavailable: {reason}"));
    }
    if tier == SandboxTier::T1 {
        limitations.push("no OS process limits are applied at t1".to_string());
    }
    limitations
}

/// The four tier rows the UI paints, including the unavailable ones with reasons.
#[must_use]
pub fn tier_table() -> Vec<SandboxTierRow> {
    SandboxTier::all()
        .iter()
        .map(|tier| SandboxTierRow {
            tier: *tier,
            name: tier.name().to_string(),
            available: tier.available(),
            reason: tier.unavailable_reason().map(str::to_string),
        })
        .collect()
}

/// One row of the tier table in the contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxTierRow {
    /// The tier.
    pub tier: SandboxTier,
    /// The human name.
    pub name: String,
    /// Whether this build can run at the tier.
    pub available: bool,
    /// Why not, when unavailable.
    pub reason: Option<String>,
}

/// The cache key the engine uses for the probe (10 min, per tenant/backend/policy).
#[must_use]
pub fn probe_cache_key(policy: codedon_model::AgentPolicy) -> String {
    format!("probe:{}:{}", std::env::consts::OS, policy.as_str())
}

/// The probe cache the engine holds.
#[derive(Debug, Default)]
pub struct ProbeCache {
    entries: BTreeMap<String, (Instant, ProbeReport)>,
}

impl ProbeCache {
    /// The cache lifetime.
    pub const TTL: Duration = Duration::from_secs(600);

    /// Read a cached report or run the probe.
    pub fn get_or_run(&mut self, key: &str, data_dir: &Path) -> ProbeReport {
        if let Some((at, report)) = self.entries.get(key)
            && at.elapsed() < Self::TTL
        {
            return report.clone();
        }
        let report = probe(data_dir);
        self.entries
            .insert(key.to_string(), (Instant::now(), report.clone()));
        report
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        STAGE_SKIP_DIRS, apply_stage, changed_paths, create_stage, discard_stage, probe,
        tier_limitations, tier_table,
    };

    fn workspace() -> (tempfile::TempDir, tempfile::TempDir) {
        let data = tempfile::tempdir().expect("data");
        let workspace = tempfile::tempdir().expect("workspace");
        std::fs::create_dir_all(workspace.path().join("src")).expect("src");
        std::fs::write(workspace.path().join("src/lib.rs"), "fn main() {}\n").expect("write");
        std::fs::create_dir_all(workspace.path().join(".git")).expect(".git");
        std::fs::write(workspace.path().join(".git/config"), "x").expect("git");
        (data, workspace)
    }

    #[test]
    fn a_stage_copies_the_tree_and_skips_vcs_internals() {
        let (data, workspace) = workspace();
        let stage = create_stage(data.path(), workspace.path(), "ws").expect("stage");
        assert!(stage.tree.join("src/lib.rs").is_file());
        assert!(!stage.tree.join(".git").exists());
        assert!(stage.skipped.contains(&".git".to_string()));
        assert!(STAGE_SKIP_DIRS.contains(&"node_modules"));
    }

    #[test]
    fn a_stage_write_does_not_touch_the_real_root_and_diff_shows_it() {
        let (data, workspace) = workspace();
        let stage = create_stage(data.path(), workspace.path(), "ws").expect("stage");
        std::fs::write(
            stage.tree.join("src/lib.rs"),
            "fn main() { /* staged */ }\n",
        )
        .expect("staged write");
        std::fs::write(stage.tree.join("new.txt"), "new").expect("new");
        assert_eq!(
            std::fs::read_to_string(workspace.path().join("src/lib.rs")).expect("real"),
            "fn main() {}\n",
            "the real root is untouched"
        );
        let changed = changed_paths(&stage);
        assert!(changed.contains(&"src/lib.rs".to_string()));
        assert!(changed.contains(&"new.txt".to_string()));
        let applied = apply_stage(&stage).expect("apply");
        assert!(applied.len() >= 2);
        assert_eq!(
            std::fs::read_to_string(workspace.path().join("src/lib.rs")).expect("real"),
            "fn main() { /* staged */ }\n"
        );
    }

    #[test]
    fn discard_removes_the_stage_and_apply_is_explicit() {
        let (data, workspace) = workspace();
        let stage = create_stage(data.path(), workspace.path(), "ws").expect("stage");
        let tree = stage.tree.clone();
        std::fs::write(stage.tree.join("added.txt"), "x").expect("write");
        discard_stage(&stage).expect("discard");
        assert!(!tree.exists());
        assert!(
            !workspace.path().join("added.txt").exists(),
            "discard never applies"
        );
        let _ = Path::new("x");
    }

    #[test]
    fn the_probe_reports_every_row_and_derives_the_tier() {
        let (data, _workspace) = workspace();
        let report = probe(data.path());
        let ids: Vec<&str> = report.rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "stage_write",
                "outside_write_engine",
                "outside_write_os",
                "network",
                "process_limit",
                "memory_limit"
            ]
        );
        assert!(report.rows[0].pass, "the staged tree is writable");
        assert!(!report.capabilities.network_denied);
        assert!(report.limitations.iter().any(|line| line.contains("OPEN")));
        let expected_tier = if cfg!(windows) && crate::spawn::job_available() {
            codedon_model::SandboxTier::T2
        } else {
            codedon_model::SandboxTier::T1
        };
        assert_eq!(report.tier, expected_tier);
        assert_eq!(
            report.capabilities.process_limits,
            expected_tier == codedon_model::SandboxTier::T2
        );
    }

    #[test]
    fn the_tier_table_names_the_unavailable_tiers() {
        let table = tier_table();
        assert_eq!(table.len(), 5);
        let t3 = table
            .iter()
            .find(|row| row.tier == codedon_model::SandboxTier::T3)
            .expect("t3");
        assert!(!t3.available);
        assert!(t3.reason.as_deref().unwrap_or_default().contains("step-12"));
        assert!(
            tier_limitations(codedon_model::SandboxTier::T2)
                .iter()
                .any(|line| line.contains("network"))
        );
    }

    #[test]
    fn agent_stages_are_outside_the_b3_reap_root() {
        let data = tempfile::TempDir::new().expect("data");
        let workspace = tempfile::TempDir::new().expect("workspace");
        std::fs::create_dir_all(workspace.path().join("src")).expect("src");
        std::fs::write(workspace.path().join("src/lib.rs"), b"lib").expect("lib");
        let stage = create_stage(data.path(), workspace.path(), "ws").expect("stage");
        assert!(
            stage
                .tree
                .starts_with(data.path().join(super::AGENT_STAGE_ROOT))
        );
        assert!(!stage.tree.starts_with(data.path().join("stages")));
    }
}
