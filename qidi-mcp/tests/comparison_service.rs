use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use qidi_mcp::cli::{OutputFormat, ProfilesCompareInput, profiles_compare_entry};
use qidi_mcp::comparison::{
    ComparisonService, LocalComparisonService, ProfileComparison, handle_comparison,
};
use qidi_mcp::config::PrinterConfig;
use qidi_mcp::mcp::{ComparisonToolOutcome, profiles_compare_tool_entry};
use qidi_mcp::model::{
    ComparisonRequest, ComparisonResult, ComparisonSummary, DifferenceEntry, DifferenceSide,
    DifferenceState, Error, PresetKind, PresetOrigin, PresetReference, PresetSummary,
    PrinterStatus, ProfileSelector, Readiness, Slicer,
};
use qidi_mcp::profiles::EffectivePreset;
use qidi_mcp::services::{
    Composition, PrinterClient, PrinterClientFactory, PrinterCollaborators, PrinterStatusObserver,
};
use serde_json::{Value, json};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "qidi-mcp-comparison-service-{label}-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temp directory");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_json(path: &Path, value: &Value) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create fixture directory");
    }
    fs::write(path, value.to_string()).expect("write fixture");
}

struct Fixtures {
    config_path: PathBuf,
}

fn write_fixtures(dir: &Path, printer_section: &str) -> Fixtures {
    let qidi_root = dir.join("synthetic-qidi-user");
    let orca_root = dir.join("synthetic-orca-user");

    write_json(
        &qidi_root.join("process/Base.json"),
        &json!({
            "type": "process",
            "name": "Base",
            "from": "User",
            "instantiation": "false",
            "speed": 100,
            "layer": { "height": 0.2, "width": 0.4 }
        }),
    );
    write_json(
        &qidi_root.join("process/Left.json"),
        &json!({
            "type": "process",
            "name": "Left",
            "from": "User",
            "inherits": "Base",
            "instantiation": "true",
            "layer": { "height": 0.3 }
        }),
    );
    write_json(
        &qidi_root.join("process/Broken.json"),
        &json!({
            "type": "process",
            "name": "Broken",
            "from": "User",
            "inherits": "Missing Parent",
            "instantiation": "true",
            "speed": 100
        }),
    );
    write_json(
        &orca_root.join("process/Right.json"),
        &json!({
            "type": "process",
            "name": "Right",
            "from": "User",
            "instantiation": "true",
            "speed": 200,
            "layer": { "height": 0.3, "width": 0.5 },
            "added": null
        }),
    );

    let config_path = dir.join("config.toml");
    let contents = format!(
        "{printer_section}\n[profiles]\nqidi_studio_roots = [\"{}\"]\norca_slicer_roots = [\"{}\"]\n",
        qidi_root.display(),
        orca_root.display()
    );
    fs::write(&config_path, contents).expect("write synthetic configuration");

    Fixtures { config_path }
}

fn selector(
    slicer: Slicer,
    kind: PresetKind,
    origin: Option<PresetOrigin>,
    id: &str,
) -> ProfileSelector {
    ProfileSelector {
        slicer,
        kind,
        origin,
        id: id.to_string(),
    }
}

fn left_right_request() -> ComparisonRequest {
    ComparisonRequest {
        left: selector(
            Slicer::QidiStudio,
            PresetKind::Process,
            Some(PresetOrigin::User),
            "process/Left",
        ),
        right: selector(
            Slicer::OrcaSlicer,
            PresetKind::Process,
            Some(PresetOrigin::User),
            "process/Right",
        ),
    }
}

fn request_json(request: &ComparisonRequest) -> Value {
    serde_json::to_value(request).expect("serialize request")
}

struct RecordingFactory {
    created: Arc<AtomicUsize>,
    status_calls: Arc<AtomicUsize>,
}

impl RecordingFactory {
    fn new(created: Arc<AtomicUsize>, status_calls: Arc<AtomicUsize>) -> Self {
        Self {
            created,
            status_calls,
        }
    }
}

struct FakePrinterClient {
    status_calls: Arc<AtomicUsize>,
}

