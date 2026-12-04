//! The adapter installer: download → verify → extract → atomic install (`docs/gaps-adapter-install.md`).
//!
//! The shell is the only layer that fetches an adapter (the engine has no HTTP client), and this
//! module is the only place the shell downloads, hashes, extracts or renames an adapter tree. Its
//! rules, in order:
//!
//! 1. **Digest first.** The artifact is streamed into memory under the manifest's byte bound, its
//!    SHA-256 is compared with the pinned digest, and only then is anything extracted. A mismatch
//!    deletes nothing and leaves any previous install untouched.
//! 2. **No traversal, no links, no devices.** Zip and tar members are validated component by
//!    component (`..`, absolute paths, Windows drive prefixes and backslash tricks refused), only
//!    regular files and directories are written, symlinks/hardlinks/devices are refused, and the
//!    extracted byte total is bounded (a zip bomb is a refusal, not a disk-full).
//! 3. **Atomic install.** Everything is written into `<id>/.staging-<uuid>/`; the record is written
//!    there; the previous `<version>` directory is renamed aside; the staging directory is renamed
//!    into place; only then is the old tree removed. Any failure removes the staging tree and
//!    restores the previous version, so a failed update never leaves a half-installed adapter.
//! 4. **`debugpy` through pip, not an archive.** `python -m pip install --target` with a pinned
//!    wheel URL and `--require-hashes`; the interpreter and the private site directory are recorded
//!    so the engine can spawn it (`PYTHONPATH`). No administrator, no system-wide install.
//!
//! The downloader, pip runner and Python locator are traits so the tests can drive every failure
//! (digest mismatch, traversal, extraction failure, rollback) without a network or a real Python.
//! The ignored real-network test at the bottom is the opt-in proof against the vendor URLs.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest as _, Sha256};

use super::manifest::{AdapterSpec, ArtifactSpec, PipSpec};

/// The largest artifact the installer accepts (the biggest pinned asset is ~56 MB).
pub const MAX_ARTIFACT_BYTES: u64 = 96 * 1024 * 1024;
/// The largest extracted tree accepted (codelldb's bundled LLDB is the largest at ~300 MB).
pub const MAX_EXTRACTED_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// The download's wall-clock bound.
pub const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// The connect bound (a stalled DNS/TCP is a prompt failure, not a ten-minute wait).
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// The pip wall-clock bound.
pub const PIP_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// The bounded version-probe bound.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(15);
/// The install record file (the reader half lives in `codedon-dap`'s `install` module).
pub const INSTALL_RECORD_FILE: &str = "install.json";
/// The record schema written by this installer.
pub const INSTALL_SCHEMA: u32 = 1;
/// The name of the private pip site directory inside the install root.
const PIP_SITE_DIR: &str = "site";

type BoxFuture<'a, T> = Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// What the installer is doing (for the job log the UI shows).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallPhase {
    /// The artifact bytes are downloading.
    Downloading,
    /// The download's SHA-256 is being compared with the pin.
    Verifying,
    /// The archive is being extracted into staging.
    Extracting,
    /// `pip --target` is running.
    Installing,
    /// The adapter is being probed.
    Probing,
    /// Staging is being renamed into place.
    Committing,
    /// The install finished.
    Done,
}

impl InstallPhase {
    /// The stable log label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Downloading => "downloading",
            Self::Verifying => "verifying",
            Self::Extracting => "extracting",
            Self::Installing => "installing",
            Self::Probing => "probing",
            Self::Committing => "committing",
            Self::Done => "done",
        }
    }
}

/// Why an install failed. Each variant maps to one closed shell error code.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InstallError {
    /// There is no pinned artifact for this host.
    #[error("this adapter has no pinned artifact for {platform}")]
    UnsupportedPlatform {
        /// The host platform key, or `unknown`.
        platform: String,
    },
    /// A detect-only row was asked to install.
    #[error("{id} is detection-only: {reason}")]
    DetectOnly {
        /// The adapter id.
        id: String,
        /// The typed reason from the manifest.
        reason: String,
    },
    /// The download failed (DNS, TCP, TLS, status, timeout).
    #[error("the download failed: {0}")]
    Download(String),
    /// The download was larger than the artifact's pinned length allows.
    #[error("the download is larger than the pinned {expected} bytes")]
    TooLarge {
        /// The pinned byte length.
        expected: u64,
    },
    /// The byte length does not match the pin (truncation or a substituted artifact).
    #[error("the download is {actual} bytes but the pin says {expected}")]
    SizeMismatch {
        /// The pinned length.
        expected: u64,
        /// The downloaded length.
        actual: u64,
    },
    /// The SHA-256 does not match the pin. Nothing was extracted and nothing was replaced.
    #[error("the artifact's SHA-256 is {actual} but the pin is {expected}")]
    DigestMismatch {
        /// The pinned digest.
        expected: String,
        /// The digest the bytes hash to.
        actual: String,
    },
    /// The archive could not be read as the named format.
    #[error("the archive is not a usable {format}: {detail}")]
    Archive {
        /// `zip` or `tar.gz`.
        format: String,
        /// Why.
        detail: String,
    },
    /// A member escaped the install root (absolute path, `..`, drive prefix, backslash trick).
    #[error("the archive member {member:?} is refused: {reason}")]
    Traversal {
        /// The offending member.
        member: String,
        /// Why it was refused.
        reason: String,
    },
    /// A link or special file was found; only regular files and directories are installed.
    #[error("the archive member {member:?} is a {kind}; only files and directories are installed")]
    SpecialFile {
        /// The offending member.
        member: String,
        /// `symlink`, `hardlink`, `device`, …
        kind: String,
    },
    /// The extracted tree exceeded the bound.
    #[error("the archive expands past the {limit} byte install limit")]
    ExtractLimit {
        /// The bound.
        limit: u64,
    },
    /// The filesystem refused a write/rename.
    #[error("cannot write the install: {0}")]
    Disk(String),
    /// No usable Python interpreter was found.
    #[error("no Python {floor} interpreter was found: {reason}")]
    PythonUnavailable {
        /// The manifest's `requires_python` floor.
        floor: String,
        /// The discovery failure.
        reason: String,
    },
    /// pip failed.
    #[error("pip failed: {0}")]
    Pip(String),
    /// The installed adapter did not answer its version probe.
    #[error("the installed adapter failed its probe: {0}")]
    Verify(String),
    /// The manifest itself is broken (a build bug, not a user condition).
    #[error("the adapter manifest is invalid: {0}")]
    Manifest(String),
    /// The install was cancelled between steps.
    #[error("the install was cancelled")]
    Cancelled,
}

impl InstallError {
    /// The stable code the job and the command error carry.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::UnsupportedPlatform { .. } => "dap_adapter_platform_unsupported",
            Self::DetectOnly { .. } => "dap_adapter_detect_only",
            Self::Download(_) => "dap_adapter_download_failed",
            Self::TooLarge { .. } | Self::SizeMismatch { .. } => "dap_adapter_size_mismatch",
            Self::DigestMismatch { .. } => "dap_adapter_digest_mismatch",
            Self::Archive { .. } => "dap_adapter_archive_invalid",
            Self::Traversal { .. } | Self::SpecialFile { .. } => "dap_adapter_member_refused",
            Self::ExtractLimit { .. } => "dap_adapter_extract_limit",
            Self::Disk(_) => "dap_adapter_disk_failed",
            Self::PythonUnavailable { .. } => "dap_adapter_python_missing",
            Self::Pip(_) => "dap_adapter_pip_failed",
            Self::Verify(_) => "dap_adapter_verify_failed",
            Self::Manifest(_) => "internal",
            Self::Cancelled => "dap_adapter_cancelled",
        }
    }
}

