use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use qidi_mcp::config::ConfigFile;

fn repo_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(relative)
}

fn qidic() -> Command {
    Command::new(env!("CARGO_BIN_EXE_qidic"))
}

fn canonical_prose(text: &str) -> String {
    let mut normalized = String::new();
    let mut pending_space = false;
    for character in text.chars() {
        if character.is_ascii_alphanumeric() {
            if pending_space && !normalized.is_empty() {
                normalized.push(' ');
            }
            normalized.push(character.to_ascii_lowercase());
            pending_space = false;
        } else {
            pending_space = true;
        }
    }
    normalized
}

fn assert_prose_contains(document: &str, document_name: &str, needle: &str) {
    let document = canonical_prose(document);
    let needle = canonical_prose(needle);
    assert!(
        document.contains(&needle),
        "{document_name} missing prose contract {needle:?}"
    );
}

fn fenced_blocks(document: &str, language: &str) -> Vec<String> {
    let marker = format!("```{language}\n");
    let mut blocks = Vec::new();
    let mut remaining = document;
    while let Some(start) = remaining.find(&marker) {
        let after = &remaining[start + marker.len()..];
        let Some(end) = after.find("\n```") else {
            panic!("unterminated {language} block in documentation");
        };
        blocks.push(after[..end].to_string());
        remaining = &after[end + 4..];
    }
    blocks
}

fn documented_comparison_text(document: &str) -> String {
    fenced_blocks(document, "text")
        .into_iter()
        .find(|block| block.starts_with("Left: "))
        .expect("documented comparison text output block")
}

fn documented_comparison_json(document: &str) -> serde_json::Value {
    fenced_blocks(document, "json")
        .into_iter()
        .filter_map(|block| serde_json::from_str::<serde_json::Value>(&block).ok())
        .find(|value| value.get("differences").is_some() && value.get("summary").is_some())
        .expect("documented comparison JSON output block")
}

#[test]
fn example_config_loads_both_sections() {
    let config = ConfigFile::new(repo_path("examples/qidic.toml"));
    let loaded = config.load();

    let printer = loaded.printer.expect("valid example printer config");
    assert_eq!(printer.base_url(), "http://192.0.2.10:7125");
    assert_eq!(printer.api_key(), None);

    let profiles = loaded.profiles.expect("valid example profile config");
    assert!(!profiles.qidi_studio_roots().is_empty());
    assert!(!profiles.orca_slicer_roots().is_empty());
}