impl PrinterClient for FakePrinterClient {
    fn status(&self) -> Result<PrinterStatus, Error> {
        self.status_calls.fetch_add(1, Ordering::SeqCst);
        Ok(PrinterStatus {
            readiness: Readiness::Ready,
            progress: Some(0.0),
            nozzle_temperature: Some(210.0),
            bed_temperature: Some(60.0),
            chamber_temperature: None,
        })
    }
}

impl PrinterClientFactory for RecordingFactory {
    fn create(&self, _config: &PrinterConfig) -> Result<Arc<dyn PrinterClient>, Error> {
        self.created.fetch_add(1, Ordering::SeqCst);
        Ok(Arc::new(FakePrinterClient {
            status_calls: Arc::clone(&self.status_calls),
        }))
    }
}

struct RecordingObserver {
    observed: Arc<AtomicUsize>,
}

impl PrinterStatusObserver for RecordingObserver {
    fn observe(&self, _result: &Result<PrinterStatus, Error>) {
        self.observed.fetch_add(1, Ordering::SeqCst);
    }
}

fn recording_collaborators() -> (
    PrinterCollaborators,
    Arc<AtomicUsize>,
    Arc<AtomicUsize>,
    Arc<AtomicUsize>,
) {
    let created = Arc::new(AtomicUsize::new(0));
    let status_calls = Arc::new(AtomicUsize::new(0));
    let observed = Arc::new(AtomicUsize::new(0));
    let collaborators = PrinterCollaborators::new(
        RecordingFactory::new(Arc::clone(&created), Arc::clone(&status_calls)),
        RecordingObserver {
            observed: Arc::clone(&observed),
        },
    );
    (collaborators, created, status_calls, observed)
}

#[test]
fn pure_comparison_service_consumes_resolved_presets_only() {
    let left = EffectivePreset {
        summary: PresetSummary {
            slicer: Slicer::QidiStudio,
            kind: PresetKind::Process,
            origin: PresetOrigin::User,
            id: "process/Left".to_string(),
            name: "Left".to_string(),
        },
        values: json!({
            "speed": 100,
            "layer": { "height": 0.2, "width": 0.4 },
            "empty_text": ""
        }),
    };
    let right = EffectivePreset {
        summary: PresetSummary {
            slicer: Slicer::OrcaSlicer,
            kind: PresetKind::Process,
            origin: PresetOrigin::Bundled,
            id: "Vendor/process/Right".to_string(),
            name: "Right".to_string(),
        },
        values: json!({
            "speed": 200,
            "layer": { "height": 0.2, "width": 0.4 },
            "empty_text": "",
            "added": null
        }),
    };

    let service = ComparisonService;
    let result = service.compare_effective(&left, &right);

    assert_eq!(
        result.left,
        PresetReference {
            slicer: Slicer::QidiStudio,
            kind: PresetKind::Process,
            origin: PresetOrigin::User,
            id: "process/Left".to_string(),
            name: "Left".to_string(),
            slicer_version: None,
        }
    );
    assert_eq!(
        result.right,
        PresetReference {
            slicer: Slicer::OrcaSlicer,
            kind: PresetKind::Process,
            origin: PresetOrigin::Bundled,
            id: "Vendor/process/Right".to_string(),
            name: "Right".to_string(),
            slicer_version: None,
        }
    );
    assert_eq!(
        result.summary,
        ComparisonSummary {
            difference_count: 2
        }
    );
    assert!(result.diagnostics.is_empty());
    assert_eq!(
        result.differences,
        vec![
            DifferenceEntry {
                path: vec!["added".to_string()],
                left: DifferenceSide {
                    state: DifferenceState::Missing,
                    value: Value::Null,
                },
                right: DifferenceSide {
                    state: DifferenceState::Null,
                    value: Value::Null,
                },
            },
            DifferenceEntry {
                path: vec!["speed".to_string()],
                left: DifferenceSide {
                    state: DifferenceState::Value,
                    value: json!(100),
                },
                right: DifferenceSide {
                    state: DifferenceState::Value,
                    value: json!(200),
                },
            },
        ]
    );

    let identical = service.compare_effective(&left, &left);
    assert!(identical.differences.is_empty());
    assert_eq!(identical.summary.difference_count, 0);
}

