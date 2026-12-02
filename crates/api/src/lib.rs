//! # codedon-api
//!
//! The `/v1` wire contracts: request/response/event types, the typed client, the error-code
//! vocabulary and the version handshake (§3.3). It is the single source of the wire and the
//! origin of the generated TypeScript bindings; it contains no business logic.
//!
//! Dependency direction (§3.2): `codedon-api → codedon-model` only. A client crate must never
//! link the server, so `codedon-api` may not depend on `codedon-core`, and the DAG gate
//! (`tools/check_dag.py`) rejects that edge.
//!
//! At scaffold step 1 this crate is a skeleton; the `/v1` types for `health`, `workspaces`,
//! `files` and `events` arrive in step 2.

/// The `/v1` wire-contract major version implemented by this crate.
pub const CONTRACT_VERSION: &str = "v1";

/// Prefix shared by every workspace identifier on the wire, taken from the vocabulary crate.
#[must_use]
pub fn workspace_id_prefix() -> &'static str {
    codedon_model::WORKSPACE_ID_PREFIX
}

#[cfg(test)]
mod tests {
    use super::{CONTRACT_VERSION, workspace_id_prefix};

    #[test]
    fn the_wire_contract_starts_at_v1() {
        assert_eq!(CONTRACT_VERSION, "v1");
    }

    #[test]
    fn the_api_uses_the_model_vocabulary() {
        assert_eq!(workspace_id_prefix(), "ws-");
    }
}
