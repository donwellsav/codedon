//! Child-process creation helpers shared by every codedon crate.
//!
//! GUI-launched engines must never flash a console window on Windows. Every production spawn —
//! jobs, Git, language servers, debug adapters, agents, tools, sidecars — goes through one of these
//! helpers. Tests that intentionally spawn a console are not product code and are unaffected.

/// `CREATE_NO_WINDOW` from the Windows process-creation flags.
#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Hide the console window for a `std::process::Command`.
#[cfg(windows)]
pub fn hide_console(command: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    command.creation_flags(CREATE_NO_WINDOW);
}

/// Hide the console window for a `std::process::Command` (non-Windows no-op).
#[cfg(not(windows))]
pub fn hide_console(_command: &mut std::process::Command) {}

/// Hide the console window for a `tokio::process::Command`.
#[cfg(windows)]
pub fn hide_console_tokio(command: &mut tokio::process::Command) {
    use std::os::windows::process::CommandExt;
    command.as_std_mut().creation_flags(CREATE_NO_WINDOW);
}

/// Hide the console window for a `tokio::process::Command` (non-Windows no-op).
#[cfg(not(windows))]
pub fn hide_console_tokio(_command: &mut tokio::process::Command) {}
