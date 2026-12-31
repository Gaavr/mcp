use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};

use crate::config::ConfigFile;
use crate::model::{Error, PrinterStatus};
use crate::moonraker::MoonrakerClient;

const DEFAULT_CONFIG_PATH: &str = "qidic.toml";

/// Command-line surface for the `qidic` executable.
#[derive(Debug, Parser)]
#[command(
    name = "qidic",
    version,
    about = "Read-only QIDI printer status and local profile inspection"
)]
pub struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Print the configured printer status.
    Status(StatusArgs),
}

#[derive(Debug, clap::Args)]
struct StatusArgs {
    /// Path to the local TOML configuration file.
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Output format.
    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    format: OutputFormat,

    /// Shortcut for `--format json`.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum OutputFormat {
    Text,
    Json,
}

/// Run the parsed command-line interface.
pub fn run() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Status(args)) => run_status(args),
        None => ExitCode::SUCCESS,
    }
}

fn run_status(args: StatusArgs) -> ExitCode {
    match status_output(&args) {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("Error [{}]: {error}", error.kind());
            ExitCode::from(1)
        }
    }
}

fn status_output(args: &StatusArgs) -> Result<String, Error> {
    let path = args
        .config
        .clone()
        .or_else(|| std::env::var_os("QIDIC_CONFIG").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(DEFAULT_CONFIG_PATH));
    let printer = ConfigFile::new(path).printer()?;
    let client = MoonrakerClient::new(&printer)?;
    let status = client.status()?;

    let format = if args.json {
        OutputFormat::Json
    } else {
        args.format
    };
    match format {
        OutputFormat::Text => Ok(render_status_text(&status)),
        OutputFormat::Json => serde_json::to_string_pretty(&status).map_err(|_| Error::Internal {
            message: "could not serialize printer status".to_string(),
        }),
    }
}

fn render_status_text(status: &PrinterStatus) -> String {
    let readiness = match status.readiness {
        crate::model::Readiness::Ready => "ready",
        crate::model::Readiness::Starting => "starting",
        crate::model::Readiness::Disconnected => "disconnected",
        crate::model::Readiness::Unknown => "unknown",
    };
    let progress = match status.progress {
        Some(value) => format!("{}%", format_number(value * 100.0)),
        None => "unavailable".to_string(),
    };
    format!(
        "Readiness: {readiness}\nProgress: {progress}\nNozzle temperature: {}\nBed temperature: {}\nChamber temperature: {}",
        format_temperature(status.nozzle_temperature),
        format_temperature(status.bed_temperature),
        format_temperature(status.chamber_temperature),
    )
}

fn format_temperature(value: Option<f64>) -> String {
    match value {
        Some(value) => format!("{} C", format_number(value)),
        None => "unavailable".to_string(),
    }
}

fn format_number(value: f64) -> String {
    let formatted = format!("{value:.2}");
    let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}