#[test]
fn local_service_resolves_effective_values_from_profile_configuration() {
    let dir = TempDir::new("local");
    let fixtures = write_fixtures(dir.path(), "");
    let service = LocalComparisonService::from_config_path(&fixtures.config_path);
    let request = left_right_request();

    let result = handle_comparison(&service, &request).expect("comparison succeeds");

    assert_eq!(result.left.name, "Left");
    assert_eq!(result.left.origin, PresetOrigin::User);
    assert_eq!(result.right.name, "Right");
    assert_eq!(result.right.origin, PresetOrigin::User);
    assert_eq!(
        result
            .differences
            .iter()
            .map(|difference| difference.path.join("."))
            .collect::<Vec<_>>(),
        vec!["added", "layer.width", "speed"]
    );
    assert_eq!(result.differences[0].left.state, DifferenceState::Missing);
    assert_eq!(result.differences[0].right.state, DifferenceState::Null);
    assert_eq!(
        result.differences[1].left,
        DifferenceSide {
            state: DifferenceState::Value,
            value: json!(0.4),
        }
    );
    assert_eq!(
        result.differences[1].right,
        DifferenceSide {
            state: DifferenceState::Value,
            value: json!(0.5),
        }
    );
    assert_eq!(result.summary.difference_count, 3);
    assert!(result.diagnostics.is_empty());
}

#[test]
fn comparison_errors_identify_side_and_relative_preset_without_absolute_paths() {
    let dir = TempDir::new("errors");
    let fixtures = write_fixtures(dir.path(), "");
    let service = LocalComparisonService::from_config_path(&fixtures.config_path);

    let broken = ComparisonRequest {
        left: selector(
            Slicer::QidiStudio,
            PresetKind::Process,
            Some(PresetOrigin::User),
            "process/Broken",
        ),
        right: left_right_request().right,
    };
    let error = service
        .compare(&broken)
        .expect_err("broken inheritance chain must fail");
    assert!(matches!(&error, Error::Preset { .. }));
    assert!(
        error
            .message()
            .contains("left preset [qidi_studio process process/Broken]")
    );
    assert!(error.message().contains("missing parent"));
    assert!(!error.message().contains(&dir.path().display().to_string()));

    let absolute_selector = dir.path().join("not/a/profile").display().to_string();
    let unknown = ComparisonRequest {
        left: selector(
            Slicer::QidiStudio,
            PresetKind::Process,
            None,
            &absolute_selector,
        ),
        right: left_right_request().right,
    };
    let error = service
        .compare(&unknown)
        .expect_err("unknown selection must fail");
    assert!(matches!(&error, Error::Preset { .. }));
    assert!(
        error
            .message()
            .contains("left preset selection: unknown profile selection")
    );
    assert!(!error.message().contains(&absolute_selector));
    assert!(!error.message().contains(&dir.path().display().to_string()));
}

#[test]
fn composition_seam_defers_printer_collaborators_for_comparison() {
    let dir = TempDir::new("composition");
    let fixtures = write_fixtures(
        dir.path(),
        "[printer]\nbase_url = \"ftp://invalid-printer\"\n",
    );
    let (collaborators, created, status_calls, observed) = recording_collaborators();
    let composition = Composition::with_collaborators(fixtures.config_path.clone(), collaborators);

    let service = composition.comparison_service();
    let services = composition.services();
    assert_eq!(created.load(Ordering::SeqCst), 0);
    assert_eq!(status_calls.load(Ordering::SeqCst), 0);
    assert_eq!(observed.load(Ordering::SeqCst), 0);

    let request = left_right_request();
    let from_service = service.compare(&request).expect("comparison succeeds");
    let from_services = services
        .profiles_compare(&request)
        .expect("comparison succeeds through services");
    assert_eq!(from_service, from_services);
    assert_eq!(created.load(Ordering::SeqCst), 0);
    assert_eq!(status_calls.load(Ordering::SeqCst), 0);
    assert_eq!(observed.load(Ordering::SeqCst), 0);

    let status_error = services
        .printer_status()
        .expect_err("invalid printer section fails independently");
    assert!(matches!(status_error, Error::InvalidPrinterConfig { .. }));
    assert_eq!(created.load(Ordering::SeqCst), 0);
    assert_eq!(observed.load(Ordering::SeqCst), 0);
}