#[test]
fn example_config_runs_profiles_list_from_a_clean_checkout() {
    let output = qidic()
        .args(["profiles", "list", "--config"])
        .arg(repo_path("examples/qidic.toml"))
        .output()
        .expect("run qidic profiles list with example config");

    assert!(
        output.status.success(),
        "example profiles list failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    assert!(output.stdout.is_empty());
}

#[test]
fn documented_config_environment_variable_selects_the_file() {
    let output = qidic()
        .args(["profiles", "list"])
        .env("QIDIC_CONFIG", repo_path("examples/qidic.toml"))
        .output()
        .expect("run qidic profiles list with QIDIC_CONFIG");

    assert!(output.status.success());
    assert!(output.stderr.is_empty());
}

#[test]
fn codex_example_is_valid_mcp_client_configuration() {
    let contents =
        fs::read_to_string(repo_path("examples/codex.toml")).expect("read codex example");
    let table: toml::Table = contents.parse().expect("codex example is valid TOML");
    let server = table
        .get("mcp_servers")
        .and_then(|value| value.get("qidic"))
        .expect("mcp_servers.qidic entry");

    let command = server
        .get("command")
        .and_then(|value| value.as_str())
        .expect("absolute binary path");
    assert!(command.starts_with('/'), "binary path must be absolute");
    assert!(command.ends_with("/qidic"));

    let args: Vec<&str> = server
        .get("args")
        .and_then(|value| value.as_array())
        .expect("args array")
        .iter()
        .map(|value| value.as_str().expect("string arg"))
        .collect();
    assert_eq!(args.len(), 3);
    assert_eq!(args[0], "serve");
    assert_eq!(args[1], "--config");
    assert!(args[2].starts_with('/'), "config path must be absolute");
}

#[test]
fn opencode_example_is_valid_local_mcp_configuration() {
    let contents =
        fs::read_to_string(repo_path("examples/opencode.json")).expect("read opencode example");
    let value: serde_json::Value = serde_json::from_str(&contents).expect("valid JSON");
    let entry = value
        .get("mcp")
        .and_then(|value| value.get("qidic"))
        .expect("mcp.qidic entry");

    assert_eq!(entry["type"], "local");
    assert_eq!(entry["enabled"], true);
    let command: Vec<&str> = entry["command"]
        .as_array()
        .expect("command array")
        .iter()
        .map(|value| value.as_str().expect("string command part"))
        .collect();
    assert_eq!(command.len(), 4);
    assert!(command[0].starts_with('/'));
    assert!(command[0].ends_with("/qidic"));
    assert_eq!(&command[1..3], &["serve", "--config"]);
    assert!(command[3].starts_with('/'));
}

#[test]
fn documentation_matches_the_minimum_rust_version() {
    let manifest = fs::read_to_string(repo_path("Cargo.toml")).expect("read Cargo.toml");
    let rust_version = manifest
        .lines()
        .find_map(|line| line.strip_prefix("rust-version = "))
        .map(|value| value.trim_matches('"'))
        .expect("Cargo.toml declares rust-version");
    let readme = fs::read_to_string(repo_path("README.md")).expect("read README");

    assert!(
        readme.contains(&format!("Rust {rust_version} or newer")),
        "README must document Rust {rust_version} as the minimum"
    );
    assert!(
        !readme.contains("Rust 1.85"),
        "README mentions stale Rust 1.85"
    );
}

#[test]
fn configuration_guidance_does_not_recommend_an_untracked_ignored_name() {
    let example =
        fs::read_to_string(repo_path("examples/qidic.toml")).expect("read example config");
    assert!(example.contains("Copy to config.toml at the repository root (ignored by git)"));
    assert!(!example.contains("Copy to qidic.toml (ignored by git)"));

    let clients = fs::read_to_string(repo_path("docs/clients.md")).expect("read clients doc");
    assert!(clients.contains("preferably outside the checkout"));
    assert!(
        clients.contains(
            "`qidic.toml` is\n   ignored by git at any path except the synthetic example"
        )
    );
    assert!(clients.contains("`qidi-mcp/examples/qidic.toml`"));

    let configuration =
        fs::read_to_string(repo_path("docs/configuration.md")).expect("read configuration doc");
    assert!(configuration.contains("`qidic.toml` is ignored anywhere in the repository"));
    assert!(configuration.contains("`qidi-mcp/examples/qidic.toml`"));

    let gitignore = fs::read_to_string(repo_path("../.gitignore")).expect("read .gitignore");
    assert!(gitignore.lines().any(|line| line == "qidic.toml"));
    assert!(
        gitignore
            .lines()
            .any(|line| line == "!qidi-mcp/examples/qidic.toml")
    );
    assert!(!gitignore.lines().any(|line| line == "/qidic.toml"));
}

#[test]
fn documentation_covers_build_configuration_and_clients() {
    let readme = fs::read_to_string(repo_path("README.md")).expect("read README");
    for needle in [
        "cargo build --locked",
        "cargo test --locked",
        "QIDIC_CONFIG",
        "docs/configuration.md",
        "docs/clients.md",
    ] {
        assert!(readme.contains(needle), "README missing {needle:?}");
    }

    let config = fs::read_to_string(repo_path("docs/configuration.md")).expect("read config doc");
    for needle in [
        "base_url",
        "api_key",
        "timeout_ms",
        "qidi_studio_roots",
        "orca_slicer_roots",
    ] {
        assert!(
            config.contains(needle),
            "configuration doc missing {needle:?}"
        );
    }

    let clients = fs::read_to_string(repo_path("docs/clients.md")).expect("read clients doc");
    for needle in [
        "~/.codex/config.toml",
        "mcp_servers.qidic",
        "opencode.json",
        "printer_status",
        "profiles_list",
    ] {
        assert!(clients.contains(needle), "clients doc missing {needle:?}");
    }
}

struct TempWorkingDir {
    path: PathBuf,
}

impl TempWorkingDir {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};

        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("qidi-mcp-docs-test-{}-{id}", std::process::id()));
        fs::create_dir_all(&path).expect("create temp working directory");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempWorkingDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn documentation_covers_offline_profile_comparison_contract() {
    let readme = fs::read_to_string(repo_path("README.md")).expect("read README");
    for needle in [
        "profiles compare",
        "profiles_compare",
        "--left-slicer",
        "--left-origin",
        "docs/profile-comparison.md",
        "exits 0",
        "exit 1",
    ] {
        assert!(readme.contains(needle), "README missing {needle:?}");
    }

    let configuration =
        fs::read_to_string(repo_path("docs/configuration.md")).expect("read configuration doc");
    for needle in [
        "profiles compare",
        "profile-comparison.md",
        "comparison output fields",
        "privacy guarantees",
    ] {
        assert!(
            configuration.contains(needle),
            "configuration doc missing {needle:?}"
        );
    }

    let comparison = fs::read_to_string(repo_path("docs/profile-comparison.md"))
        .expect("read profile comparison doc");
    for needle in [
        "## Selector syntax",
        "## Effective-value semantics",
        "## Differences",
        "## Privacy guarantees",
        "## Exit behavior",
        "profiles_compare",
        "--left-slicer",
        "--right-origin",
        "`type`",
        "`name`",
        "`from`",
        "`inherits`",
        "`instantiation`",
        "`setting_id`",
        "`filament_id`",
        "unknown profile selection: hidden base is not selectable",
        "Error [preset]: left preset selection: unknown profile selection",
        "left preset selection: ambiguous profile selection: 2 matching candidates",
        "left preset [qidi_studio process process/example-broken]",
        "infill.pattern: <left> -> <right>",
    ] {
        assert!(
            comparison.contains(needle),
            "profile comparison doc missing {needle:?}"
        );
    }
    for needle in [
        "zero matches is an unknown-selection failure",
        "ambiguous-selection",
        "JSON boolean `false` or a string equal to `false` ignoring ASCII case",
        "`preset instantiation must be a string or boolean`",
        "selector matching only that preset fails with `unknown profile selection`",
        "Nested JSON objects merge recursively",
        "Arrays are atomic and order-preserving",
        "missing, cyclic, ambiguous or malformed parent chain",
        "`left`, `right`, `differences`, `summary`, `diagnostics`",
        "slicer_version",
        "empty_string",
        "empty_array",
        "difference_count",
        "absolute profile paths",
        "A completed comparison exits `0`",
    ] {
        assert_prose_contains(&comparison, "profile comparison doc", needle);
    }

    let mut json_blocks = 0;
    for block in comparison.split("```json\n").skip(1) {
        let Some(json) = block.split("\n```").next() else {
            panic!("unterminated JSON example in profile comparison doc");
        };
        serde_json::from_str::<serde_json::Value>(json)
            .unwrap_or_else(|error| panic!("invalid JSON example in doc: {error}\n{json}"));
        json_blocks += 1;
    }
    assert_eq!(
        json_blocks, 4,
        "expected hidden-base, MCP request, MCP error shape and comparison result JSON examples"
    );
}

