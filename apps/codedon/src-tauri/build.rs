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

    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(allowlist::COMMAND_ALLOWLIST)),
    )
    .expect("failed to run tauri-build");
}
