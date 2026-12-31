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
