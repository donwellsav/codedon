//! # codedon-core
//!
//! Workspace registry, confined filesystem boundary, jobs, event bus, git and tasks (§3.3).
//! Core sits below the engine and above the pool of feature crates: it may depend on
//! `codedon-model` (and, from later steps, on the other pure/feature crates), but never on
//! `codedon-api`, the engine or the UI shell.
//!
//! At scaffold step 1 this crate is a skeleton. The workspace registry, fs boundary, watcher
//! and SSE event bus arrive in step 5.

/// Returns `true` when `candidate` is shaped like a codedon workspace id (`ws-…`).
#[must_use]
pub fn is_workspace_id(candidate: &str) -> bool {
    candidate.starts_with(codedon_model::WORKSPACE_ID_PREFIX)
}

#[cfg(test)]
mod tests {
    use super::is_workspace_id;

    #[test]
    fn accepts_a_workspace_id() {
        assert!(is_workspace_id("ws-01j0example"));
    }

    #[test]
    fn rejects_a_bare_name() {
        assert!(!is_workspace_id("example"));
    }
}