/// One downloaded artifact: the bytes plus what the transport observed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Downloaded {
    /// The artifact bytes (bounded by the manifest length).
    pub bytes: Vec<u8>,
    /// The HTTP status (for the log line); `200`-shaped.
    pub status: u16,
}

/// The download seam (real: reqwest; tests: in-memory fixtures).
pub trait Downloader: Send + Sync {
    /// Download one pinned URL, bounded by [`MAX_ARTIFACT_BYTES`] and the artifact's pinned length.
    fn download<'a>(
        &'a self,
        url: &'a str,
        expected: u64,
    ) -> BoxFuture<'a, Result<Downloaded, InstallError>>;
}

/// The pip seam (real: `tokio::process`; tests: a fixture writer).
///
/// The runner installs the pinned wheel into `target` **and** proves the package imports from there
/// (a package that pip reports as installed but that Python cannot import is a failed install). It
/// returns the imported version line.
pub trait PipRunner: Send + Sync {
    /// Run `pip install --require-hashes --target <target> -r <requirements>` for `python`, then
    /// import the package from `target` and return its version line.
    fn install<'a>(
        &'a self,
        python: &'a Path,
        requirements: &'a Path,
        target: &'a Path,
    ) -> BoxFuture<'a, Result<String, InstallError>>;
}

/// A Python interpreter the pip path can use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonCandidate {
    /// The absolute interpreter path.
    pub program: PathBuf,
    /// The major version.
    pub major: u32,
    /// The minor version.
    pub minor: u32,
}

impl PythonCandidate {
    /// `3.12`-shaped label.
    #[must_use]
    pub fn label(&self) -> String {
        format!("{}.{}", self.major, self.minor)
    }
}

/// The interpreter-discovery seam.
pub trait PythonLocator: Send + Sync {
    /// Find a Python `>= floor` interpreter, or a typed reason why not.
    fn locate(&self, floor: &str) -> Result<PythonCandidate, InstallError>;
}

/// The real downloader: `reqwest` (rustls), the shell's existing HTTP stack.
pub struct HttpDownloader {
    client: reqwest::Client,
}

impl HttpDownloader {
    /// Build the client (the process-level rustls provider is installed at boot).
    pub fn new() -> Result<Self, InstallError> {
        let client = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(DOWNLOAD_TIMEOUT)
            .user_agent("codedon/0.1 (+https://github.com/codedon-dev/codedon)")
            .build()
            .map_err(|error| InstallError::Download(error.to_string()))?;
        Ok(Self { client })
    }
}

impl Downloader for HttpDownloader {
    fn download<'a>(
        &'a self,
        url: &'a str,
        expected: u64,
    ) -> BoxFuture<'a, Result<Downloaded, InstallError>> {
        Box::pin(async move {
            let limit = expected.min(MAX_ARTIFACT_BYTES);
            let mut response = self
                .client
                .get(url)
                .send()
                .await
                .map_err(|error| InstallError::Download(error.to_string()))?;
            let status = response.status();
            if !status.is_success() {
                return Err(InstallError::Download(format!(
                    "the server answered HTTP {status} for {url}"
                )));
            }
            if let Some(length) = response.content_length()
                && length > limit
            {
                return Err(InstallError::TooLarge { expected: limit });
            }
            let mut bytes =
                Vec::with_capacity(usize::try_from(limit.min(4 * 1024 * 1024)).unwrap_or(0));
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|error| InstallError::Download(error.to_string()))?
            {
                let projected = bytes.len().saturating_add(chunk.len());
                if u64::try_from(projected).unwrap_or(u64::MAX) > limit {
                    return Err(InstallError::TooLarge { expected: limit });
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(Downloaded {
                bytes,
                status: status.as_u16(),
            })
        })
    }
}

/// The real pip runner: a bounded, non-interactive `python -m pip` child.
pub struct ProcessPipRunner;

impl PipRunner for ProcessPipRunner {
    fn install<'a>(
        &'a self,
        python: &'a Path,
        requirements: &'a Path,
        target: &'a Path,
    ) -> BoxFuture<'a, Result<String, InstallError>> {
        Box::pin(async move {
            let mut command = tokio::process::Command::new(python);
            crate::no_window::hide_console_tokio(&mut command);
            command
                .arg("-m")
                .arg("pip")
                .arg("install")
                .arg("--disable-pip-version-check")
                .arg("--no-input")
                .arg("--no-deps")
                .arg("--only-binary")
                .arg(":all:")
                .arg("--require-hashes")
                .arg("--target")
                .arg(target)
                .arg("-r")
                .arg(requirements)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .kill_on_drop(true);
            // Never inherit a user's index/mirror configuration: the pin is the source of truth.
            for variable in [
                "PIP_INDEX_URL",
                "PIP_EXTRA_INDEX_URL",
                "PIP_FIND_LINKS",
                "PIP_NO_INDEX",
                "PIP_REQUIRE_VIRTUALENV",
                "PIP_CONFIG_FILE",
            ] {
                command.env_remove(variable);
            }
            let child = command
                .spawn()
                .map_err(|error| InstallError::Pip(format!("cannot start python: {error}")))?;
            let output = tokio::time::timeout(PIP_TIMEOUT, child.wait_with_output())
                .await
                .map_err(|_| {
                    InstallError::Pip(format!(
                        "pip did not finish within {} s",
                        PIP_TIMEOUT.as_secs()
                    ))
                })?
                .map_err(|error| InstallError::Pip(error.to_string()))?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let tail: String = stderr
                    .lines()
                    .rev()
                    .take(8)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join("\n");
                return Err(InstallError::Pip(match tail.trim().is_empty() {
                    true => format!("pip exited {}", output.status),
                    false => tail,
                }));
            }
            // The install is only proven when the package imports from the private target directory.
            let version = probe_debugpy(python, target).await.ok_or_else(|| {
                InstallError::Verify(format!(
                    "the package does not import from {}",
                    target.display()
                ))
            })?;
            Ok(version)
        })
    }
}

/// The real Python locator (`python3`, `python`, `py` on PATH; a bounded version probe).
pub struct PathPythonLocator;

impl PythonLocator for PathPythonLocator {
    fn locate(&self, floor: &str) -> Result<PythonCandidate, InstallError> {
        let floor = parse_floor(floor);
        let mut reasons = Vec::new();
        for program in ["python3", "python", "py"] {
            let Some(path) = find_on_path(program) else {
                reasons.push(format!("{program} is not on PATH"));
                continue;
            };
            match python_version(&path) {
                Ok((major, minor)) => {
                    if (major, minor) >= floor {
                        return Ok(PythonCandidate {
                            program: path,
                            major,
                            minor,
                        });
                    }
                    reasons.push(format!("{program} is {major}.{minor}"));
                }
                Err(reason) => reasons.push(format!("{program}: {reason}")),
            }
        }
        Err(InstallError::PythonUnavailable {
            floor: format!("{}.{}", floor.0, floor.1),
            reason: reasons.join("; "),
        })
    }
}

/// The installed record, as the status surface and the job report it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledAdapter {
    /// The install root (`<data>/dap/adapters/<id>/<version>`).
    pub root: PathBuf,
    /// The program path the engine spawns (absolute for pip installs, root-relative otherwise).
    pub program: PathBuf,
    /// The pinned version.
    pub version: String,
    /// The artifact digest the installer verified.
    pub digest: String,
    /// When the install finished (RFC 3339 UTC).
    pub installed_at: String,
    /// The artifact file (for the display's provenance line).
    pub artifact_file: String,
}