#[test]
fn composition_seam_injects_printer_factory_and_observer_for_status() {
    let dir = TempDir::new("status");
    let fixtures = write_fixtures(
        dir.path(),
        "[printer]\nbase_url = \"http://127.0.0.1:1\"\ntimeout_ms = 50\n",
    );
    let (collaborators, created, status_calls, observed) = recording_collaborators();
    let composition = Composition::with_collaborators(fixtures.config_path.clone(), collaborators);

    let services = composition.services();
    assert_eq!(created.load(Ordering::SeqCst), 0);
    assert_eq!(observed.load(Ordering::SeqCst), 0);

    let status = services.printer_status().expect("injected client status");
    assert_eq!(status.readiness, Readiness::Ready);
    assert_eq!(status.nozzle_temperature, Some(210.0));
    assert_eq!(created.load(Ordering::SeqCst), 1);
    assert_eq!(status_calls.load(Ordering::SeqCst), 1);
    assert_eq!(observed.load(Ordering::SeqCst), 1);
}

#[test]
fn cli_in_process_entry_uses_shared_handler_and_buffers() {
    let dir = TempDir::new("cli");
    let fixtures = write_fixtures(dir.path(), "");
    let request = left_right_request();
    let (collaborators, created, status_calls, observed) = recording_collaborators();

    let input = ProfilesCompareInput {
        config_path: fixtures.config_path.clone(),
        request: request.clone(),
        format: OutputFormat::Json,
    };
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let exit = profiles_compare_entry(&input, collaborators, &mut stdout, &mut stderr);
    assert_eq!(exit, ExitCode::SUCCESS);
    assert!(
        stderr.is_empty(),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&stderr)
    );
    assert_eq!(created.load(Ordering::SeqCst), 0);
    assert_eq!(status_calls.load(Ordering::SeqCst), 0);
    assert_eq!(observed.load(Ordering::SeqCst), 0);

    let decoded: ComparisonResult = serde_json::from_slice(&stdout).expect("decode CLI JSON");
    let service = LocalComparisonService::from_config_path(&fixtures.config_path);
    let expected = service.compare(&request).expect("service comparison");
    assert_eq!(decoded, expected);

    let mut text_out = Vec::new();
    let mut text_err = Vec::new();
    let text_exit = profiles_compare_entry(
        &ProfilesCompareInput {
            config_path: fixtures.config_path.clone(),
            request: request.clone(),
            format: OutputFormat::Text,
        },
        PrinterCollaborators::production(),
        &mut text_out,
        &mut text_err,
    );
    assert_eq!(text_exit, ExitCode::SUCCESS);
    assert!(text_err.is_empty());
    let text = String::from_utf8(text_out).expect("utf-8 text output");
    assert!(text.contains("Left: QIDI Studio process user: Left [process/Left]"));
    assert!(text.contains("Right: OrcaSlicer process user: Right [process/Right]"));
    assert!(text.contains("Differences: 3"));
    assert!(text.contains("added: <missing> -> null"));
    assert!(text.contains("layer.width: 0.4 -> 0.5"));
    assert!(text.contains("speed: 100 -> 200"));
    assert!(!text.contains(&dir.path().display().to_string()));

    let mut fail_out = Vec::new();
    let mut fail_err = Vec::new();
    let fail_exit = profiles_compare_entry(
        &ProfilesCompareInput {
            config_path: fixtures.config_path.clone(),
            request: ComparisonRequest {
                left: selector(
                    Slicer::QidiStudio,
                    PresetKind::Process,
                    Some(PresetOrigin::User),
                    "process/Broken",
                ),
                right: request.right,
            },
            format: OutputFormat::Text,
        },
        PrinterCollaborators::production(),
        &mut fail_out,
        &mut fail_err,
    );
    assert_ne!(fail_exit, ExitCode::SUCCESS);
    assert!(fail_out.is_empty());
    let stderr = String::from_utf8(fail_err).expect("utf-8 error output");
    assert!(stderr.contains("Error [preset]:"));
    assert!(stderr.contains("left preset [qidi_studio process process/Broken]"));
    assert!(!stderr.contains(&dir.path().display().to_string()));
}

