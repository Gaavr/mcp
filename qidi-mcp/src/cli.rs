use std::process::ExitCode;

use clap::Parser;

/// Command-line surface for the `qidic` executable.
#[derive(Debug, Parser)]
#[command(
    name = "qidic",
    version,
    about = "Read-only QIDI printer status and local profile inspection"
)]
pub struct Cli {}

/// Run the parsed command-line interface.
pub fn run() -> ExitCode {
    let _cli = Cli::parse();
    ExitCode::SUCCESS
}