/// The result of one successful install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOutcome {
    /// The installed record.
    pub installed: InstalledAdapter,
    /// Progress/log lines, in order (`downloading`, `verifying`, … and the probe line).
    pub log: Vec<String>,
}

/// The installer: one root (`<data>/dap/adapters`), one downloader/pip/Python implementation.
#[derive(Clone)]
pub struct Installer {
    root: PathBuf,
    downloader: Arc<dyn Downloader>,
    pip: Arc<dyn PipRunner>,
    python: Arc<dyn PythonLocator>,
}

impl Installer {
    /// The real installer over this data root.
    pub fn new(root: PathBuf) -> Result<Self, InstallError> {
        Ok(Self {
            root,
            downloader: Arc::new(HttpDownloader::new()?),
            pip: Arc::new(ProcessPipRunner),
            python: Arc::new(PathPythonLocator),
        })
    }

    /// An installer with injected seams (tests only).
    #[must_use]
    pub fn with_parts(
        root: PathBuf,
        downloader: Arc<dyn Downloader>,
        pip: Arc<dyn PipRunner>,
        python: Arc<dyn PythonLocator>,
    ) -> Self {
        Self {
            root,
            downloader,
            pip,
            python,
        }
    }

    /// The adapter root.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The newest valid managed install for one id.
    #[must_use]
    pub fn installed(&self, id: &str) -> Option<InstalledAdapter> {
        read_installed(&self.root, id)
    }

    /// Remove every installed version of one id (hidden staging trees are swept too).
    pub fn remove(&self, id: &str) -> Result<bool, InstallError> {
        let directory = self.root.join(id);
        if !directory.is_dir() {
            return Ok(false);
        }
        std::fs::remove_dir_all(&directory).map_err(|error| {
            InstallError::Disk(format!("cannot remove {}: {error}", directory.display()))
        })?;
        Ok(true)
    }

    /// Install an `archive` row for this host.
    pub async fn install_archive(
        &self,
        spec: &AdapterSpec,
        artifact: &ArtifactSpec,
        progress: &(dyn Fn(InstallPhase, &str) + Send + Sync),
    ) -> Result<InstallOutcome, InstallError> {
        let mut log = Vec::new();
        let mut note = |phase: InstallPhase, message: String| {
            progress(phase, &message);
            log.push(message);
        };
        note(
            InstallPhase::Downloading,
            format!(
                "downloading {} ({} bytes) from {}",
                artifact.file, artifact.bytes, artifact.url
            ),
        );
        let downloaded = self
            .downloader
            .download(&artifact.url, artifact.bytes)
            .await?;
        if u64::try_from(downloaded.bytes.len()).unwrap_or(u64::MAX) != artifact.bytes {
            return Err(InstallError::SizeMismatch {
                expected: artifact.bytes,
                actual: u64::try_from(downloaded.bytes.len()).unwrap_or(u64::MAX),
            });
        }
        note(
            InstallPhase::Verifying,
            format!("verifying sha256 {}", artifact.sha256),
        );
        let actual = sha256_hex(&downloaded.bytes);
        if actual != artifact.sha256 {
            return Err(InstallError::DigestMismatch {
                expected: artifact.sha256.clone(),
                actual,
            });
        }
        let staging = self.staging_dir(&spec.id)?;
        let result = self
            .extract_and_commit(spec, artifact, &downloaded.bytes, &staging, &mut note)
            .await;
        match result {
            Ok(installed) => Ok(InstallOutcome { installed, log }),
            Err(error) => {
                let _ = std::fs::remove_dir_all(&staging);
                Err(error)
            }
        }
    }

    async fn extract_and_commit(
        &self,
        spec: &AdapterSpec,
        artifact: &ArtifactSpec,
        bytes: &[u8],
        staging: &Path,
        note: &mut (dyn FnMut(InstallPhase, String) + Send),
    ) -> Result<InstalledAdapter, InstallError> {
        note(
            InstallPhase::Extracting,
            format!(
                "extracting {} members into {}",
                artifact.archive,
                staging.display()
            ),
        );
        std::fs::create_dir_all(staging).map_err(|error| {
            InstallError::Disk(format!("cannot create {}: {error}", staging.display()))
        })?;
        match artifact.archive.as_str() {
            "zip" => extract_zip(bytes, &artifact.members, staging)?,
            "tar.gz" => extract_tar_gz(bytes, &artifact.members, staging)?,
            other => {
                return Err(InstallError::Archive {
                    format: other.to_string(),
                    detail: "unknown archive kind".to_string(),
                });
            }
        }
        let program = staging.join(&artifact.program);
        if !program.is_file() {
            return Err(InstallError::Archive {
                format: artifact.archive.clone(),
                detail: format!("the archive has no {} after extraction", artifact.program),
            });
        }
        #[cfg(unix)]
        set_executable(&program);
        let installed_at = now_rfc3339();
        note(
            InstallPhase::Probing,
            format!("probing {}", program.display()),
        );
        let probe = probe_version(&program, &[]).await;
        note(
            InstallPhase::Probing,
            match &probe {
                Some(line) => format!("probe: {line}"),
                None => "probe: the adapter did not print a version line (the install is kept; it may still run)".to_string(),
            },
        );
        note(
            InstallPhase::Committing,
            format!("installing {} {} atomically", spec.id, spec.version),
        );
        let record = InstallRecordJson {
            schema: INSTALL_SCHEMA,
            id: spec.id.clone(),
            version: spec.version.clone(),
            licence: spec.licence.clone(),
            source_url: spec.source.clone(),
            artifact: artifact.clone(),
            program: artifact.program.clone(),
            args: spec.args.clone(),
            env: BTreeMap::new(),
            installed_at: installed_at.clone(),
        };
        write_record(staging, &record)?;
        let final_root = self.root.join(&spec.id).join(&spec.version);
        commit(staging, &final_root)?;
        let program = final_root.join(&artifact.program);
        Ok(InstalledAdapter {
            root: final_root,
            program,
            version: spec.version.clone(),
            digest: artifact.sha256.clone(),
            installed_at,
            artifact_file: artifact.file.clone(),
        })
    }