#[test]
fn documentation_scopes_profile_diagnostics_and_comparison_error_shapes() {
    let readme = fs::read_to_string(repo_path("README.md")).expect("read README");
    assert_prose_contains(
        &readme,
        "README",
        "`profiles list` writes diagnostics to stderr in text mode and includes them in the JSON listing's `diagnostics` array",
    );
    assert_prose_contains(
        &readme,
        "README",
        "`profiles compare` renders text diagnostics in the same stdout text block after the differences and includes them in the comparison JSON object's `diagnostics` field",
    );
    assert!(
        !readme.contains("Profile\ndiagnostics are written to stderr"),
        "README still contains the unscoped diagnostics sentence"
    );

    let comparison = fs::read_to_string(repo_path("docs/profile-comparison.md"))
        .expect("read profile comparison doc");
    assert_prose_contains(
        &comparison,
        "profile comparison doc",
        "Preset selection and inheritance failures take one of two message shapes",
    );
    assert_prose_contains(
        &comparison,
        "profile comparison doc",
        "Configuration errors, internal errors and the MCP request-shape rejection do not follow either of those two preset message shapes",
    );
    for needle in [
        "`Error [config_read]: could not read configuration file`",
        "`Error [config_read]: configuration file is not valid TOML`",
        "`Error [internal]: <message>`",
        "`invalid comparison request: only left and right preset selectors are accepted`",
        "`ConfigFile::read_root`",
        "`decode_comparison_request`",
    ] {
        assert!(
            comparison.contains(needle),
            "profile comparison doc missing {needle:?}"
        );
    }
    assert!(
        !comparison.contains("src/config.rs:") && !comparison.contains("src/mcp.rs:"),
        "profile comparison doc must cite stable symbols, not source line numbers"
    );
    assert!(
        !comparison.contains("Consumers and documentation-driven tests"),
        "profile comparison doc must state the product contract, not test instructions"
    );
    assert!(
        !comparison.contains("sentinel values placed there"),
        "profile comparison doc must state the privacy guarantee without fixture terminology"
    );
    assert_prose_contains(
        &comparison,
        "profile comparison doc",
        "Excluded top-level metadata, nearby files, symlink targets and configuration content are never emitted",
    );
    assert_prose_contains(
        &comparison,
        "profile comparison doc",
        "diagnostic lines follow the difference lines in that same stdout block, not on stderr",
    );

    let documented_rejection = comparison
        .split("```json\n")
        .skip(1)
        .filter_map(|block| block.split("\n```").next())
        .filter_map(|json| serde_json::from_str::<serde_json::Value>(json).ok())
        .find(|value| value.get("kind").is_some())
        .expect("documented MCP rejection JSON example");
    // Classification requirement: the MCP request-shape rejection is identified
    // by its message, not by the `preset` kind or the two preset message shapes.
    // The documented example must remain byte-for-byte equal to the decoded
    // error envelope.
    let decoded = qidi_mcp::mcp::decode_comparison_request(
        &serde_json::json!({"left": {"slicer": "qidi_studio", "kind": "process", "id": "process/example-left"}, "right": {"slicer": "orca_slicer", "kind": "process", "id": "process/example-right"}, "root": "/synthetic/override"}),
    )
    .expect_err("unknown request field must be rejected before file access");
    assert_eq!(decoded.kind(), "preset");
    assert_eq!(
        serde_json::to_value(&decoded).expect("serialize error"),
        documented_rejection
    );

    let dir = TempWorkingDir::new();
    let synthetic_home = dir.path().join("synthetic-home");
    let synthetic_xdg = dir.path().join("synthetic-xdg-config");
    fs::create_dir_all(&synthetic_home).expect("create synthetic home");
    fs::create_dir_all(&synthetic_xdg).expect("create synthetic xdg config");

    let missing = dir.path().join("synthetic-missing.toml");
    let output = qidic()
        .args(["profiles", "compare", "--config"])
        .arg(&missing)
        .args(["--left-slicer", "qidi_studio", "--left-kind", "process"])
        .args(["--left-origin", "user", "--left-id", "process/example-left"])
        .args(["--right-slicer", "orca_slicer", "--right-kind", "process"])
        .args([
            "--right-origin",
            "user",
            "--right-id",
            "process/example-right",
        ])
        .env("HOME", &synthetic_home)
        .env("XDG_CONFIG_HOME", &synthetic_xdg)
        .env_remove("QIDIC_CONFIG")
        .output()
        .expect("run comparison with missing configuration");
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(
        String::from_utf8(output.stderr).expect("UTF-8 error output"),
        "Error [config_read]: could not read configuration file\n"
    );

    let malformed = dir.path().join("synthetic-malformed.toml");
    fs::write(&malformed, "[profiles\nbroken = \n").expect("write malformed synthetic config");
    let output = qidic()
        .args(["profiles", "compare", "--config"])
        .arg(&malformed)
        .args(["--left-slicer", "qidi_studio", "--left-kind", "process"])
        .args(["--left-origin", "user", "--left-id", "process/example-left"])
        .args(["--right-slicer", "orca_slicer", "--right-kind", "process"])
        .args([
            "--right-origin",
            "user",
            "--right-id",
            "process/example-right",
        ])
        .env("HOME", &synthetic_home)
        .env("XDG_CONFIG_HOME", &synthetic_xdg)
        .env_remove("QIDIC_CONFIG")
        .output()
        .expect("run comparison with malformed configuration");
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(
        String::from_utf8(output.stderr).expect("UTF-8 error output"),
        "Error [config_read]: configuration file is not valid TOML\n"
    );
}

