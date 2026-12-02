//! MCP server machinery any app may share: JSON-RPC 2.0 over stdio (newline-delimited), the
//! lifecycle in both protocol eras, the tools, resources, prompts and completion methods, tool
//! schemas with the check of a call's arguments against them, and the content blocks tools reply
//! with (text, images).
//!
//! An app implements [`Tools`]: what its tools are, how each one runs, its instructions, and the
//! resources, resource templates and prompts it serves, if any. [`Server`] speaks the protocol
//! around them and tells a client at `initialize` (legacy) or `server/discover` (modern) only what
//! the app serves. Nothing here knows any app's design, engine or renderer.
//!
//! Two eras are served from one process: the stateless **2026-07-28** revision (per-request
//! `params._meta`, `server/discover`, `resultType` and cache hints, `-32022` on an unsupported
//! version) and the **legacy** `initialize` handshake (`2025-06-18` and earlier). Era selection is
//! per request; a request without modern metadata is served as legacy.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod content;
mod schema;
mod server;

pub use content::{Contents, base64, image_result, text_result};
pub use schema::{Effect, check_arguments, object, string, tool};
pub use server::{
    CACHE_TTL_MS, CLIENT_CAPABILITIES_META, Incoming, Info, MODERN_VERSION, Options, PROTOCOL_VERSION, PROTOCOL_VERSION_META,
    Reference, SERVER_INFO_META, SUPPORTED_VERSIONS, Server, Tools, UNSUPPORTED_VERSION_CODE, read_message, response,
};

#[cfg(test)]
mod tests;