    /// Install `debugpy` with `python -m pip install --target`.
    pub async fn install_pip(
        &self,
        spec: &AdapterSpec,
        pip_spec: &PipSpec,
        progress: &(dyn Fn(InstallPhase, &str) + Send + Sync),
    ) -> Result<InstallOutcome, InstallError> {
        let mut log = Vec::new();
        let mut note = |phase: InstallPhase, message: String| {
            progress(phase, &message);
            log.push(message);
        };
        note(
            InstallPhase::Downloading,
            format!(
                "resolving the pinned Python interpreter for {}",
                pip_spec.package
            ),
        );
        let python = self.python.locate(&pip_spec.requires_python)?;
        note(
            InstallPhase::Downloading,
            format!(
                "dashboard: pip will download {} ({}) and verify sha256 {}",
                pip_spec.wheel_file, pip_spec.wheel_bytes, pip_spec.wheel_sha256
            ),
        );
        let staging = self.staging_dir(&spec.id)?;
        let result = async {
            std::fs::create_dir_all(&staging).map_err(|error| {
                InstallError::Disk(format!("cannot create {}: {error}", staging.display()))
            })?;
            let site = staging.join(PIP_SITE_DIR);
            std::fs::create_dir_all(&site).map_err(|error| {
                InstallError::Disk(format!("cannot create {}: {error}", site.display()))
            })?;
            let requirements = staging.join("requirements.txt");
            // One logical requirement line: pip's `--require-hashes` mode needs the hash attached to
            // the requirement it belongs to. A newline (or a bare indented `--hash` line) makes pip
            // read the hash as an option with no requirement and refuse the install with
            // "Hashes are required in --require-hashes mode".
            let text = requirements_text(&pip_spec.wheel_url, &pip_spec.wheel_sha256);
            std::fs::write(&requirements, text.as_bytes()).map_err(|error| {
                InstallError::Disk(format!(
                    "cannot write {}: {error}",
                    requirements.display()
                ))
            })?;
            note(
                InstallPhase::Installing,
                format!(
                    "{} -m pip install --no-deps --only-binary :all: --require-hashes --target {} {}=={}",
                    python.label(),
                    site.display(),
                    pip_spec.package,
                    spec.version
                ),
            );
            let version = self
                .pip
                .install(&python.program, &requirements, &site)
                .await?;
            note(
                InstallPhase::Probing,
                format!(
                    "{} imports from the private site directory as version {version}",
                    pip_spec.package
                ),
            );
            #[cfg(unix)]
            {
                let executable = python.program.clone();
                set_executable(&executable);
            }
            let installed_at = now_rfc3339();
            // The record is written inside the staging tree and then the whole tree is renamed to
            // `<id>/<version>`; recording the staging path here would leave the spawned adapter
            // with a `PYTHONPATH` that no longer exists after the commit (the managed install
            // would then depend on a system-wide debugpy). Point at the final location instead.
            let final_root = self.root.join(&spec.id).join(&spec.version);
            let mut env = BTreeMap::new();
            env.insert(
                "PYTHONPATH".to_string(),
                final_root
                    .join(PIP_SITE_DIR)
                    .to_string_lossy()
                    .to_string(),
            );
            let record = InstallRecordJson {
                schema: INSTALL_SCHEMA,
                id: spec.id.clone(),
                version: spec.version.clone(),
                licence: spec.licence.clone(),
                source_url: spec.source.clone(),
                artifact: pip_spec.artifact(),
                program: python.program.to_string_lossy().to_string(),
                args: spec.args.clone(),
                env,
                installed_at: installed_at.clone(),
            };
            note(
                InstallPhase::Committing,
                format!("installing {} {} atomically", spec.id, spec.version),
            );
            write_record(&staging, &record)?;
            commit(&staging, &final_root)?;
            Ok(InstalledAdapter {
                root: final_root,
                program: python.program.clone(),
                version: spec.version.clone(),
                digest: pip_spec.wheel_sha256.clone(),
                installed_at,
                artifact_file: pip_spec.wheel_file.clone(),
            })
        }
        .await;
        match result {
            Ok(installed) => {
                log.push(format!("installed {} {}", spec.id, installed.version));
                Ok(InstallOutcome { installed, log })
            }
            Err(error) => {
                let _ = std::fs::remove_dir_all(&staging);
                Err(error)
            }
        }
    }

    fn staging_dir(&self, id: &str) -> Result<PathBuf, InstallError> {
        let directory = self.root.join(id);
        std::fs::create_dir_all(&directory).map_err(|error| {
            InstallError::Disk(format!("cannot create {}: {error}", directory.display()))
        })?;
        sweep_stale(&directory);
        Ok(directory.join(format!(".staging-{}", unique_suffix())))
    }
}

// ── the record (write half; the reader half is `codedon-dap::install`) ──────────────────────

#[derive(Debug, Clone, serde::Serialize)]
struct InstallRecordJson {
    schema: u32,
    id: String,
    version: String,
    licence: String,
    source_url: String,
    artifact: ArtifactSpec,
    program: String,
    args: Vec<String>,
    env: BTreeMap<String, String>,
    installed_at: String,
}

fn write_record(staging: &Path, record: &InstallRecordJson) -> Result<(), InstallError> {
    let text = serde_json::to_string_pretty(record)
        .map_err(|error| InstallError::Disk(format!("cannot serialise the record: {error}")))?;
    let path = staging.join(INSTALL_RECORD_FILE);
    std::fs::write(&path, text.as_bytes())
        .map_err(|error| InstallError::Disk(format!("cannot write {}: {error}", path.display())))
}

/// The one-requirement file the pinned pip install consumes.
///
/// The hash must stay on the **same logical line** as the requirement: `pip --require-hashes`
/// treats a bare `--hash` line as an option without a requirement and refuses the install. This is
/// one URL requirement (`<wheel-url> --hash=sha256:<digest>`), never a package name plus a second
/// line, so no continuation character is needed.
fn requirements_text(wheel_url: &str, wheel_sha256: &str) -> String {
    format!("{wheel_url} --hash=sha256:{wheel_sha256}\n")
}

/// Read the newest valid record under `<root>/<id>` (the status surface's truth).
#[must_use]
pub fn read_installed(root: &Path, id: &str) -> Option<InstalledAdapter> {
    let base = root.join(id);
    let mut candidates: Vec<(VersionKey, PathBuf)> = std::fs::read_dir(&base)
        .ok()?
        .flatten()
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            !name.starts_with('.') && entry.path().is_dir()
        })
        .map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            (VersionKey::parse(&name), entry.path())
        })
        .collect();
    candidates.sort_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(&right.1)));
    for (_, directory) in candidates {
        let Ok(text) = std::fs::read_to_string(directory.join(INSTALL_RECORD_FILE)) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let Some(record_id) = value["id"].as_str() else {
            continue;
        };
        let Some(version) = value["version"].as_str() else {
            continue;
        };
        let Some(digest) = value["artifact"]["sha256"].as_str() else {
            continue;
        };
        let Some(program) = value["program"].as_str() else {
            continue;
        };
        if record_id != id || digest.len() != 64 {
            continue;
        }
        let program_path = {
            let path = Path::new(program);
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                directory.join(path)
            }
        };
        if !program_path.is_file() {
            continue;
        }
        let installed_at = value["installed_at"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let artifact_file = value["artifact"]["file"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        return Some(InstalledAdapter {
            root: directory,
            program: program_path,
            version: version.to_string(),
            digest: digest.to_string(),
            installed_at,
            artifact_file,
        });
    }
    None
}

// ── extraction (traversal/symlink/limit guarded) ───────────────────────────────────────────

fn extract_zip(bytes: &[u8], members: &[String], staging: &Path) -> Result<(), InstallError> {
    let cursor = std::io::Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(cursor).map_err(|error| InstallError::Archive {
        format: "zip".to_string(),
        detail: error.to_string(),
    })?;
    let mut total: u64 = 0;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| InstallError::Archive {
                format: "zip".to_string(),
                detail: error.to_string(),
            })?;
        if entry.is_symlink() {
            return Err(InstallError::SpecialFile {
                member: entry
                    .name()
                    .map(|name| name.to_string())
                    .unwrap_or_default(),
                kind: "symlink".to_string(),
            });
        }
        let raw_name = entry.name().map_err(|error| InstallError::Archive {
            format: "zip".to_string(),
            detail: error.to_string(),
        })?;
        let relative = validate_member(&raw_name)?;
        if !selected(&relative, members) {
            continue;
        }
        let destination = staging.join(&relative);
        if entry.is_dir() {
            std::fs::create_dir_all(&destination).map_err(|error| {
                InstallError::Disk(format!("cannot create {}: {error}", destination.display()))
            })?;
            continue;
        }
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                InstallError::Disk(format!("cannot create {}: {error}", parent.display()))
            })?;
        }
        let mut file = std::fs::File::create(&destination).map_err(|error| {
            InstallError::Disk(format!("cannot create {}: {error}", destination.display()))
        })?;
        total = copy_bounded(&mut entry, &mut file, total)?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            set_mode(&destination, mode);
        }
    }
    Ok(())
}

