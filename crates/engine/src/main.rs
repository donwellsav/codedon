//! `codedond` — the codedon engine daemon binary.
//!
//! All behaviour lives in the `codedond` library ([`codedond::cli`]); this file only parses the
//! command line and turns the returned [`codedond::ExitCode`] into a process exit code.

use clap::Parser;

fn main() -> std::process::ExitCode {
    let cli = codedond::cli::Cli::parse();
    let code = codedond::cli::run(cli);
    let numeric = u8::try_from(code.as_i32()).unwrap_or(1);
    std::process::ExitCode::from(numeric)
}