#[test]
fn mcp_in_process_entry_matches_cli_and_rejects_extra_locations() {
    let dir = TempDir::new("mcp");
    let fixtures = write_fixtures(dir.path(), "");
    let request = left_right_request();
    let (collaborators, created, status_calls, observed) = recording_collaborators();
    let input = request_json(&request);

    let mut cli_out = Vec::new();
    let mut cli_err = Vec::new();
    let cli_exit = profiles_compare_entry(
        &ProfilesCompareInput {
            config_path: fixtures.config_path.clone(),
            request: request.clone(),
            format: OutputFormat::Json,
        },
        PrinterCollaborators::production(),
        &mut cli_out,
        &mut cli_err,
    );
    assert_eq!(cli_exit, ExitCode::SUCCESS);
    assert!(cli_err.is_empty());
    let cli_result: ComparisonResult = serde_json::from_slice(&cli_out).expect("CLI JSON");

    let mut mcp_out = Vec::new();
    let outcome =
        profiles_compare_tool_entry(&input, &fixtures.config_path, collaborators, &mut mcp_out)
            .expect("MCP entry serializes payload");
    let ComparisonToolOutcome::Comparison(mcp_result) = outcome else {
        panic!("expected comparison outcome");
    };
    assert_eq!(mcp_result, cli_result);
    let payload: Value = serde_json::from_slice(&mcp_out).expect("MCP payload JSON");
    assert_eq!(
        payload,
        serde_json::to_value(&cli_result).expect("serialized CLI result")
    );
    assert!(!String::from_utf8_lossy(&mcp_out).contains(&dir.path().display().to_string()));
    assert_eq!(created.load(Ordering::SeqCst), 0);
    assert_eq!(status_calls.load(Ordering::SeqCst), 0);
    assert_eq!(observed.load(Ordering::SeqCst), 0);

    let mut rejected_out = Vec::new();
    let (collaborators, created, status_calls, observed) = recording_collaborators();
    let rejected_input = json!({
        "left": input["left"],
        "right": input["right"],
        "root": "/private/synthetic/root"
    });
    let missing_config = dir.path().join("missing-config.toml");
    let outcome = profiles_compare_tool_entry(
        &rejected_input,
        &missing_config,
        collaborators,
        &mut rejected_out,
    )
    .expect("rejected request still serializes payload");
    let ComparisonToolOutcome::Error(error) = outcome else {
        panic!("extra location must be rejected");
    };
    assert!(matches!(error, Error::Preset { .. }));
    assert!(error.message().contains("invalid comparison request"));
    let rejected_text = String::from_utf8_lossy(&rejected_out);
    assert!(!rejected_text.contains("/private/synthetic/root"));
    assert!(!rejected_text.contains(&dir.path().display().to_string()));
    assert_eq!(created.load(Ordering::SeqCst), 0);
    assert_eq!(status_calls.load(Ordering::SeqCst), 0);
    assert_eq!(observed.load(Ordering::SeqCst), 0);

    let mut error_out = Vec::new();
    let broken_input = json!({
        "left": {
            "slicer": "qidi_studio",
            "kind": "process",
            "origin": "user",
            "id": "process/Broken"
        },
        "right": input["right"]
    });
    let outcome = profiles_compare_tool_entry(
        &broken_input,
        &fixtures.config_path,
        PrinterCollaborators::production(),
        &mut error_out,
    )
    .expect("broken comparison still serializes error payload");
    let ComparisonToolOutcome::Error(error) = outcome else {
        panic!("broken chain must produce an error outcome");
    };
    assert!(
        error
            .message()
            .contains("left preset [qidi_studio process process/Broken]")
    );
    assert!(!error.message().contains(&dir.path().display().to_string()));
    let error_payload: Value = serde_json::from_slice(&error_out).expect("error payload JSON");
    assert_eq!(error_payload["kind"], json!("preset"));
    assert!(!String::from_utf8_lossy(&error_out).contains(&dir.path().display().to_string()));
}
