//! # codedon-lsp
//!
//! The engine-side **language-server client** (scaffold step 8, architecture §4.1 E5): first-party
//! `Content-Length` JSON-RPC framing shared with the future DAP client, server registry/detection,
//! a bounded client pool, cancellation with **explicit request ids**, position-encoding
//! translation, diagnostics, and the preview/apply edit-safety protocol.
//!
//! ```text
//! codedond (engine) ──► codedon-lsp ──► codedon-core      (confined fs for edit safety)
//!                            │  └───► codedon-document    (UTF-16 ↔ byte positions)
//!                            └──────► codedon-model       (paths, digests)
//! ```
//!
//! ## Why the plumbing is first-party (research E81)
//!
//! `async-lsp 0.2.4` cannot cancel an outgoing request — its socket assigns the id inside its own
//! loop and never exposes it — and it pins `lsp-types 0.95` while the payload vocabulary here is
//! `lsp-types 0.97`. The replacement is [`jsonrpc`] (framing, envelopes, ids) plus [`client`]
//! (pending map, deadlines, cancellation). The same framing serves DAP, which is why it exists once
//! rather than twice.
//!
//! ## The pieces
//!
//! | module | contents |
//! | --- | --- |
//! | [`jsonrpc`] | `Content-Length` framing (32 MiB cap, byte-at-a-time safe), request ids, envelopes |
//! | [`registry`] | the 9-server registry (data), per-server overrides, deadlines, pool bounds |
//! | [`detect`] | PATH/PATHEXT/known-directory detection, npm `.cmd` shim resolution, 3 s probe, 60 s cache |
//! | [`transport`] | argv-only spawn, scrubbed environment, Windows Job Object / Unix process group tree-kill |
//! | [`client`] | initialize/requests/notifications, `$/cancelRequest`, diagnostics, encoding translation |
//! | [`edit`] | preview (`base_sha256`, outside-root/VCS/secret refusal) and apply (stale abort, rollback) |
//! | [`pool`] | 5-per-root/5-total, LRU eviction, idle reap, status entries |
//!
//! ## What this crate deliberately does not do
//!
//! - It never writes a file the user did not preview: `workspace/applyEdit` is answered
//!   `applied:false`, and every write goes through [`edit::EditPlans`].
//! - It never bundles a server: [`detect`] finds one or reports an install hint.
//! - It never restarts a crashed server silently (architecture §2.4); the pool reports `failed` and
//!   the next explicit request (after the engine's backoff) is a new start.
//!
//! The protocol double (`codedon-fake-lsp`, `src/bin/`) is a workspace binary speaking the real
//! wire, with the misbehaviour matrix the tests need (research E92).

#![forbid(missing_docs)]
// `clippy 1.99` promotes `result_large_err` under `-D warnings`. `LspError` carries the diagnostic
// text/ids the engine's SSE rows need; boxing it would change every signature (and the error is the
// rare path). Recorded as a lint allowance rather than a silent rewrite.
#![allow(clippy::result_large_err)]

pub mod client;
pub mod configuration;
pub mod detect;
pub mod edit;
pub mod error;
pub mod features;
pub mod jsonrpc;
pub mod pool;
pub mod registry;
pub mod transport;

pub use client::{
    CLIENT_COMMAND_IDS, ClientEncoding, ClientStats, DiagnosticsEvent, InitializeOutcome,
    LspClient, OpenDocument, client_capabilities, file_uri_to_path, normalize_uri,
    path_to_file_uri, translate_json_positions,
};
pub use configuration::{Configuration, deep_merge, looks_like_section_map};
pub use detect::{Detection, DetectionSource, Detector};
pub use edit::{
    ApplyOutcome, EditPlan, EditPlans, MAX_PLAN_BYTES, PLAN_TTL, PlannedFile, RangedEdit,
    RefusedEdit,
};
pub use error::LspError;
pub use features::{
    CodeLensData, DebugPlan, InlayHintData, InlayHintEditLookup, MAX_CODE_LENSES, MAX_INLAY_HINTS,
    MAX_PULL_DIAGNOSTICS, MAX_SEMANTIC_TOKENS, MAX_WORKSPACE_SYMBOLS, PullDiagnosticData,
    PullDiagnosticsData, RUNNABLE_ALLOWED_ENV, RUNNABLE_CARGO_SUBCOMMANDS, RUNNABLE_UPDATE_ENV,
    RUST_ANALYZER_DEBUG_SINGLE, RUST_ANALYZER_RUN_SINGLE, RunnablePlan, RunnableRefusal,
    SemanticTokenData, SemanticTokenReply, SignatureData, SignatureHelpData,
    SignatureParameterData, WorkspaceSymbolData, apply_semantic_token_edits,
    code_lens_resolve_params, code_lenses_from_value, command_is_mutating, debug_plan,
    decode_semantic_token_data, decode_semantic_token_data_with_legend, decode_semantic_tokens,
    encode_semantic_tokens, inlay_hint_edits_at, inlay_hints_from_value,
    is_client_runnable_command, is_debug_command, is_runnable_command, pull_diagnostics_from_value,
    resolved_code_lens_from_value, runnable_plan, semantic_token_reply_from_value,
    semantic_tokens_from_value, signature_help_from_value, workspace_symbols_from_value,
};
pub use jsonrpc::{FramingError, MAX_FRAME_BYTES, Message, RequestId, ResponseError};
pub use pool::{LspPool, PoolDiagnostics, ServerEntry, ServerState};
pub use registry::{
    Deadlines, LspConfig, REGISTRY, ServerDescriptor, ServerOverride, descriptor,
    servers_for_language,
};
pub use transport::ServerProcess;

/// The semantic version of this crate, as compiled.
#[must_use]
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn crate_version_is_not_empty() {
        assert!(!super::crate_version().is_empty());
    }
}
