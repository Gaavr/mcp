use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};

use crate::box_status::BoxStatus;
use crate::comparison::handle_comparison;
use crate::doctor::{DoctorReport, DoctorSection, DoctorStatus, diagnose};
use crate::mcp::serve_stdio;
use crate::model::{
    ComparisonRequest, ComparisonResult, DifferenceSide, DifferenceState, Error, PresetKind,
    PresetOrigin, PrinterStatus, ProfileList, ProfileSelector, Slicer,
};
use crate::services::{Composition, PrinterCollaborators, Services};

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
    /// Print the configured printer's QIDI Box telemetry.
    Box(StatusArgs),
    /// Inspect local slicer profiles without connecting to a printer.
    Profiles(ProfilesArgs),
    /// Report offline configuration diagnostics without contacting a printer.
    Doctor(DoctorArgs),
    /// Serve the read-only MCP interface over stdio.
    Serve(ServeArgs),
}

#[derive(Debug, clap::Args)]
struct DoctorArgs {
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

#[derive(Debug, clap::Args)]
struct ServeArgs {
    /// Path to the local TOML configuration file.
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,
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

#[derive(Debug, clap::Args)]
struct ProfilesArgs {
    #[command(subcommand)]
    command: ProfilesCommand,
}

#[derive(Debug, Subcommand)]
enum ProfilesCommand {
    /// List selectable local profiles for both supported slicers.
    List(ProfileListArgs),
    /// Compare two explicitly selected local presets offline.
    Compare(ProfileCompareArgs),
}

#[derive(Debug, clap::Args)]
struct ProfileListArgs {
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

#[derive(Debug, clap::Args)]
struct ProfileCompareArgs {
    /// Path to the local TOML configuration file.
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Output format.
    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    format: OutputFormat,

    /// Shortcut for `--format json`.
    #[arg(long)]
    json: bool,

    /// Slicer of the left preset.
    #[arg(long, value_enum, value_name = "SLICER")]
    left_slicer: CliSlicer,

    /// Preset kind of the left preset.
    #[arg(long, value_enum, value_name = "KIND")]
    left_kind: CliPresetKind,

    /// Optional origin of the left preset.
    #[arg(long, value_enum, value_name = "ORIGIN")]
    left_origin: Option<CliPresetOrigin>,

    /// Relative identity of the left preset.
    #[arg(long, value_name = "ID")]
    left_id: String,

    /// Slicer of the right preset.
    #[arg(long, value_enum, value_name = "SLICER")]
    right_slicer: CliSlicer,

    /// Preset kind of the right preset.
    #[arg(long, value_enum, value_name = "KIND")]
    right_kind: CliPresetKind,

    /// Optional origin of the right preset.
    #[arg(long, value_enum, value_name = "ORIGIN")]
    right_origin: Option<CliPresetOrigin>,