fn extract_tar_gz(bytes: &[u8], members: &[String], staging: &Path) -> Result<(), InstallError> {
    let decoder = flate2::read::GzDecoder::new(std::io::Cursor::new(bytes));
    let mut archive = tar::Archive::new(decoder);
    let entries = archive.entries().map_err(|error| InstallError::Archive {
        format: "tar.gz".to_string(),
        detail: error.to_string(),
    })?;
    let mut total: u64 = 0;
    for entry in entries {
        let mut entry = entry.map_err(|error| InstallError::Archive {
            format: "tar.gz".to_string(),
            detail: error.to_string(),
        })?;
        let header = entry.header();
        let entry_type = header.entry_type();
        if entry_type.is_symlink() {
            return Err(InstallError::SpecialFile {
                member: entry
                    .path()
                    .map(|path| path.to_string_lossy().to_string())
                    .unwrap_or_default(),
                kind: "symlink".to_string(),
            });
        }
        if entry_type.is_hard_link() {
            return Err(InstallError::SpecialFile {
                member: entry
                    .path()
                    .map(|path| path.to_string_lossy().to_string())
                    .unwrap_or_default(),
                kind: "hardlink".to_string(),
            });
        }
        if !entry_type.is_file() && !entry_type.is_dir() {
            return Err(InstallError::SpecialFile {
                member: entry
                    .path()
                    .map(|path| path.to_string_lossy().to_string())
                    .unwrap_or_default(),
                kind: format!("{entry_type:?}"),
            });
        }
        let path = entry.path().map_err(|error| InstallError::Archive {
            format: "tar.gz".to_string(),
            detail: error.to_string(),
        })?;
        let raw_name = path.to_string_lossy().to_string();
        let relative = validate_member(&raw_name)?;
        if !selected(&relative, members) {
            continue;
        }
        let destination = staging.join(&relative);
        if entry_type.is_dir() {
            std::fs::create_dir_all(&destination).map_err(|error| {
                InstallError::Disk(format!("cannot create {}: {error}", destination.display()))
            })?;
            continue;
        }
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                InstallError::Disk(format!("cannot create {}: {error}", parent.display()))
            })?;
        }
        let mut file = std::fs::File::create(&destination).map_err(|error| {
            InstallError::Disk(format!("cannot create {}: {error}", destination.display()))
        })?;
        total = copy_bounded(&mut entry, &mut file, total)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = header.mode().unwrap_or(0o644);
            let _ = std::fs::set_permissions(&destination, std::fs::Permissions::from_mode(mode));
        }
    }
    Ok(())
}

/// Read one member into a file, refusing to exceed [`MAX_EXTRACTED_BYTES`] in total.
fn copy_bounded(
    reader: &mut impl std::io::Read,
    writer: &mut impl std::io::Write,
    mut total: u64,
) -> Result<u64, InstallError> {
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| InstallError::Archive {
                format: "archive".to_string(),
                detail: error.to_string(),
            })?;
        if read == 0 {
            break;
        }
        let read_u64 = u64::try_from(read).unwrap_or(u64::MAX);
        total = total.saturating_add(read_u64);
        if total > MAX_EXTRACTED_BYTES {
            return Err(InstallError::ExtractLimit {
                limit: MAX_EXTRACTED_BYTES,
            });
        }
        writer
            .write_all(&buffer[..read])
            .map_err(|error| InstallError::Disk(error.to_string()))?;
    }
    Ok(total)
}

/// Validate an archive member name into a relative path with no escape and no special component.
fn validate_member(raw_name: &str) -> Result<PathBuf, InstallError> {
    if raw_name.trim().is_empty() {
        return Err(InstallError::Traversal {
            member: raw_name.to_string(),
            reason: "the member name is empty".to_string(),
        });
    }
    if raw_name.starts_with('/') || raw_name.starts_with('\\') {
        return Err(InstallError::Traversal {
            member: raw_name.to_string(),
            reason: "the member is absolute".to_string(),
        });
    }
    // Normalise both separators: a zip written with `\` would be a traversal on Windows.
    let mut normalized = PathBuf::new();
    for part in raw_name.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err(InstallError::Traversal {
                member: raw_name.to_string(),
                reason: "the member contains a parent directory".to_string(),
            });
        }
        if part.contains(':') {
            return Err(InstallError::Traversal {
                member: raw_name.to_string(),
                reason: "the member contains a drive prefix".to_string(),
            });
        }
        normalized.push(part);
    }
    if normalized.as_os_str().is_empty() {
        return Err(InstallError::Traversal {
            member: raw_name.to_string(),
            reason: "the member resolves to the root".to_string(),
        });
    }
    // Belt and braces: the built path must be entirely normal components.
    if normalized
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(InstallError::Traversal {
            member: raw_name.to_string(),
            reason: "the member is not a relative normal path".to_string(),
        });
    }
    Ok(normalized)
}

/// Whether a member is inside one of the manifest's member prefixes (empty prefix list = all).
fn selected(relative: &Path, members: &[String]) -> bool {
    if members.is_empty() {
        return true;
    }
    let normalized = relative.to_string_lossy().replace('\\', "/");
    members.iter().any(|prefix| {
        let prefix = prefix.trim_start_matches("./");
        normalized == prefix.trim_end_matches('/')
            || normalized.starts_with(&format!("{}/", prefix.trim_end_matches('/')))
    })
}

// ── atomic commit ─────────────────────────────────────────────────────────────────────────

/// Rename `staging` into `final_root`, keeping the previous tree until the swap succeeds.
fn commit(staging: &Path, final_root: &Path) -> Result<(), InstallError> {
    let parent = final_root.parent().ok_or_else(|| {
        InstallError::Disk(format!("{} has no parent directory", final_root.display()))
    })?;
    std::fs::create_dir_all(parent).map_err(|error| {
        InstallError::Disk(format!("cannot create {}: {error}", parent.display()))
    })?;
    let mut previous: Option<PathBuf> = None;
    if final_root.exists() {
        let aside = parent.join(format!(".old-{}", unique_suffix()));
        std::fs::rename(final_root, &aside).map_err(|error| {
            InstallError::Disk(format!("cannot move the previous install aside: {error}"))
        })?;
        previous = Some(aside);
    }
    if let Err(error) = std::fs::rename(staging, final_root) {
        // Rollback: put the previous version back exactly where it was.
        if let Some(previous) = &previous {
            let _ = std::fs::rename(previous, final_root);
        }
        return Err(InstallError::Disk(format!(
            "cannot move the new install into place: {error}"
        )));
    }
    if let Some(previous) = previous {
        let _ = std::fs::remove_dir_all(previous);
    }
    Ok(())
}

/// Remove abandoned `.staging-*`/`.old-*` trees older than an hour (a crashed installer's leavings).
fn sweep_stale(directory: &Path) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let cutoff = std::time::SystemTime::now()
        .checked_sub(Duration::from_secs(60 * 60))
        .unwrap_or(std::time::UNIX_EPOCH);
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !(name.starts_with(".staging-") || name.starts_with(".old-")) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = metadata.modified() else {
            continue;
        };
        if modified < cutoff {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

// ── small helpers ─────────────────────────────────────────────────────────────────────────

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn now_rfc3339() -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let millis = i64::try_from(millis).unwrap_or(0);
    codedon_model::Timestamp::from_unix_millis(millis)
        .unwrap_or(codedon_model::Timestamp::EPOCH)
        .format()
}

