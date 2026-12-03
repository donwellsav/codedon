//! `codedon-fake-npm` — the test double for the pinned adapter install (phase B8.8).
//!
//! The engine's install route runs exactly `npm install --prefix <dir> --no-audit --no-fund
//! --save-exact <pin>`; a test that needs that argv without the network points `CODEDON_NPM` at
//! this binary. It writes what a real npm would (a package manifest and the pinned `.bin` shim),
//! records the argv it received, and fails on request:
//!
//! | env | behaviour |
//! | --- | --- |
//! | `CODEDON_FAKE_NPM_FAIL` | exit 7 and print one stderr line (the install route must report it) |
//! | `CODEDON_FAKE_NPM_SLEEP_MS` | sleep before doing anything (timeout coverage) |
//! | `CODEDON_FAKE_NPM_ARGV_FILE` | write the received argv as JSON (the matrix asserts it) |
//! | `CODEDON_FAKE_NPM_NO_BIN` | install "succeeds" but writes no `.bin` shim (post-install probe) |
//!
//! It never touches the network and never runs a package script.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if let Ok(path) = std::env::var("CODEDON_FAKE_NPM_ARGV_FILE") {
        let _ = std::fs::write(path, serde_json::to_string(&argv).unwrap_or_default());
    }
    if let Ok(millis) = std::env::var("CODEDON_FAKE_NPM_SLEEP_MS")
        && let Ok(millis) = millis.parse::<u64>()
    {
        std::thread::sleep(Duration::from_millis(millis));
    }
    if std::env::var("CODEDON_FAKE_NPM_FAIL").is_ok() {
        eprintln!("npm ERR! code E404 (fake npm: forced failure)");
        return ExitCode::from(7);
    }
    let Some(prefix) = flag_value(&argv, "--prefix") else {
        eprintln!("fake npm: no --prefix in {argv:?}");
        return ExitCode::from(2);
    };
    let Some(pin) = argv.last() else {
        eprintln!("fake npm: no package pin in {argv:?}");
        return ExitCode::from(2);
    };
    if let Err(error) = install(Path::new(&prefix), pin) {
        eprintln!("fake npm: {error}");
        return ExitCode::from(1);
    }
    println!("added 1 package (fake npm) from {pin}");
    ExitCode::SUCCESS
}

fn flag_value<'a>(argv: &'a [String], flag: &str) -> Option<&'a str> {
    let at = argv.iter().position(|value| value == flag)?;
    argv.get(at + 1).map(String::as_str)
}

fn install(prefix: &Path, pin: &str) -> std::io::Result<()> {
    let bin_dir = prefix.join("node_modules").join(".bin");
    std::fs::create_dir_all(&bin_dir)?;
    let name = pin.rsplit('@').next().unwrap_or("adapter").to_string();
    // The pin is `@scope/name@version`: the package name is everything before the last `@`.
    let package_name = pin
        .rsplit_once('@')
        .map(|(head, _version)| head)
        .unwrap_or(pin)
        .to_string();
    let manifest = serde_json::json!({
        "name": "codedon-acp-tools",
        "private": true,
        "dependencies": { package_name.clone(): pin.rsplit('@').next().unwrap_or("0.0.0") },
        "fake": true,
        "requested": pin,
    });
    std::fs::write(
        prefix.join("package.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    if std::env::var("CODEDON_FAKE_NPM_NO_BIN").is_ok() {
        return Ok(());
    }
    // A real npm writes one shim per declared bin. The install route probes for exactly the
    // pinned binary name, so write the documented ones.
    let bins: Vec<String> = if pin.contains("claude-code") {
        vec!["claude-code-acp".to_string()]
    } else if pin.contains("codex") {
        vec!["codex-acp".to_string()]
    } else {
        vec![name]
    };
    for bin in bins {
        if cfg!(windows) {
            let shim: PathBuf = bin_dir.join(format!("{bin}.cmd"));
            std::fs::write(&shim, "@echo off\r\necho fake-acp 0.16.2\r\n")?;
        } else {
            let shim: PathBuf = bin_dir.join(&bin);
            std::fs::write(&shim, "#!/bin/sh\necho fake-acp 0.16.2\n")?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                let mut permissions = std::fs::metadata(&shim)?.permissions();
                permissions.set_mode(0o755);
                std::fs::set_permissions(&shim, permissions)?;
            }
        }
    }
    Ok(())
}
