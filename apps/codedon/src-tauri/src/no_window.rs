//! Windows console-window suppression for the shell's child processes.
//!
//! The shell is a GUI process. A child started without `CREATE_NO_WINDOW` can flash a cmd window
//! (engine, crash monitor, pip/python probes, taskkill). Every production spawn uses these helpers.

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