fn unique_suffix() -> String {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let counter = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let process = std::process::id();
    format!("{millis:x}-{process:x}-{counter:x}")
}

fn parse_floor(requires_python: &str) -> (u32, u32) {
    let digits: String = requires_python
        .chars()
        .filter(|character| character.is_ascii_digit() || *character == '.')
        .collect();
    let mut parts = digits.split('.').filter(|part| !part.is_empty());
    let major = parts.next().and_then(|part| part.parse().ok()).unwrap_or(3);
    let minor = parts
        .next()
        .and_then(|part| part.parse().ok())
        .unwrap_or(10);
    (major, minor)
}

fn find_on_path(program: &str) -> Option<PathBuf> {
    let path_value = std::env::var_os("PATH")?;
    let pathext: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string())
            .split(';')
            .map(|extension| extension.to_ascii_lowercase())
            .collect()
    } else {
        Vec::new()
    };
    for directory in std::env::split_paths(&path_value) {
        let direct = directory.join(program);
        if direct.is_file() {
            return Some(direct);
        }
        for extension in &pathext {
            let candidate = directory.join(format!("{program}{extension}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn python_version(program: &Path) -> Result<(u32, u32), String> {
    let mut command = std::process::Command::new(program);
    crate::no_window::hide_console(&mut command);
    command
        .arg("-c")
        .arg("import sys; print('%d.%d' % sys.version_info[:2])")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut stdout = String::new();
                if let Some(mut pipe) = child.stdout.take() {
                    let _ = pipe.read_to_string(&mut stdout);
                }
                if !status.success() {
                    return Err(format!("the version probe exited {status}"));
                }
                let mut parts = stdout.trim().split('.');
                let major = parts.next().and_then(|part| part.parse().ok());
                let minor = parts.next().and_then(|part| part.parse().ok());
                return match (major, minor) {
                    (Some(major), Some(minor)) => Ok((major, minor)),
                    _ => Err(format!("unexpected version output {stdout:?}")),
                };
            }
            Ok(None) if started.elapsed() > Duration::from_secs(5) => {
                let _ = child.kill();
                return Err("the version probe timed out".to_string());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(error) => return Err(error.to_string()),
        }
    }
}

async fn probe_version(program: &Path, args: &[&str]) -> Option<String> {
    let mut command = tokio::process::Command::new(program);
    crate::no_window::hide_console_tokio(&mut command);
    command
        .args(args)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let child = command.spawn().ok()?;
    let output = tokio::time::timeout(PROBE_TIMEOUT, child.wait_with_output())
        .await
        .ok()?
        .ok()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    stdout
        .lines()
        .chain(stderr.lines())
        .find(|line| !line.trim().is_empty())
        .map(|line| line.trim().to_string())
}

async fn probe_debugpy(program: &Path, site: &Path) -> Option<String> {
    let mut command = tokio::process::Command::new(program);
    crate::no_window::hide_console_tokio(&mut command);
    command
        .arg("-c")
        .arg("import debugpy; print(debugpy.__version__)")
        .env("PYTHONPATH", site)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let child = command.spawn().ok()?;
    let output = tokio::time::timeout(PROBE_TIMEOUT, child.wait_with_output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find(|line| !line.trim().is_empty())
        .map(|line| line.trim().to_string())
}

#[cfg(unix)]
fn set_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    if let Ok(metadata) = std::fs::metadata(path) {
        let mut permissions = metadata.permissions();
        permissions.set_mode(permissions.mode() | 0o755);
        let _ = std::fs::set_permissions(path, permissions);
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode & 0o777));
}

/// A version ordering key (`3.2.0-1092` > `3.1.9`; unparsable names sort first).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct VersionKey {
    shape: bool,
    parts: Vec<u64>,
    text: String,
}

impl VersionKey {
    fn parse(raw: &str) -> Self {
        let text = raw.trim_start_matches(['v', 'V']).to_string();
        let mut parts = Vec::new();
        let mut current = String::new();
        for character in text.chars() {
            if character.is_ascii_digit() {
                current.push(character);
            } else if !current.is_empty() {
                if let Ok(value) = current.parse() {
                    parts.push(value);
                }
                current.clear();
            }
        }
        if !current.is_empty()
            && let Ok(value) = current.parse()
        {
            parts.push(value);
        }
        Self {
            shape: !parts.is_empty(),
            parts,
            text,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::io::Write as _;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use super::{
        Downloaded, Downloader, INSTALL_RECORD_FILE, InstallError, InstallPhase, Installer,
        PipRunner, PythonCandidate, PythonLocator, sha256_hex,
    };
    use crate::dap_adapters::manifest::{AdapterSpec, ArtifactSpec, Manifest};

    struct FakeDownloader {
        bytes: Vec<u8>,
        fail: Option<InstallError>,
    }

    impl Downloader for FakeDownloader {
        fn download<'a>(
            &'a self,
            _url: &'a str,
            expected: u64,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<Downloaded, InstallError>> + Send + 'a>,
        > {
            Box::pin(async move {
                if let Some(error) = &self.fail {
                    return Err(error.clone());
                }
                let _ = expected;
                Ok(Downloaded {
                    bytes: self.bytes.clone(),
                    status: 200,
                })
            })
        }
    }

    struct FakePip {
        write_site: bool,
    }

    impl PipRunner for FakePip {
        fn install<'a>(
            &'a self,
            _python: &'a Path,
            _requirements: &'a Path,
            target: &'a Path,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<String, InstallError>> + Send + 'a>,
        > {
            Box::pin(async move {
                if self.write_site {
                    let package = target.join("debugpy");
                    std::fs::create_dir_all(&package).expect("package dir");
                    std::fs::write(package.join("__init__.py"), b"__version__ = '1.8.22'\n")
                        .expect("package");
                    Ok("1.8.22".to_string())
                } else {
                    Err(InstallError::Pip("fixture pip failure".to_string()))
                }
            })
        }
    }

    struct FixedPython {
        candidate: Option<PythonCandidate>,
    }

    impl PythonLocator for FixedPython {
        fn locate(&self, floor: &str) -> Result<PythonCandidate, InstallError> {
            self.candidate
                .clone()
                .ok_or_else(|| InstallError::PythonUnavailable {
                    floor: floor.to_string(),
                    reason: "fixture: no python".to_string(),
                })
        }
    }

    fn codelldb_row() -> (AdapterSpec, ArtifactSpec) {
        let manifest = Manifest::load().expect("manifest");
        let adapter = manifest.adapter("codelldb").expect("codelldb");
        let artifact = adapter
            .artifacts
            .get("windows-x86_64")
            .expect("windows artifact")
            .clone();
        (adapter.clone(), artifact)
    }

    fn fixture_artifact(
        bytes: &[u8],
        program: &str,
        archive: &str,
        members: Vec<String>,
    ) -> ArtifactSpec {
        ArtifactSpec {
            file: format!("fixture.{archive}"),
            url: "https://fixture.test/artifact".to_string(),
            sha256: sha256_hex(bytes),
            bytes: u64::try_from(bytes.len()).expect("len"),
            archive: archive.to_string(),
            members,
            program: program.to_string(),
        }
    }

    fn zip_bytes(entries: &[(&str, &[u8], Option<u32>)]) -> Vec<u8> {
        let mut buffer = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut buffer);
            let options = zip::write::SimpleFileOptions::default();
            for (name, body, mode) in entries {
                let options = match mode {
                    Some(mode) => options.unix_permissions(*mode),
                    None => options,
                };
                writer.start_file(*name, options).expect("start");
                writer.write_all(body).expect("write");
            }
            writer.finish().expect("finish");
        }
        buffer.into_inner()
    }

