// Adapted from Orca (MIT), native/orca-terminal-host, commit bea9cdd3be.
// Copyright (c) 2026 Lovecast Inc. See LICENSES/orca-MIT.txt.
//! `codedon-terminald` — a persistent out-of-process PTY daemon.
//!
//! This is codedon's adaptation of Orca's `native/orca-terminal-host` (MIT). Upstream shipped
//! the daemon as a single binary crate; the module split below is upstream's, and this library
//! target exists so the daemon (`codedon-terminald`) and the operator client
//! (`codedon-terminal`) share exactly one implementation of the endpoint, framing and protocol
//! code instead of drifting copies.
//!
//! What the modules do:
//!
//! - [`cli`] — daemon argument parsing and the platform default data paths.
//! - [`emulator`] — headless `alacritty_terminal` emulator per session (snapshots, scrollback,
//!   modes, OSC 7/8, rehydrate/frame-restore sequences).
//! - [`endpoint`] — `0o600` Unix domain socket / Windows named pipe listener, atomic endpoint
//!   claim, token and pid-record files.
//! - [`framing`] — NDJSON control lines and the `binary-v1` stream framing.
//! - [`handover`] — Unix `SCM_RIGHTS` live-PTY transfer between daemons.
//! - [`process_inspect`] — foreground process / child detection per platform.
//! - [`protocol`] — wire types and version.
//! - [`server`] — authenticated IPC server, session registry, RPC dispatch, bounded streams.
//! - [`session`] — PTY spawn/adopt, output pump, backpressure, resize and pause gates.

pub mod cli;
pub mod emulator;
pub mod endpoint;
pub mod framing;
pub mod handover;
pub mod macos_login_watch;
pub mod process_inspect;
pub mod protocol;
pub mod server;
pub mod session;
pub mod spawn_admission;

/// Linux incarnation evidence for the pid record: `/proc/self/stat` starttime tick and the
/// kernel boot id, so a reattaching supervisor can tell a recycled pid from the real daemon.
#[cfg(target_os = "linux")]
pub fn read_linux_incarnation_evidence() -> (Option<String>, Option<String>) {
    let start_ticks = std::fs::read_to_string("/proc/self/stat")
        .ok()
        .and_then(|stat| {
            let after_comm = stat.rsplit_once(')')?.1;
            // Field 22 (starttime) is index 19 (0-based) in the whitespace-separated fields after ')'.
            after_comm
                .split_whitespace()
                .nth(19)
                .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                .map(str::to_string)
        });
    let boot_id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    (start_ticks, boot_id)
}

#[cfg(not(target_os = "linux"))]
pub fn read_linux_incarnation_evidence() -> (Option<String>, Option<String>) {
    (None, None)
}

/// The systemd user-scope unit name the daemon was launched under, for upstream's
/// --fresh-daemon-scope pid-record fact. Only meaningful on Linux; None elsewhere.
#[cfg(target_os = "linux")]
pub fn read_linux_cgroup_scope_unit() -> Option<String> {
    let contents = std::fs::read_to_string("/proc/self/cgroup").ok()?;
    for line in contents.lines() {
        let last = line.rsplit('/').next()?.trim();
        if last.starts_with("codedon-terminald-") && last.ends_with(".scope") {
            return Some(last.to_string());
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
pub fn read_linux_cgroup_scope_unit() -> Option<String> {
    None
}