#[test]
fn documented_profile_comparison_example_is_synthetic_and_matches_contract() {
    let dir = TempWorkingDir::new();
    let qidi_root = dir.path().join("synthetic-qidi-user");
    let orca_root = dir.path().join("synthetic-orca-user");
    let home = dir.path().join("synthetic-home");
    let xdg_config_home = dir.path().join("synthetic-xdg-config");
    for root in [&qidi_root, &orca_root, &home, &xdg_config_home] {
        fs::create_dir_all(root).expect("create synthetic directory");
    }

    let write_json = |path: PathBuf, value: serde_json::Value| {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create synthetic fixture directory");
        }
        fs::write(path, value.to_string()).expect("write synthetic fixture");
    };
    write_json(
        qidi_root.join("process/example-left.json"),
        serde_json::json!({
            "type": "process",
            "name": "Example Left",
            "from": "User",
            "instantiation": "true",
            "layer_height": 0.2,
            "infill": { "pattern": "grid" },
            "tags": ["a", "b"],
            "brim_width": 3
        }),
    );
    write_json(
        orca_root.join("process/example-right.json"),
        serde_json::json!({
            "type": "process",
            "name": "Example Right",
            "from": "User",
            "instantiation": "true",
            "layer_height": 0.28,
            "infill": { "pattern": "gyroid" },
            "tags": ["b", "a"],
            "brim_width": null
        }),
    );
    write_json(
        qidi_root.join("process/example-hidden-base.json"),
        serde_json::json!({
            "type": "process",
            "name": "Example Hidden Base",
            "from": "User",
            "instantiation": "false",
            "layer_height": 0.2
        }),
    );
    write_json(
        qidi_root.join("process/example-hidden-boolean.json"),
        serde_json::json!({
            "type": "process",
            "name": "Example Hidden Boolean",
            "from": "User",
            "instantiation": false,
            "layer_height": 0.2
        }),
    );
    write_json(
        qidi_root.join("process/example-broken.json"),
        serde_json::json!({
            "type": "process",
            "name": "Example Broken",
            "from": "User",
            "inherits": "Missing Synthetic Parent",
            "instantiation": "true",
            "layer_height": 0.2
        }),
    );

    let config_path = dir.path().join("config.toml");
    fs::write(
        &config_path,
        format!(
            "[printer]\nbase_url = \"not-a-valid-printer-url\"\ntimeout_ms = 0\n\n[profiles]\nqidi_studio_roots = [\"{}\"]\norca_slicer_roots = [\"{}\"]\n",
            qidi_root.display(),
            orca_root.display()
        ),
    )
    .expect("write synthetic configuration");

    let documentation = fs::read_to_string(repo_path("docs/profile-comparison.md"))
        .expect("read profile comparison doc");
    let documented_text = documented_comparison_text(&documentation);
    let documented_json = documented_comparison_json(&documentation);

    let compare = |left_id: &str, extra: &[&str]| {
        let mut command = qidic();
        command
            .args(["profiles", "compare", "--config"])
            .arg(&config_path)
            .args(["--left-slicer", "qidi_studio"])
            .args(["--left-kind", "process", "--left-origin", "user"])
            .args(["--left-id", left_id])
            .args(["--right-slicer", "orca_slicer"])
            .args(["--right-kind", "process", "--right-origin", "user"])
            .args(["--right-id", "process/example-right"])
            .args(extra)
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", &xdg_config_home)
            .env_remove("QIDIC_CONFIG");
        command.output().expect("run documented profile comparison")
    };

    let text = compare("process/example-left", &[]);
    assert_eq!(text.status.code(), Some(0));
    assert!(text.stderr.is_empty());
    let actual_text = String::from_utf8(text.stdout).expect("UTF-8 text output");
    assert_eq!(
        actual_text,
        format!("{documented_text}\n"),
        "CLI text output diverged from docs/profile-comparison.md"
    );

    let json_output = compare("process/example-left", &["--json"]);
    assert_eq!(json_output.status.code(), Some(0));
    assert!(json_output.stderr.is_empty());
    let value: serde_json::Value =
        serde_json::from_slice(&json_output.stdout).expect("comparison JSON");
    assert_eq!(
        value, documented_json,
        "CLI JSON output diverged from docs/profile-comparison.md"
    );

    let unknown = compare("process/missing", &["--json"]);
    assert_eq!(unknown.status.code(), Some(1));
    assert!(unknown.stdout.is_empty());
    let stderr = String::from_utf8(unknown.stderr).expect("UTF-8 error output");
    assert_eq!(
        stderr,
        "Error [preset]: left preset selection: unknown profile selection\n"
    );
    assert!(
        !stderr.contains(&dir.path().display().to_string()),
        "{stderr}"
    );

    for hidden_id in [
        "process/example-hidden-base",
        "process/example-hidden-boolean",
    ] {
        let hidden = compare(hidden_id, &["--json"]);
        assert_eq!(hidden.status.code(), Some(1), "{hidden_id}");
        assert!(hidden.stdout.is_empty(), "{hidden_id}");
        let stderr = String::from_utf8(hidden.stderr).expect("UTF-8 error output");
        assert_eq!(
            stderr,
            "Error [preset]: left preset selection: unknown profile selection: hidden base is not selectable\n",
            "{hidden_id}"
        );
        assert!(
            !stderr.contains(&dir.path().display().to_string()),
            "{stderr}"
        );
    }

    let broken = compare("process/example-broken", &["--json"]);
    assert_eq!(broken.status.code(), Some(1));
    assert!(broken.stdout.is_empty());
    let stderr = String::from_utf8(broken.stderr).expect("UTF-8 error output");
    assert!(
        stderr.starts_with(
            "Error [preset]: left preset [qidi_studio process process/example-broken]: "
        ),
        "{stderr}"
    );
    assert!(stderr.contains("missing parent"), "{stderr}");
    assert!(!stderr.contains("user"), "{stderr}");
    assert!(
        !stderr.contains(&dir.path().display().to_string()),
        "{stderr}"
    );
}

