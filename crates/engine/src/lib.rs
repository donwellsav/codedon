//! # codedond
//!
//! The codedon **engine daemon** (scaffold step 3): a loopback `HTTP/1.1 + JSON` server that owns
//! the `/v1` API, a bearer-token authentication boundary, the process lifecycle, and single-instance
//! exclusion for one data directory.
//!
//! The engine exists as an out-of-process daemon because agents, jobs, terminal sessions and the
//! index must outlive a window (`docs/rebuild-core-architecture.md` §2.2, P1). This crate is the
//! transport/lifecycle skeleton only: no workspaces, files or storage yet — those arrive in
//! steps 4 and 5. What it establishes is everything later steps stand on:
//!
//! | area | module |
//! | --- | --- |
//! | data-dir resolution (`%LOCALAPPDATA%`, `~/Library/Application Support`, `CODEDON_DATA_DIR`) | [`data_dir`] |
//! | single instance (`engine.lock`, kernel-released, second engine exits 20) | [`lock`] |
//! | discovery file (`engine.json`, atomic write, removed on clean shutdown) | [`record`] |
//! | bearer token (32 random bytes hex, `0600` on Unix, constant-time compare) | [`token`] |
//! | bounded JSON logs (`engine.log`, 16 MiB × 5) | [`logging`] |
//! | the router, middleware order and handlers | [`http`] |
//! | the graceful-shutdown sequence | [`serve`] |
//! | the blocking HTTP client shared by the CLI and the integration gate | [`client`] |
//! | `serve` / `status` / `stop` / `doctor` with honest exit codes | [`cli`], [`doctor`] |
//!
//! ## The security property, stated once
//!
//! Middleware runs in this order, outside → inside, before **any** side effect:
//!
//! ```text
//! TraceLayer            request_id (uuid v7), method, path; never headers
//! CatchPanicLayer       a handler panic becomes the 500 error envelope (needs panic = unwind)
//! Host guard            Host ∈ {127.0.0.1:<port>, localhost:<port>} else 403 (DNS rebinding)
//! → protected routes (everything except GET /v1/health):
//!   token_auth          Authorization: Bearer <token>, constant-time, else 401
//!   contract header     x-codedon-contract: v1, else 426
//!   CsrfLayer           Origin/Sec-Fetch-Site policy, 403 on a foreign Origin
//!   body limit          Content-Length/total body cap 16 MiB → 413
//!   body deadline       total 30 s body deadline (not idle) → body error
//! ```
//!
//! The gate in `tests/lifecycle.rs` proves each refusal *and* that it happens before the effect:
//! the test-only `POST /v1/_test/effect` route is reachable only when `CODEDON_TEST_HOOKS=1`, and
//! every rejected request is checked for the absence of its marker file.
//!
//! ## What this crate deliberately does not do
//!
//! - No pid signalling: `stop` is `POST /v1/shutdown` with the bearer token, so there is no code
//!   path that can signal a reused pid (research §7.1 / architecture E6).
//! - No SSE, event ring, workspaces, files or SQLite: steps 5 and 4.
//! - No UI/Tauri code: step 6 and `apps/codedon/`.

#![forbid(missing_docs)]

pub mod cli;
pub mod client;
pub mod config;
pub mod data_dir;
pub mod doctor;
pub mod error;
pub mod http;
pub mod lock;
pub mod logging;
pub mod record;
pub mod serve;
pub mod token;

pub use error::{ExitCode, StartupError};
pub use record::EngineRecord;
pub use token::SecretToken;

/// The engine's own version (`codedond` package version), reported by `GET /v1/health` and
/// `codedond doctor`.
#[must_use]
pub fn engine_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// The `x-request-id` response/span header. Generated per request with UUID v7 (time-ordered).
pub const REQUEST_ID_HEADER: &str = "x-request-id";

/// The `Authorization` header name (the only token transport: never a query parameter, never a
/// cookie — research §6.3).
pub const AUTHORIZATION_HEADER: &str = "authorization";

/// The token file name inside the data directory (`engine.json` carries its absolute path).
pub const TOKEN_FILE_NAME: &str = "engine.token";

/// The lock file name inside the data directory.
pub const LOCK_FILE_NAME: &str = "engine.lock";

/// The discovery file name inside the data directory.
pub const RECORD_FILE_NAME: &str = "engine.json";
