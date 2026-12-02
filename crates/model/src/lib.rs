//! # codedon-model
//!
//! The vocabulary crate (§3.2 rule 1): ids, path algebra, workspace/file/diff types and the
//! session/receipt types, with **no IO, no formatting and no product policy**. Every other
//! first-party crate may depend on it; it depends on no other workspace crate, ever.
//!
//! At scaffold step 1 this crate is a skeleton. The id and path types, and the serde derives
//! allowed to this crate, arrive in step 2.

/// Prefix of every workspace identifier in the codedon wire model (§3.3, `ids`).
pub const WORKSPACE_ID_PREFIX: &str = "ws-";

/// The semantic version of this crate, as compiled.
#[must_use]
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::{WORKSPACE_ID_PREFIX, crate_version};

    #[test]
    fn workspace_ids_use_the_documented_prefix() {
        assert_eq!(WORKSPACE_ID_PREFIX, "ws-");
    }

    #[test]
    fn crate_version_is_not_empty() {
        assert!(!crate_version().is_empty());
    }
}