#[test]
fn documented_malformed_instantiation_preset_is_excluded_from_selection() {
    let dir = TempWorkingDir::new();
    let qidi_root = dir.path().join("synthetic-qidi-user");
    let orca_root = dir.path().join("synthetic-orca-user");
    let home = dir.path().join("synthetic-home");
    let xdg_config_home = dir.path().join("synthetic-xdg-config");
    for root in [&qidi_root, &orca_root, &home, &xdg_config_home] {
        fs::create_dir_all(root).expect("create synthetic directory");
    }

    let write_json = |path: PathBuf, value: serde_json::Value| {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create synthetic fixture directory");
        }
        fs::write(path, value.to_string()).expect("write synthetic fixture");
    };
    write_json(
        qidi_root.join("process/example-malformed.json"),
        serde_json::json!({
            "type": "process",
            "name": "Example Malformed",
            "from": "User",
            "instantiation": 7,
            "layer_height": 0.2
        }),
    );
    write_json(
        orca_root.join("process/example-right.json"),
        serde_json::json!({
            "type": "process",
            "name": "Example Right",
            "from": "User",
            "instantiation": "true",
            "layer_height": 0.28
        }),
    );

    let config_path = dir.path().join("config.toml");
    fs::write(
        &config_path,
        format!(
            "[profiles]\nqidi_studio_roots = [\"{}\"]\norca_slicer_roots = [\"{}\"]\n",
            qidi_root.display(),
            orca_root.display()
        ),
    )
    .expect("write synthetic configuration");

    let listing = qidic()
        .args(["profiles", "list", "--json", "--config"])
        .arg(&config_path)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &xdg_config_home)
        .env_remove("QIDIC_CONFIG")
        .output()
        .expect("run documented profile listing");
    assert_eq!(listing.status.code(), Some(0));
    let listing_stdout = String::from_utf8(listing.stdout.clone()).expect("UTF-8 listing output");
    assert!(
        !listing_stdout.contains(&dir.path().display().to_string()),
        "{listing_stdout}"
    );
    let listing_json: serde_json::Value =
        serde_json::from_str(&listing_stdout).expect("listing JSON");
    let presets = listing_json["presets"]
        .as_array()
        .expect("listing presets array");
    assert!(
        presets
            .iter()
            .all(|preset| preset["id"] != "process/example-malformed"),
        "{listing_stdout}"
    );
    assert!(
        presets
            .iter()
            .any(|preset| preset["id"] == "process/example-right"),
        "{listing_stdout}"
    );
    let diagnostics = listing_json["diagnostics"]
        .as_array()
        .expect("listing diagnostics array");
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic["id"] == "process/example-malformed"
                && diagnostic["message"] == "preset instantiation must be a string or boolean"
        }),
        "{listing_stdout}"
    );

    let output = qidic()
        .args(["profiles", "compare", "--config"])
        .arg(&config_path)
        .args(["--left-slicer", "qidi_studio", "--left-kind", "process"])
        .args([
            "--left-origin",
            "user",
            "--left-id",
            "process/example-malformed",
        ])
        .args(["--right-slicer", "orca_slicer", "--right-kind", "process"])
        .args([
            "--right-origin",
            "user",
            "--right-id",
            "process/example-right",
        ])
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &xdg_config_home)
        .env_remove("QIDIC_CONFIG")
        .output()
        .expect("run documented malformed-instantiation comparison");
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).expect("UTF-8 error output");
    assert_eq!(
        stderr,
        "Error [preset]: left preset selection: unknown profile selection\n"
    );
    assert!(
        !stderr.contains(&dir.path().display().to_string()),
        "{stderr}"
    );
}

#[test]
fn empty_config_environment_variable_falls_back_to_current_directory() {
    let dir = TempWorkingDir::new();
    fs::write(
        dir.path().join("qidic.toml"),
        "[profiles]\nqidi_studio_roots = [\"/nonexistent/qidi-profiles\"]\norca_slicer_roots = [\"/nonexistent/orca-profiles\"]\n",
    )
    .expect("write qidic.toml");

    let output = qidic()
        .args(["profiles", "list"])
        .env("QIDIC_CONFIG", "")
        .current_dir(dir.path())
        .output()
        .expect("run qidic profiles list with empty QIDIC_CONFIG");

    assert!(
        output.status.success(),
        "empty QIDIC_CONFIG should fall back to ./qidic.toml: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    assert!(output.stdout.is_empty());
}
