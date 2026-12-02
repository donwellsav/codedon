//! Configuration gates that the dev-profile tests cannot observe directly.
//!
//! `panic = "unwind"` only matters in the **release** profile, so the integration gate cannot
//! trigger the difference by running the debug binary. This test pins the decision instead: the
//! workspace release profile must not contain `panic = "abort"`, because with `abort` a panicking
//! handler kills the daemon and `CatchPanicLayer` cannot answer with the error envelope
//! (architecture E8, research §4.6 — measured cost +412,160 B / 41 %).

use std::path::PathBuf;

fn workspace_manifest() -> String {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_dir
        .parent()
        .expect("crates/")
        .parent()
        .expect("repository root");
    std::fs::read_to_string(root.join("Cargo.toml")).expect("read the workspace manifest")
}

/// The text of one `[profile.<name>]` section.
///
/// A section header must sit at the start of a line: `[profile.release]` also appears inside a
/// comment above the real section, and matching that would read the wrong text.
fn profile_section<'a>(manifest: &'a str, name: &str) -> &'a str {
    let header = format!("[profile.{name}]");
    let start = manifest
        .lines()
        .scan(0_usize, |offset, line| {
            let line_start = *offset;
            *offset += line.len() + 1;
            Some((line_start, line))
        })
        .find(|(_, line)| line.trim_end() == header)
        .map(|(line_start, _)| line_start)
        .unwrap_or_else(|| panic!("the workspace manifest has no {header} section"));
    let after = &manifest[start..];
    let end = after.find("\n[profile.").unwrap_or(after.len());
    &after[..end]
}

#[test]
fn the_release_profile_keeps_panics_unwindable() {
    let manifest = workspace_manifest();
    let release = profile_section(&manifest, "release");
    assert!(
        !release.contains("panic = \"abort\""),
        "the release profile must not use panic = abort: a handler panic would kill the daemon \
         and every in-flight turn (architecture E8)"
    );
    assert!(
        release.contains("panic = \"unwind\""),
        "the release profile must state panic = unwind explicitly, so the decision is visible"
    );
    // The rest of the §3.4 profile is unchanged.
    for expected in ["lto = \"fat\"", "codegen-units = 1", "strip = \"symbols\""] {
        assert!(
            release.contains(expected),
            "release profile lost {expected}"
        );
    }
}

#[test]
fn the_engine_depends_only_on_the_lower_crates() {
    // §3.2: the engine consumes codedon-model, codedon-api, codedon-storage, codedon-core and (from
    // scaffold step 8) the two feature crates it is the composition root for; it never depends on
    // the crates that are still unbuilt. `tools/check_dag.py` enforces the full graph; this is the
    // local tripwire for the engine's own manifest.
    let manifest =
        std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
            .expect("read the engine manifest");
    assert!(manifest.contains("codedon-api"));
    assert!(manifest.contains("codedon-model"));
    assert!(manifest.contains("codedon-storage"));
    assert!(manifest.contains("codedon-core"));
    // Scaffold step 8: the composition root is the only crate that may depend on these.
    assert!(manifest.contains("codedon-index"));
    assert!(manifest.contains("codedon-lsp"));
    // Scaffold step 10 hand-off: the engine is the composition root for the agent stack, the
    // receipts store, the MCP mount and the terminal proxy.
    assert!(manifest.contains("codedon-agents"));
    assert!(manifest.contains("codedon-receipt"));
    assert!(manifest.contains("codedon-mcp"));
    assert!(manifest.contains("codedon-terminal"));
    // Crates that must never exist as upward dependencies of the engine.
    assert!(!manifest.contains("codedon-config"));
    assert!(!manifest.contains("codedon-platform"));
}
