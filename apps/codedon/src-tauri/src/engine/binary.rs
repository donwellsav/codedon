//! Engine-binary discovery and the spawn command line.
//!
//! The shell owns the engine process (architecture §2.2): it starts `codedond` with an explicit
//! `--data-dir`, because the shell (not the daemon) decides which database the window is looking at.
//!
//! Candidate order, first existing file wins:
//!
//! 1. an explicit path (`--engine-bin`, or `CODEDON_ENGINE_BIN`) — the test/dev override;
//! 2. a **sibling** of the app executable (`codedond[.exe]`) — how a packaged app ships the daemon
//!    inside its bundle (`Contents/MacOS/` on macOS next to the app binary, `resources/` for the
//!    NSIS layout added at step 12);
//! 3. the **dev build** of the workspace (`<repo>/target/{debug,release}/codedond[.exe]`), resolved
//!    from `CARGO_MANIFEST_DIR` at compile time: this is the `cargo run` / `tauri dev` path.
//!
//! `PATH` is deliberately **not** searched. Blindly executing the first `codedond` on `PATH` is a
//! hijack vector on a developer machine (a malicious `codedond.exe` in a project-local PATH entry),
//! and the product always ships the binary next to the app.

use std::path::{Path, PathBuf};

use super::EngineError;

/// The engine executable plus any leading arguments the shell must pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineProgram {
    /// The executable path.
    pub program: PathBuf,
    /// Arguments that come **before** the shell's own (`serve --data-dir …`). The test double uses
    /// this to re-execute the test binary as a fake engine.
    pub leading_args: Vec<String>,
}

impl EngineProgram {
    /// A program with no leading arguments.
    #[must_use]
    pub fn new(program: PathBuf) -> Self {
        Self {
            program,
            leading_args: Vec::new(),
        }
    }

    /// Add a leading argument.
    #[must_use]
    pub fn with_leading_arg(mut self, argument: impl Into<String>) -> Self {
        self.leading_args.push(argument.into());
        self
    }

    /// The full argument vector for starting a serving engine on `data_dir`.
    ///
    /// `serve` is the engine's explicit subcommand (it is also the default); `--data-dir` is passed
    /// as two arguments so a path with spaces needs no quoting rules.
    #[must_use]
    pub fn serve_args(&self, data_dir: &Path) -> Vec<String> {
        let mut args = self.leading_args.clone();
        args.push("serve".to_string());
        args.push("--data-dir".to_string());
        args.push(data_dir.to_string_lossy().to_string());
        args
    }
}

/// Discover the engine program.
///
/// `explicit` comes from `--engine-bin`; `CODEDON_ENGINE_BIN` is read when it is absent.
pub fn discover(explicit: Option<PathBuf>) -> Result<EngineProgram, EngineError> {
    let from_env = std::env::var_os("CODEDON_ENGINE_BIN").map(PathBuf::from);
    let explicit = explicit.or(from_env);
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let dev_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    discover_in(explicit, exe_dir.as_deref(), dev_root)
}

/// The injectable discovery used by [`discover`] and the tests.
pub fn discover_in(
    explicit: Option<PathBuf>,
    exe_dir: Option<&Path>,
    manifest_dir: &Path,
) -> Result<EngineProgram, EngineError> {
    // An explicit binary is authoritative: if the operator (or a test) names one, silently falling
    // back to a discovered build would run a different engine than the one they asked for.
    if let Some(path) = explicit {
        if path.is_file() {
            return Ok(EngineProgram::new(path));
        }
        return Err(EngineError::BinaryNotFound {
            message: format!(
                "the requested engine binary does not exist: {}",
                path.display()
            ),
        });
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    let file_name = format!("codedond{}", std::env::consts::EXE_SUFFIX);
    if let Some(dir) = exe_dir {
        // Sibling of the app binary (packaged app: Contents/MacOS on macOS, the install dir on
        // Windows).
        candidates.push(dir.join(&file_name));
        // macOS app bundle: Resources/ is a second packaged location.
        candidates.push(dir.join("..").join("Resources").join(&file_name));
    }
    // Dev build of this workspace: apps/codedon/src-tauri -> <repo>/target/<profile>/.
    for profile in ["debug", "release"] {
        candidates.push(
            manifest_dir
                .join("..")
                .join("..")
                .join("..")
                .join("target")
                .join(profile)
                .join(&file_name),
        );
    }

    let searched = candidates
        .iter()
        .map(|path| path.to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join("\n  ");

    for candidate in candidates {
        if candidate.is_file() {
            return Ok(EngineProgram::new(candidate));
        }
    }
    Err(EngineError::BinaryNotFound {
        message: format!(
            "searched (set CODEDON_ENGINE_BIN or --engine-bin to override):\n  {searched}"
        ),
    })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{EngineProgram, discover_in};

    #[test]
    fn an_explicit_path_wins_and_produces_the_serve_arguments() {
        let temp = tempfile::tempdir().expect("tempdir");
        let engine = temp
            .path()
            .join(format!("codedond{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&engine, b"stub").expect("write");
        let program = discover_in(Some(engine.clone()), None, temp.path()).expect("discover");
        assert_eq!(program.program, engine);
        let args = program.serve_args(Path::new("/data dir"));
        assert_eq!(
            args,
            vec![
                "serve".to_string(),
                "--data-dir".to_string(),
                "/data dir".to_string()
            ]
        );
    }

    #[test]
    fn a_sibling_engine_is_found() {
        let temp = tempfile::tempdir().expect("tempdir");
        let engine = temp
            .path()
            .join(format!("codedond{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&engine, b"stub").expect("write");
        let program = discover_in(None, Some(temp.path()), temp.path()).expect("discover");
        assert_eq!(program.program, engine);
    }

    #[test]
    fn leading_arguments_come_before_serve() {
        let program = EngineProgram::new(PathBuf::from("helper")).with_leading_arg("--exact");
        assert_eq!(
            program.serve_args(Path::new("/data")),
            vec![
                "--exact".to_string(),
                "serve".to_string(),
                "--data-dir".to_string(),
                "/data".to_string()
            ]
        );
    }

    #[test]
    fn discovery_failure_names_every_candidate() {
        let temp = tempfile::tempdir().expect("tempdir");
        let error = discover_in(None, Some(temp.path()), temp.path()).expect_err("must fail");
        let message = format!("{error}");
        assert!(message.contains("searched"), "{message}");
        assert!(message.contains("CODEDON_ENGINE_BIN"), "{message}");
    }
}