    /// Relative identity of the right preset.
    #[arg(long, value_name = "ID")]
    right_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum CliSlicer {
    #[value(name = "qidi_studio", alias = "qidi-studio")]
    QidiStudio,
    #[value(name = "orca_slicer", alias = "orca-slicer")]
    OrcaSlicer,
}

impl CliSlicer {
    fn model(self) -> Slicer {
        match self {
            Self::QidiStudio => Slicer::QidiStudio,
            Self::OrcaSlicer => Slicer::OrcaSlicer,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum CliPresetKind {
    Machine,
    Process,
    Filament,
}

impl CliPresetKind {
    fn model(self) -> PresetKind {
        match self {
            Self::Machine => PresetKind::Machine,
            Self::Process => PresetKind::Process,
            Self::Filament => PresetKind::Filament,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum CliPresetOrigin {
    Bundled,
    User,
}

impl CliPresetOrigin {
    fn model(self) -> PresetOrigin {
        match self {
            Self::Bundled => PresetOrigin::Bundled,
            Self::User => PresetOrigin::User,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OutputFormat {
    Text,
    Json,
}

/// Protocol input for the in-process `qidic profiles compare` entry point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfilesCompareInput {
    pub config_path: PathBuf,
    pub request: ComparisonRequest,
    pub format: OutputFormat,
}

/// Protocol input for the in-process `qidic doctor` entry point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorInput {
    pub config_path: PathBuf,
    pub format: OutputFormat,
}

impl From<&DoctorInput> for DoctorInput {
    fn from(input: &DoctorInput) -> Self {
        input.clone()
    }
}

/// Run the parsed command-line interface.
pub fn run() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Status(args)) => run_status(args),
        Some(Command::Box(args)) => run_box(args),
        Some(Command::Profiles(args)) => match args.command {
            ProfilesCommand::List(args) => run_profiles_list(args),
            ProfilesCommand::Compare(args) => run_profiles_compare(args),
        },
        Some(Command::Doctor(args)) => run_doctor(args),
        Some(Command::Serve(args)) => run_serve(args),
        None => ExitCode::SUCCESS,
    }
}

fn run_serve(args: ServeArgs) -> ExitCode {
    let services = Services::local(config_path(args.config));
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(_) => {
            eprintln!("Error [internal]: could not start async runtime");
            return ExitCode::from(1);
        }
    };

    eprintln!("qidic: serving MCP over stdio");
    match runtime.block_on(serve_stdio(services)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error [internal]: {error}");
            ExitCode::from(1)
        }
    }
}

fn run_doctor(args: DoctorArgs) -> ExitCode {
    let input = DoctorInput {
        config_path: config_path(args.config),
        format: output_format(args.format, args.json),
    };
    let stdout = std::io::stdout();
    let stderr = std::io::stderr();
    let mut stdout = stdout.lock();
    let mut stderr = stderr.lock();
    doctor_entry(input, &mut stdout, &mut stderr)
}

/// In-process CLI entry point for `qidic doctor`.
///
/// Accepts the resolved configuration path and output format plus separate
/// output writers instead of reading process arguments or standard streams.
pub fn doctor_entry(
    input: impl Into<DoctorInput>,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> ExitCode {
    let input = input.into();
    let report = diagnose(input.config_path);
    let rendered = match input.format {
        OutputFormat::Text => format!("{}\n", render_doctor_text(&report)),
        OutputFormat::Json => match serde_json::to_string_pretty(&report) {
            Ok(json) => format!("{json}\n"),
            Err(_) => {
                let _ = writeln!(
                    stderr,
                    "Error [internal]: could not serialize doctor report"
                );
                let _ = stderr.flush();
                return ExitCode::from(1);
            }
        },
    };
    if stdout
        .write_all(rendered.as_bytes())
        .and_then(|_| stdout.flush())
        .is_err()
    {
        let _ = writeln!(stderr, "Error [internal]: could not write doctor output");
        let _ = stderr.flush();
        return ExitCode::from(1);
    }
    if report.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn render_doctor_text(report: &DoctorReport) -> String {
    format!(
        "Status: {}\nPrinter: {}\nProfiles: {}",
        doctor_status_label(report.status),
        doctor_section_text(&report.sections.printer),
        doctor_section_text(&report.sections.profiles),
    )
}

fn doctor_status_label(status: DoctorStatus) -> &'static str {
    match status {
        DoctorStatus::Ok => "ok",
        DoctorStatus::Error => "error",
    }
}

fn doctor_section_text(section: &DoctorSection) -> String {
    match section.status {
        DoctorStatus::Ok => "ok".to_string(),
        DoctorStatus::Error => format!(
            "error [{}]: {}",
            section.error_kind.as_deref().unwrap_or("internal"),
            section.message.as_deref().unwrap_or("")
        ),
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
    let services = Services::local(config_path(args.config.clone()));
    let status = services.printer_status()?;

    match output_format(args.format, args.json) {
        OutputFormat::Text => Ok(render_status_text(&status)),
        OutputFormat::Json => serde_json::to_string_pretty(&status).map_err(|_| Error::Internal {
            message: "could not serialize printer status".to_string(),
        }),
    }
}

fn run_box(args: StatusArgs) -> ExitCode {
    match box_output(&args) {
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

fn box_output(args: &StatusArgs) -> Result<String, Error> {
    let services = Services::local(config_path(args.config.clone()));
    let status = services.box_status()?;

    match output_format(args.format, args.json) {
        OutputFormat::Text => Ok(render_box_text(&status)),
        OutputFormat::Json => serde_json::to_string_pretty(&status).map_err(|_| Error::Internal {
            message: "could not serialize box status".to_string(),
        }),
    }
}

fn render_box_text(status: &BoxStatus) -> String {
    let mut lines = Vec::new();
    lines.push(format!("Available: {}", status.available));
    lines.push(format!(
        "Loaded slot: {}",
        format_optional_number(status.loaded_slot)
    ));
    lines.push(format!(
        "Auto refill: {}",
        format_auto_refill(status.auto_refill.as_deref())
    ));
    lines.push(format!("Boxes: {}", status.boxes.len()));

    for box_info in &status.boxes {
        lines.push(format!(
            "Box {}: {}",
            box_info.index,
            box_online_label(box_info.online)
        ));
        lines.push(format!(
            "  Temperature: {}",
            format_temperature(box_info.temperature)
        ));
        lines.push(format!(
            "  Humidity: {}",
            format_humidity(box_info.humidity)
        ));
        lines.push(format!("  Target: {}", format_temperature(box_info.target)));
        lines.push(format!(
            "  Dry state: {}",
            format_optional_i64(box_info.dry_state)
        ));
        for slot in &box_info.slots {
            lines.push(format!(
                "  Slot {}: inserted={} filament_inserted={} rfid_state={} from_rfid={}",
                slot.index,
                format_optional_bool(slot.inserted),
                format_optional_bool(slot.filament_inserted),
                format_optional_i64(slot.rfid_state),
                format_optional_bool(slot.from_rfid)
            ));
        }
    }

    lines.join("\n")
}

fn box_online_label(online: Option<bool>) -> &'static str {
    match online {
        Some(true) => "online",
        Some(false) => "offline",
        None => "unknown",
    }
}

fn format_auto_refill(slots: Option<&[u8]>) -> String {
    match slots {
        None => "unavailable".to_string(),
        Some([]) => "none".to_string(),
        Some(slots) => slots
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(", "),
    }
}

fn format_humidity(value: Option<f64>) -> String {
    match value {
        Some(value) => format!("{} %", format_number(value)),
        None => "unavailable".to_string(),
    }
}

fn format_optional_number(value: Option<u8>) -> String {
    match value {
        Some(value) => value.to_string(),
        None => "unavailable".to_string(),
    }
}

fn format_optional_i64(value: Option<i64>) -> String {
    match value {
        Some(value) => value.to_string(),
        None => "unavailable".to_string(),
    }
}

fn format_optional_bool(value: Option<bool>) -> String {
    match value {
        Some(value) => value.to_string(),
        None => "unavailable".to_string(),
    }
}

fn run_profiles_list(args: ProfileListArgs) -> ExitCode {
    match profiles_output(&args) {
        Ok(list) => match output_format(args.format, args.json) {
            OutputFormat::Text => {
                let text = render_profiles_text(&list);
                if !text.is_empty() {
                    println!("{text}");
                }
                let diagnostics = render_profile_diagnostics_text(&list);
                if !diagnostics.is_empty() {
                    eprintln!("{diagnostics}");
                }
                ExitCode::SUCCESS
            }
            OutputFormat::Json => match serde_json::to_string_pretty(&list) {
                Ok(json) => {
                    println!("{json}");
                    ExitCode::SUCCESS
                }
                Err(_) => {
                    eprintln!("Error [internal]: could not serialize profile listing");
                    ExitCode::from(1)
                }
            },
        },
        Err(error) => {
            eprintln!("Error [{}]: {error}", error.kind());
            ExitCode::from(1)
        }
    }
}

fn profiles_output(args: &ProfileListArgs) -> Result<ProfileList, Error> {
    Services::local(config_path(args.config.clone())).profiles_list()
}

fn run_profiles_compare(args: ProfileCompareArgs) -> ExitCode {
    let input = profiles_compare_input(args);
    profiles_compare_process(&input)
}

fn profiles_compare_input(args: ProfileCompareArgs) -> ProfilesCompareInput {
    ProfilesCompareInput {
        config_path: config_path(args.config),
        request: ComparisonRequest {
            left: compare_selector(
                args.left_slicer,
                args.left_kind,
                args.left_origin,
                args.left_id,
            ),
            right: compare_selector(
                args.right_slicer,
                args.right_kind,
                args.right_origin,
                args.right_id,
            ),
        },
        format: output_format(args.format, args.json),
    }
}

fn compare_selector(
    slicer: CliSlicer,
    kind: CliPresetKind,
    origin: Option<CliPresetOrigin>,
    id: String,
) -> ProfileSelector {
    ProfileSelector {
        slicer: slicer.model(),
        kind: kind.model(),
        origin: origin.map(CliPresetOrigin::model),
        id,
    }
}

fn config_path(configured: Option<PathBuf>) -> PathBuf {
    configured
        .or_else(|| {
            std::env::var_os("QIDIC_CONFIG")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| PathBuf::from(DEFAULT_CONFIG_PATH))
}

fn output_format(format: OutputFormat, json: bool) -> OutputFormat {
    if json { OutputFormat::Json } else { format }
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

fn render_profiles_text(list: &ProfileList) -> String {
    list.presets
        .iter()
        .map(|preset| {
            format!(
                "{} {} {}: {} [{}]",
                slicer_label(preset.slicer),
                preset_kind_label(preset.kind),
                origin_label(preset.origin),
                preset.name,
                preset.id
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn render_profile_diagnostics_text(list: &ProfileList) -> String {
    list.diagnostics
        .iter()
        .map(|diagnostic| {
            let kind = diagnostic.kind.map(preset_kind_label).unwrap_or("source");
            format!(
                "Diagnostic ({} {} {} {}): {}",
                slicer_label(diagnostic.slicer),
                kind,
                origin_label(diagnostic.origin),
                diagnostic.id,
                diagnostic.message
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn slicer_label(slicer: Slicer) -> &'static str {
    match slicer {
        Slicer::QidiStudio => "QIDI Studio",
        Slicer::OrcaSlicer => "OrcaSlicer",
    }
}

fn preset_kind_label(kind: PresetKind) -> &'static str {
    match kind {
        PresetKind::Machine => "machine",
        PresetKind::Process => "process",
        PresetKind::Filament => "filament",
    }
}

fn origin_label(origin: PresetOrigin) -> &'static str {
    match origin {
        PresetOrigin::Bundled => "bundled",
        PresetOrigin::User => "user",
    }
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

/// In-process CLI entry point for `qidic profiles compare`.
///
/// Accepts the protocol input and separate output writers instead of reading
/// process arguments or standard streams. The composition seam is used from
/// the configuration path with the supplied collaborators.
pub fn profiles_compare_entry(
    input: &ProfilesCompareInput,
    collaborators: PrinterCollaborators,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> ExitCode {
    let composition = Composition::with_collaborators(input.config_path.clone(), collaborators);
    let service = composition.comparison_service();
    match handle_comparison(&service, &input.request) {
        Ok(result) => {
            let rendered = match input.format {
                OutputFormat::Text => render_comparison_text(&result),
                OutputFormat::Json => match serde_json::to_string_pretty(&result) {
                    Ok(json) => json,
                    Err(_) => {
                        let _ = writeln!(
                            stderr,
                            "Error [internal]: could not serialize profile comparison"
                        );
                        return ExitCode::from(1);
                    }
                },
            };
            if writeln!(stdout, "{rendered}")
                .and_then(|_| stdout.flush())
                .is_err()
            {
                let _ = writeln!(
                    stderr,
                    "Error [internal]: could not write comparison output"
                );
                return ExitCode::from(1);
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            let _ = writeln!(stderr, "Error [{}]: {error}", error.kind());
            let _ = stderr.flush();
            ExitCode::from(1)
        }
    }
}

/// Production wrapper for the CLI comparison entry point.
///
/// Passes process standard streams and production printer collaborators.
pub fn profiles_compare_process(input: &ProfilesCompareInput) -> ExitCode {
    let stdout = std::io::stdout();
    let stderr = std::io::stderr();
    let mut stdout = stdout.lock();
    let mut stderr = stderr.lock();
    profiles_compare_entry(
        input,
        PrinterCollaborators::production(),
        &mut stdout,
        &mut stderr,
    )
}

fn render_comparison_text(result: &ComparisonResult) -> String {
    let mut lines = Vec::new();
    lines.push(format!(
        "Left: {} {} {}: {} [{}]",
        slicer_label(result.left.slicer),
        preset_kind_label(result.left.kind),
        origin_label(result.left.origin),
        result.left.name,
        result.left.id
    ));
    lines.push(format!(
        "Right: {} {} {}: {} [{}]",
        slicer_label(result.right.slicer),
        preset_kind_label(result.right.kind),
        origin_label(result.right.origin),
        result.right.name,
        result.right.id
    ));
    lines.push(format!("Differences: {}", result.summary.difference_count));
    for difference in &result.differences {
        let path = if difference.path.is_empty() {
            "(root)".to_string()
        } else {
            difference.path.join(".")
        };
        lines.push(format!(
            "{path}: {} -> {}",
            render_difference_side(&difference.left),
            render_difference_side(&difference.right)
        ));
    }
    for diagnostic in &result.diagnostics {
        lines.push(format!(
            "Diagnostic ({} {} {} {}): {}",
            slicer_label(diagnostic.slicer),
            preset_kind_label(diagnostic.kind),
            origin_label(diagnostic.origin),
            diagnostic.id,
            diagnostic.message
        ));
    }
    lines.join("\n")
}

fn render_difference_side(side: &DifferenceSide) -> String {
    match side.state {
        DifferenceState::Missing => "<missing>".to_string(),
        DifferenceState::Null => "null".to_string(),
        DifferenceState::EmptyString => "\"\"".to_string(),
        DifferenceState::EmptyArray => "[]".to_string(),
        DifferenceState::Value => serde_json::to_string(&side.value)
            .unwrap_or_else(|_| "<serialization-failed>".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::render_comparison_text;
    use crate::model::{
        ComparisonDiagnostic, ComparisonResult, ComparisonSummary, DifferenceEntry, DifferenceSide,
        DifferenceState, PresetKind, PresetOrigin, PresetReference, Slicer,
    };

    #[test]
    fn comparison_text_places_diagnostic_lines_after_differences() {
        let result = ComparisonResult {
            left: PresetReference {
                slicer: Slicer::QidiStudio,
                kind: PresetKind::Process,
                origin: PresetOrigin::User,
                id: "process/example-left".to_string(),
                name: "Example Left".to_string(),
                slicer_version: None,
            },
            right: PresetReference {
                slicer: Slicer::OrcaSlicer,
                kind: PresetKind::Process,
                origin: PresetOrigin::User,
                id: "process/example-right".to_string(),
                name: "Example Right".to_string(),
                slicer_version: None,
            },
            differences: vec![DifferenceEntry {
                path: vec!["layer_height".to_string()],
                left: DifferenceSide {
                    state: DifferenceState::Value,
                    value: serde_json::json!(0.2),
                },
                right: DifferenceSide {
                    state: DifferenceState::Value,
                    value: serde_json::json!(0.28),
                },
            }],
            summary: ComparisonSummary {
                difference_count: 1,
            },
            diagnostics: vec![ComparisonDiagnostic {
                slicer: Slicer::QidiStudio,
                origin: PresetOrigin::User,
                kind: PresetKind::Process,
                id: "process/example-left".to_string(),
                message: "synthetic diagnostic".to_string(),
            }],
        };

        let rendered = render_comparison_text(&result);
        let lines: Vec<&str> = rendered.lines().collect();
        assert_eq!(lines[2], "Differences: 1");
        assert_eq!(lines[3], "layer_height: 0.2 -> 0.28");
        assert_eq!(
            lines[4],
            "Diagnostic (QIDI Studio process user process/example-left): synthetic diagnostic"
        );
        assert_eq!(lines.len(), 5);
    }
}
