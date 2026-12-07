//! # codedond
//!
//! The codedon **engine daemon** (scaffold steps 3–4): a loopback `HTTP/1.1 + JSON` server that
//! owns the `/v1` API, a bearer-token authentication boundary, the process lifecycle, single-instance
//! exclusion for one data directory, and (from step 4) the one SQLite database that data directory
//! holds.
//!
//! The engine exists as an out-of-process daemon because agents, jobs, terminal sessions and the
//! index must outlive a window (`docs/rebuild-core-architecture.md` §2.2, P1). Step 3 built the
//! transport/lifecycle skeleton; step 4 gives it durable storage through `codedon-storage`. The
//! workspace/file/event routes still arrive in steps 5–6. What exists is everything later steps
//! stand on:
//!
//! | area | module |
//! | --- | --- |
//! | data-dir resolution (`%LOCALAPPDATA%`, `~/Library/Application Support`, `CODEDON_DATA_DIR`) | [`data_dir`] |
//! | single instance (`engine.lock`, kernel-released, second engine exits 20) | [`lock`] |
//! | discovery file (`engine.json` incl. `schema.db_user_version`, atomic write, removed on clean shutdown) | [`record`] |
//! | bearer token (32 random bytes hex, `0600` on Unix, constant-time compare) | [`token`] |
//! | bounded JSON logs (`engine.log`, 16 MiB × 5) | [`logging`] |
//! | the router, middleware order and handlers | [`http`] |
//! | the graceful-shutdown sequence (incl. storage flush → checkpoint → clean marker) | [`serve`] |
//! | the blocking HTTP client shared by the CLI and the integration gate | [`client`] |
//! | `serve` / `status` / `stop` / `doctor` with honest exit codes | [`cli`], [`doctor`] |
//!
//! ## Storage (scaffold step 4)
//!
//! `codedond` depends on `codedon-storage`; it never talks to SQLite directly. The engine opens
//! storage **after** the single-instance lock (which is also the single-writer lease) and
//! **before** `engine.json`, so a client that reads the record can trust its schema version. On
//! shutdown it flushes the write-behind queue, checkpoints and truncates the WAL, writes the
//! clean-shutdown marker, removes the record and releases the lock **last**.
//!
//! The `CODE` printed in a fatal-startup line (`db_from_newer_version`, `db_migration_modified`,
//! `data_dir_not_local`, …) is the storage crate's stable code.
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
//! - No workspaces/files/settings/secrets yet: the DB schema exists, the domain endpoints do not.
//! - No SSE, event ring or watcher: step 5.
//! - No UI/Tauri code: step 6 and `apps/codedon/`.

#![forbid(missing_docs)]
// `clippy 1.99` promotes `result_large_err` under `-D warnings`. `ServiceError` carries the LSP
// error (with its diagnostic text) and boxing it would ripple through every route handler; the
// allowance is recorded here rather than hiding it per function.
#![allow(clippy::result_large_err)]

pub mod agents;
pub mod attention;
pub mod b3;
pub mod b5;
pub mod b8;
pub mod cli;
pub mod client;
pub mod computer;
pub mod config;
pub mod dap;
pub mod data_dir;
pub mod debug_lens;
pub mod doctor;
pub mod documents;
pub mod egress;
pub mod error;
pub mod file_ops;
/// Gap phase remote jobs & branches (schema revision 31): the durable `git fetch|pull|push` jobs
/// and the settle-time scrub/classify/audit hook.
pub mod git_jobs;
/// Schema revision 25: the offline Help catalog (static assets under `docs/help/`, embedded at
/// compile time; the route handlers are in [`http::help`]).
pub mod help;
pub mod http;
#[cfg(feature = "library")]
pub mod library;
pub mod lock;
pub mod logging;
pub mod receipts;
pub mod record;
pub mod replace;
/// Gap phase reposcrap (schema revision 28): the native `add` → `scan` → `extract` → `refresh`
/// repository-scraper pipeline plus search/context/list/report. No Python worker is shipped; this
/// is the native replacement the B1b index phase named as its remaining gap.
pub mod reposcrap;
pub mod scrapbook_report;
pub mod serve;
pub mod services;
/// The `codedond terminal` operator/agent CLI group: direct-daemon session verbs plus the
/// engine-recorded `rename`/`focus` presentation pair. See [`terminal_cli`] (and
/// `docs/gaps-terminal-cli.md`) for the discovery, environment and exit-code contract.
pub mod terminal_cli;
pub mod token;
pub mod verification;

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
