//! # codedon-dap
//!
//! The first-party Debug Adapter Protocol client (phase B4). It owns:
//!
//! | module | contents |
//! | --- | --- |
//! | [`types`] | the DAP envelope and the ~40 messages/objects this product uses, written against the pinned 1.71.x specification snapshot |
//! | [`frame`] | frame encode/decode on top of the shared `codedon-lsp::jsonrpc` `Content-Length` layer |
//! | [`transport`] | stdio and **loopback-only** TCP, with the `dlv` listen-line handshake, on top of the step-8 argv-only process guard |
//! | [`detect`] | the five-adapter registry (debugpy, lldb-dap, codelldb, dlv, netcoredbg): detected, never bundled |
//! | [`install`] | the **managed-install** record the shell installer writes; the engine reads it |
//! | [`session`] | the session machine: handshake order, deadlines, stop generation, correlation, reverse requests, breakpoints, paging, output |
//! | [`ansi`] | the defensive ANSI stripper (no new dependency) |
//! | [`config`] | launch/attach configuration validation and `${…}` substitution |
//!
//! **No new third-party crate** is added by this crate (research §10, §12.1): the frame layer, the
//! process guard and the detection helpers are reused from `codedon-lsp`; everything else is
//! first-party.
//!
//! # What this crate is not
//!
//! It is **not** JSON-RPC: DAP messages are `{seq, type: "request"|"response"|"event", …}`, there is
//! no notification kind, and the correlation key is the adapter's `request_seq` (our `seq`). Only
//! `read_frame`/`write_frame`/`FramingError` are shared with the LSP layer — exactly what the
//! step-8 record (E81) intended.
//!
//! It also never touches a terminal or an HTTP route: the engine answers reverse `runInTerminal`
//! requests through `codedon-terminal` and maps the typed results onto `/v1/dap/*`.

#![forbid(missing_docs)]

pub mod ansi;
pub mod config;
pub mod detect;
pub mod frame;
pub mod install;
pub mod session;
pub mod transport;
pub mod types;

pub use types::PROTOCOL_SPEC;

/// The DAP protocol metadata pinned with the crate (research §4.1). A bump is a reviewed change:
/// the specification has no `$id`, so the changelog version plus this snapshot hash *is* the
/// version identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DapProtocolMeta {
    /// The specification version this crate is written against (`1.71`).
    pub spec: &'static str,
    /// SHA-256 of the downloaded `debugAdapterProtocol.json` snapshot.
    pub schema_sha256: &'static str,
    /// How many definitions that snapshot contains.
    pub definitions: usize,
    /// Where the snapshot came from.
    pub source: &'static str,
}

/// The pinned protocol metadata (also exposed on `GET /v1/dap/adapters`).
pub const PROTOCOL_META: DapProtocolMeta = DapProtocolMeta {
    spec: PROTOCOL_SPEC,
    schema_sha256: "ff8ae4c6cfd588a050e9346c35fd104748a27ef4518d1c3268529ca6f8ff5818",
    definitions: 192,
    source: "https://raw.githubusercontent.com/microsoft/debug-adapter-protocol/gh-pages/debugAdapterProtocol.json",
};

/// Lowercase hex SHA-256 of a byte slice. Used by the opt-in schema test to prove the file it was
/// handed is the snapshot this crate pins.
#[must_use]
pub fn schema_sha256_of(bytes: Vec<u8>) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(&bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}
