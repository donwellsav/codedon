//! The `codedon` binary: argument handling, the Tauri builder, and the exit code.
//!
//! All product logic is in the library ([`codedon_shell`]) so it can be tested without a window.

// A Windows GUI subsystem in release builds (no console window), but a console in debug so
// `cargo run` and the launch smoke can print their report. This is the standard Tauri shape.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    std::process::exit(codedon_shell::app::main());
}
