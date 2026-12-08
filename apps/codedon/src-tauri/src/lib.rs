//! The codedon shell library.
//!
//! `apps/codedon/src-tauri` is the **only** OS-facing layer in the product (architecture §9.4):
//! the window, menus, dialogs, clipboard, notifications, deep links, autostart and — the reason
//! this crate exists at all — the engine client, which holds the bearer token and is the only
//! thing that can restart `codedond`. The webview never sees the token (research §10.4).
//!
//! Layers (research §10.1 / §10.2):
//!
//! | module | role |
//! | --- | --- |
//! | [`engine`] | data-dir discovery, `engine.json`/`engine.token`, the HTTP/SSE client, the restart supervisor |
//! | [`commands`] | thin typed proxies — one per allowlisted command; no domain rules |
//! | [`menu`] | the role-based native menu model rendered by `tauri::menu`; events become `UiAction`s |
//! | [`platform`] | the Rust-only plugin wiring (dialog/notification/clipboard/deep-link/opener/autostart) |
//! | [`error`] | the one error envelope every command returns |
//!
//! The integration tests under `tests/` prove the supervisor state machine against a real child
//! process, the token boundary, and the command allowlist (`AppManifest::commands` +
//! `capabilities/main.json` + `tauri::command_metadata!` all agree).

#![forbid(missing_docs)]
// `clippy 1.99` promotes `result_large_err` under `-D warnings`. `ShellError` carries the engine's
// optional `details` value (~128 bytes), and every command proxy returns it; boxing each result
// would change the generated command surface for no caller benefit. The envelope is deliberate.
#![allow(clippy::result_large_err)]

pub mod app;
pub mod commands;
pub mod crash;
pub mod dap_adapters;
pub mod engine;
pub mod error;
pub mod menu;
pub mod no_window;
pub mod paths;
pub mod platform;
pub mod runtime;
pub mod smoke;
pub mod terminal;
pub mod update;
