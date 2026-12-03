//! Build script: the machine-enforced command allowlist (research E41/E50).
//!
//! `tauri_build::AppManifest::commands(&[...])` autogenerates one permission pair per app command
//! (`allow-<command>`, `deny-<command>`), and `capabilities/main.json` grants exactly those pairs.
//! A command that is missing from this list is therefore **not callable from the webview**, and
//! `removeUnusedCommands` prunes anything no capability references. The list is the same constant
//! the registry test checks against `tauri::command_metadata!`, so there is one source of truth.
//!
//! The list lives in `src/commands/allowlist.rs` and is included here so `build.rs` and the test see
//! the identical array without a second copy. (The file cannot carry `//!` module docs because
//! `include!` rejects inner attributes; its documentation lives here and in
//! `src/commands/mod.rs`.)

use std::path::Path;

// The allowlist module is `include!`d at module scope so its item is usable here and in the library.
#[allow(dead_code)]
mod allowlist {
    include!("src/commands/allowlist.rs");
}

fn main() {
    // Commands are declared in a plain module so the test target can use it too.
    let registry = Path::new("src/commands/allowlist.rs");
    println!("cargo:rerun-if-changed={}", registry.display());
    println!("cargo:rerun-if-changed=tauri.conf.json");
    println!("cargo:rerun-if-changed=capabilities/main.json");

    // Phase B6: stamp the git commit into `AppInfo.commit` (About). A packaged build without a
    // repository reports `unknown` honestly; `CODEDON_BUILD_COMMIT` overrides both.
    println!("cargo:rerun-if-changed=../../../.git/HEAD");
    let commit = std::env::var("CODEDON_BUILD_COMMIT")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            std::process::Command::new("git")
                .args(["rev-parse", "--short", "HEAD"])
                .current_dir(Path::new(".."))
                .output()
                .ok()
                .filter(|output| output.status.success())
                .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
                .filter(|value| !value.is_empty())
        })
        .unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=CODEDON_BUILD_COMMIT={commit}");

    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(allowlist::COMMAND_ALLOWLIST)),
    )
    .expect("failed to run tauri-build");
}
