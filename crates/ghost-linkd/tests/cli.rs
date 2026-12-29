//! End-to-end CLI checks for configuration loading and logging.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use tempfile::tempdir;

const BINARY: &str = env!("CARGO_BIN_EXE_ghost-linkd");

fn write_config(project_path: &Path, url: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempdir().expect("create tempdir");
    let config_path = dir.path().join("ghost-link.toml");
    let project = project_path
        .to_str()
        .expect("temporary directory path must be UTF-8");
    let contents = format!(
        r#"
[telegram]
allowed_user_ids = [123456789]

[opencode]
url = "{url}"

[projects]
ghostlink = "{project}"
"#
    );
    fs::write(&config_path, contents).expect("write config file");
    (dir, config_path)
}

fn run_cli(args: &[&str]) -> Output {
    Command::new(BINARY)
        .args(args)
        .env_remove("GHOSTLINK_CONFIG")
        .env_remove("RUST_LOG")
        .output()
        .expect("run ghost-linkd")
}

#[test]
fn help_documents_config_and_check_flag() {
    let output = run_cli(&["--help"]);
    assert!(output.status.success());

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("--config"), "{stdout}");
    assert!(stdout.contains("--check-config"), "{stdout}");
    assert!(stdout.contains("GHOSTLINK_CONFIG"), "{stdout}");
}

#[test]
fn check_config_accepts_valid_file_and_logs_safe_summary() {
    let project_dir = tempdir().expect("create project tempdir");
    let project_text = project_dir.path().display().to_string();
    let (_config_dir, config_path) = write_config(project_dir.path(), "http://127.0.0.1:4096");

    let output = run_cli(&[
        "--config",
        config_path.to_str().expect("config path is UTF-8"),
        "--check-config",
    ]);

    assert!(output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("configuration loaded"), "{stderr}");
    assert!(stderr.contains("configuration is valid"), "{stderr}");
    assert!(stderr.contains("allowed_users=1"), "{stderr}");
    assert!(stderr.contains("projects=1"), "{stderr}");
    assert!(stderr.contains("backend_host=127.0.0.1"), "{stderr}");
    assert!(!stderr.contains(&project_text), "{stderr}");
    assert!(!stderr.contains("123456789"), "{stderr}");
    assert!(!stderr.contains("http://"), "{stderr}");
    assert!(!stderr.contains('\u{1b}'), "{stderr}");
}

#[test]
fn check_config_rejects_validation_error_without_leaking_paths() {
    let dir = tempdir().expect("create tempdir");
    let missing_project = dir.path().join("missing-project");
    let missing_text = missing_project.display().to_string();
    let config_path = dir.path().join("ghost-link.toml");
    let contents = format!(
        r#"
[telegram]
allowed_user_ids = [123456789]

[opencode]
url = "http://127.0.0.1:4096"

[projects]
ghostlink = "{missing_text}"
"#
    );
    fs::write(&config_path, contents).expect("write config file");

    let output = run_cli(&[
        "--config",
        config_path.to_str().expect("config path is UTF-8"),
        "--check-config",
    ]);

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("failed to load configuration"), "{stderr}");
    assert!(stderr.contains("existing directory"), "{stderr}");
    assert!(!stderr.contains(&missing_text), "{stderr}");
}

#[test]
fn check_config_rejects_url_credentials_without_leaking_them() {
    let project_dir = tempdir().expect("create project tempdir");
    let (_config_dir, config_path) = write_config(
        project_dir.path(),
        "http://operator:not-a-real-password@127.0.0.1:4096",
    );

    let output = run_cli(&[
        "--config",
        config_path.to_str().expect("config path is UTF-8"),
        "--check-config",
    ]);

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("failed to load configuration"), "{stderr}");
    assert!(stderr.contains("credentials"), "{stderr}");
    assert!(!stderr.contains("not-a-real-password"), "{stderr}");
    assert!(!stderr.contains("operator:"), "{stderr}");
    assert!(!stderr.contains("http://"), "{stderr}");
}