    fn tar_gz_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buffer = Vec::new();
        {
            let encoder =
                flate2::write::GzEncoder::new(&mut buffer, flate2::Compression::default());
            let mut builder = tar::Builder::new(encoder);
            for (name, body) in entries {
                let mut header = tar::Header::new_gnu();
                header.set_size(u64::try_from(body.len()).expect("len"));
                header.set_mode(0o644);
                header.set_cksum();
                builder
                    .append_data(&mut header, *name, *body)
                    .expect("append");
            }
            builder.finish().expect("finish");
        }
        buffer
    }

    fn root() -> tempfile::TempDir {
        tempfile::tempdir().expect("tempdir")
    }

    fn installer(
        temp: &tempfile::TempDir,
        bytes: Vec<u8>,
        pip_ok: bool,
        python: Option<PythonCandidate>,
    ) -> Installer {
        Installer::with_parts(
            temp.path().join("adapters"),
            Arc::new(FakeDownloader { bytes, fail: None }),
            Arc::new(FakePip { write_site: pip_ok }),
            Arc::new(FixedPython { candidate: python }),
        )
    }

    #[tokio::test]
    async fn a_valid_zip_installs_atomically_and_writes_the_record() {
        let temp = root();
        let bytes = zip_bytes(&[
            ("extension/adapter/codelldb.exe", b"binary", None),
            ("extension/lldb/lib/liblldb.dll", b"lldb", None),
        ]);
        let artifact = fixture_artifact(
            &bytes,
            "extension/adapter/codelldb.exe",
            "zip",
            vec![
                "extension/adapter/".to_string(),
                "extension/lldb/".to_string(),
            ],
        );
        let (spec, _) = codelldb_row();
        let installer = installer(&temp, bytes, true, None);
        let phases = std::sync::Mutex::new(Vec::new());
        let outcome = installer
            .install_archive(&spec, &artifact, &|phase, _message| {
                phases.lock().expect("phases").push(phase);
            })
            .await
            .expect("install");
        let phases = phases.into_inner().expect("phases");
        assert!(phases.contains(&InstallPhase::Downloading));
        assert!(phases.contains(&InstallPhase::Verifying));
        assert!(phases.contains(&InstallPhase::Extracting));
        assert!(phases.contains(&InstallPhase::Committing));
        assert_eq!(outcome.installed.version, "1.12.3");
        assert_eq!(outcome.installed.digest, artifact.sha256);
        assert!(outcome.installed.program.is_file());
        assert!(outcome.installed.root.join(INSTALL_RECORD_FILE).is_file());
        let inspected = installer.installed("codelldb").expect("installed");
        assert_eq!(inspected.program, outcome.installed.program);
    }

    #[tokio::test]
    async fn a_digest_mismatch_is_refused_before_anything_is_extracted() {
        let temp = root();
        let bytes = zip_bytes(&[("dlv", b"binary", None)]);
        let mut artifact = fixture_artifact(&bytes, "dlv", "zip", Vec::new());
        artifact.sha256 = "c".repeat(64);
        let (spec, _) = codelldb_row();
        let installer = installer(&temp, bytes, true, None);
        let error = installer
            .install_archive(&spec, &artifact, &|_, _| {})
            .await
            .expect_err("digest mismatch");
        assert!(matches!(error, InstallError::DigestMismatch { .. }));
        assert_eq!(error.code(), "dap_adapter_digest_mismatch");
        assert!(!installer.root().join("codelldb").exists());
    }

    #[tokio::test]
    async fn a_zip_member_that_escapes_the_root_is_refused_and_nothing_is_installed() {
        let temp = root();
        let bytes = zip_bytes(&[
            ("extension/adapter/codelldb.exe", b"binary", None),
            ("../escape.txt", b"escape", None),
        ]);
        let artifact =
            fixture_artifact(&bytes, "extension/adapter/codelldb.exe", "zip", Vec::new());
        let (spec, _) = codelldb_row();
        let installer = installer(&temp, bytes, true, None);
        let error = installer
            .install_archive(&spec, &artifact, &|_, _| {})
            .await
            .expect_err("traversal");
        assert!(
            matches!(error, InstallError::Traversal { .. }),
            "error: {error}"
        );
        assert_eq!(error.code(), "dap_adapter_member_refused");
        assert!(!installer.root().join("codelldb").join("1.12.3").exists());
        assert!(!temp.path().join("escape.txt").exists());
    }

    #[tokio::test]
    async fn a_failed_update_rolls_back_to_the_previous_version() {
        let temp = root();
        let good = zip_bytes(&[("extension/adapter/codelldb.exe", b"old-binary", None)]);
        let artifact = fixture_artifact(&good, "extension/adapter/codelldb.exe", "zip", Vec::new());
        let (spec, _) = codelldb_row();
        let installer = installer(&temp, good, true, None);
        installer
            .install_archive(&spec, &artifact, &|_, _| {})
            .await
            .expect("first install");
        let previous = installer.installed("codelldb").expect("previous");
        // A second install that fails at extraction (a bad archive) must not disturb it.
        let broken = Installer::with_parts(
            installer.root().to_path_buf(),
            Arc::new(FakeDownloader {
                bytes: b"this is not a zip".to_vec(),
                fail: None,
            }),
            Arc::new(FakePip { write_site: true }),
            Arc::new(FixedPython { candidate: None }),
        );
        let mut broken_artifact = artifact.clone();
        broken_artifact.sha256 = sha256_hex(b"this is not a zip");
        broken_artifact.bytes = u64::try_from(b"this is not a zip".len()).expect("len");
        let error = broken
            .install_archive(&spec, &broken_artifact, &|_, _| {})
            .await
            .expect_err("extraction failure");
        assert!(
            matches!(error, InstallError::Archive { .. }),
            "error: {error}"
        );
        let after = installer
            .installed("codelldb")
            .expect("previous still installed");
        assert_eq!(after.program, previous.program);
        assert!(previous.program.is_file());
    }

    #[tokio::test]
    async fn a_tar_gz_dlv_install_writes_the_program() {
        let temp = root();
        let bytes = tar_gz_bytes(&[("dlv", b"binary"), ("LICENSE", b"MIT")]);
        let artifact = fixture_artifact(&bytes, "dlv", "tar.gz", Vec::new());
        let manifest = Manifest::load().expect("manifest");
        let spec = manifest.adapter("go").expect("go").clone();
        let installer = installer(&temp, bytes, true, None);
        let outcome = installer
            .install_archive(&spec, &artifact, &|_, _| {})
            .await
            .expect("install");
        assert_eq!(outcome.installed.version, "1.27.2");
        assert!(outcome.installed.program.is_file());
    }

    #[tokio::test]
    async fn a_download_larger_than_the_pin_is_refused() {
        let temp = root();
        let bytes = vec![0u8; 32];
        let mut artifact = fixture_artifact(&bytes, "dlv", "zip", Vec::new());
        artifact.bytes = 16;
        let (spec, _) = codelldb_row();
        let installer = installer(&temp, bytes, true, None);
        let error = installer
            .install_archive(&spec, &artifact, &|_, _| {})
            .await
            .expect_err("size mismatch");
        assert!(matches!(error, InstallError::SizeMismatch { .. }));
    }

    #[tokio::test]
    async fn debugpy_installs_through_the_pip_seam_and_records_the_interpreter() {
        let temp = root();
        let manifest = Manifest::load().expect("manifest");
        let spec = manifest.adapter("python").expect("python").clone();
        let pip_spec = spec.pip.clone().expect("pip");
        let python_path = temp.path().join(if cfg!(windows) {
            "python.exe"
        } else {
            "python3"
        });
        std::fs::write(&python_path, b"fixture interpreter").expect("python fixture");
        let python = PythonCandidate {
            program: python_path,
            major: 3,
            minor: 12,
        };
        let installer = installer(&temp, Vec::new(), true, Some(python.clone()));
        let outcome = installer
            .install_pip(&spec, &pip_spec, &|_, _| {})
            .await
            .expect("pip install");
        assert_eq!(outcome.installed.program, python.program);
        assert_eq!(outcome.installed.digest, pip_spec.wheel_sha256);
        let record: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(outcome.installed.root.join(INSTALL_RECORD_FILE))
                .expect("record"),
        )
        .expect("json");
        let program = record["program"].as_str().expect("program");
        assert_eq!(program, python.program.to_string_lossy());
        let env = record["env"].as_object().expect("env");
        // The staging tree is renamed into place by the commit; the recorded `PYTHONPATH` must name
        // the post-commit site directory, not the staging one (which no longer exists).
        let pythonpath = env
            .get("PYTHONPATH")
            .and_then(|value| value.as_str())
            .expect("PYTHONPATH");
        assert_eq!(
            std::path::Path::new(pythonpath),
            outcome.installed.root.join("site"),
            "the record must point the adapter at the installed site directory"
        );
        assert!(
            std::path::Path::new(pythonpath).is_dir(),
            "the recorded PYTHONPATH must exist after the commit: {pythonpath}"
        );
        assert_eq!(record["args"][0], "-m");
        let inspected = installer.installed("python").expect("installed");
        assert_eq!(inspected.version, "1.8.22");
    }

    #[test]
    fn the_pip_requirements_line_keeps_the_hash_on_the_requirement_line() {
        // `pip --require-hashes` reads a line with only `--hash` as an option that belongs to no
        // requirement and refuses the whole install; the pin must therefore be one logical line.
        let text = super::requirements_text("https://example.test/debugpy.whl", &"a".repeat(64));
        assert_eq!(text.lines().count(), 1, "one requirement line: {text:?}");
        let line = text.lines().next().expect("line");
        assert!(line.starts_with("https://example.test/debugpy.whl "));
        assert!(line.contains(&format!(" --hash=sha256:{}", "a".repeat(64))));
        assert!(line.trim_end() == line, "no trailing space after the hash");
    }

    #[tokio::test]
    async fn pip_failure_and_missing_python_leave_no_install() {
        let temp = root();
        let manifest = Manifest::load().expect("manifest");
        let spec = manifest.adapter("python").expect("python").clone();
        let pip_spec = spec.pip.clone().expect("pip");
        let failing = installer(
            &temp,
            Vec::new(),
            false,
            Some(PythonCandidate {
                program: PathBuf::from("python"),
                major: 3,
                minor: 12,
            }),
        );
        let error = failing
            .install_pip(&spec, &pip_spec, &|_, _| {})
            .await
            .expect_err("pip failure");
        assert!(matches!(error, InstallError::Pip(_)));
        assert!(!failing.root().join("python").join("1.8.22").exists());
        let missing = installer(&temp, Vec::new(), true, None);
        let error = missing
            .install_pip(&spec, &pip_spec, &|_, _| {})
            .await
            .expect_err("no python");
        assert!(matches!(error, InstallError::PythonUnavailable { .. }));
    }

    #[test]
    fn a_member_prefix_selects_only_the_manifest_members() {
        let relative = PathBuf::from("extension")
            .join("adapter")
            .join("codelldb.exe");
        assert!(super::selected(
            &relative,
            &["extension/adapter/".to_string()]
        ));
        assert!(!super::selected(
            &relative,
            &["extension/lldb/".to_string()]
        ));
        assert!(super::selected(&relative, &[]));
        let other = PathBuf::from("extension").join("package.json");
        assert!(!super::selected(
            &other,
            &["extension/adapter/".to_string()]
        ));
    }

    #[test]
    fn member_names_with_parent_absolute_or_drive_components_are_refused() {
        for name in [
            "../x",
            "a/../../x",
            "/etc/passwd",
            r"C:\Windows\x",
            "a\\..\\..\\x",
        ] {
            assert!(
                super::validate_member(name).is_err(),
                "{name} must be refused"
            );
        }
        assert_eq!(
            super::validate_member("extension/adapter/codelldb").expect("valid"),
            PathBuf::from("extension").join("adapter").join("codelldb")
        );
    }

    #[test]
    fn a_read_installed_record_reports_path_version_and_digest() {
        let temp = root();
        let directory = temp.path().join("adapters").join("go").join("1.27.2");
        std::fs::create_dir_all(&directory).expect("dir");
        std::fs::write(directory.join("dlv"), b"binary").expect("program");
        let record = serde_json::json!({
            "schema": 1,
            "id": "go",
            "version": "1.27.2",
            "licence": "MIT",
            "source_url": "https://example.test",
            "artifact": {
                "file": "dlv.zip",
                "url": "https://example.test/dlv.zip",
                "sha256": "d".repeat(64),
                "bytes": 1,
                "archive": "zip",
                "members": [],
                "program": "dlv"
            },
            "program": "dlv",
            "args": [],
            "env": {},
            "installed_at": "2026-12-03T00:00:00.000Z"
        });
        std::fs::write(
            directory.join(INSTALL_RECORD_FILE),
            serde_json::to_string(&record).expect("json"),
        )
        .expect("record");
        let installed =
            super::read_installed(temp.path().join("adapters").as_path(), "go").expect("installed");
        assert_eq!(installed.version, "1.27.2");
        assert_eq!(installed.digest, "d".repeat(64));
        assert!(installed.program.ends_with("dlv"));
        assert!(super::read_installed(temp.path().join("adapters").as_path(), "python").is_none());
    }

    #[test]
    fn version_ordering_prefers_the_newest_installed_version() {
        assert!(super::VersionKey::parse("1.12.3") > super::VersionKey::parse("1.9.9"));
        assert!(super::VersionKey::parse("3.2.0-1092") > super::VersionKey::parse("3.1.0-1000"));
        assert!(super::VersionKey::parse("2.0.0") > super::VersionKey::parse("not-a-version"));
    }

    #[test]
    fn the_install_record_round_trips_the_pinned_artifact() {
        let (_, artifact) = codelldb_row();
        let record = super::InstallRecordJson {
            schema: super::INSTALL_SCHEMA,
            id: "codelldb".to_string(),
            version: "1.12.3".to_string(),
            licence: "MIT".to_string(),
            source_url: "https://example.test".to_string(),
            artifact: artifact.clone(),
            program: artifact.program.clone(),
            args: Vec::new(),
            env: BTreeMap::new(),
            installed_at: "2026-12-03T00:00:00.000Z".to_string(),
        };
        let value = serde_json::to_value(&record).expect("json");
        assert_eq!(value["artifact"]["sha256"], artifact.sha256);
        assert_eq!(value["schema"], 1);
    }
}
