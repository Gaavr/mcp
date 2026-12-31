use std::process::Command;

fn qidic() -> Command {
    Command::new(env!("CARGO_BIN_EXE_qidic"))
}

#[test]
fn help_output_lists_qidic_usage() {
    let output = qidic().arg("--help").output().expect("run qidic --help");
    assert!(output.status.success());
    assert!(output.stderr.is_empty());

    let stdout = String::from_utf8(output.stdout).expect("utf-8 help output");
    assert!(stdout.contains("Usage: qidic"));
    assert!(stdout.contains("Read-only QIDI printer status and local profile inspection"));
}

#[test]
fn version_output_matches_package_version() {
    let output = qidic()
        .arg("--version")
        .output()
        .expect("run qidic --version");
    assert!(output.status.success());
    assert!(output.stderr.is_empty());

    let stdout = String::from_utf8(output.stdout).expect("utf-8 version output");
    assert_eq!(
        stdout.trim(),
        format!("qidic {}", env!("CARGO_PKG_VERSION"))
    );
}
