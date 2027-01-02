//! End-to-end CLI checks for configuration loading and logging.

use std::fs;
use std::io::Write;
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

fn command(args: &[&str]) -> Command {
    let mut command = Command::new(BINARY);
    command
        .args(args)
        .env_remove("GHOSTLINK_CONFIG")
        .env_remove("GHOSTLINK_STATE_DIR")
        .env_remove("STATE_DIRECTORY")
        .env_remove("XDG_STATE_HOME")
        .env_remove("CREDENTIALS_DIRECTORY")
        .env_remove("TELEGRAM_BOT_TOKEN")
        .env_remove("OPENCODE_PASSWORD")
        .env_remove("RUST_LOG");
    command
}

fn run_cli(args: &[&str]) -> Output {
    command(args).output().expect("run ghost-linkd")
}

#[test]
fn help_documents_config_state_dir_and_check_flag() {
    let output = run_cli(&["--help"]);
    assert!(output.status.success());

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("--config"), "{stdout}");
    assert!(stdout.contains("--state-dir"), "{stdout}");
    assert!(stdout.contains("--check-config"), "{stdout}");
    assert!(stdout.contains("GHOSTLINK_CONFIG"), "{stdout}");
    assert!(stdout.contains("GHOSTLINK_STATE_DIR"), "{stdout}");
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

#[test]
fn check_config_is_side_effect_free_with_state_dir_option() {
    let project_dir = tempdir().expect("create project tempdir");
    let (_config_dir, config_path) = write_config(project_dir.path(), "http://127.0.0.1:4096");
    let state_parent = tempdir().expect("create state parent tempdir");
    let state_dir = state_parent.path().join("should-not-exist");

    let output = run_cli(&[
        "--config",
        config_path.to_str().expect("config path is UTF-8"),
        "--state-dir",
        state_dir.to_str().expect("state dir path is UTF-8"),
        "--check-config",
    ]);

    assert!(output.status.success());
    assert!(
        !state_dir.exists(),
        "--check-config must not create the state directory"
    );
}

#[test]
fn check_config_bridge_section_validates_safely_and_is_side_effect_free() {
    let project_dir = tempdir().expect("create project tempdir");
    let (config_dir, config_path) = write_config(project_dir.path(), "http://127.0.0.1:4096");
    let state_dir = config_dir.path().join("state-should-not-exist");
    let bridge = "\n[bridge]\nmirror_poll_ms = 2500\nmax_concurrent_mirrors = 7\ninstance_label = \"OwnerDesk\"\n";
    fs::OpenOptions::new()
        .append(true)
        .open(&config_path)
        .expect("open config")
        .write_all(bridge.as_bytes())
        .expect("append bridge");
    let output = run_cli(&[
        "--config",
        config_path.to_str().expect("config path is UTF-8"),
        "--state-dir",
        state_dir.to_str().expect("state path is UTF-8"),
        "--check-config",
    ]);
    assert!(output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("mirror_poll_ms=2500"), "{stderr}");
    assert!(stderr.contains("max_concurrent_mirrors=7"), "{stderr}");
    assert!(stderr.contains("instance_label=OwnerDesk"), "{stderr}");
    assert!(!state_dir.exists());

    let secret_label = "NOT A SAFE LABEL SECRET123";
    let base = fs::read_to_string(&config_path)
        .expect("read config")
        .lines()
        .filter(|line| !line.starts_with("instance_label"))
        .collect::<Vec<_>>()
        .join("\n");
    let invalid_config = format!("{base}\ninstance_label = \"{secret_label}\"\n");
    fs::write(&config_path, invalid_config).expect("write invalid config");
    let output = run_cli(&[
        "--config",
        config_path.to_str().expect("config path is UTF-8"),
        "--state-dir",
        state_dir.to_str().expect("state path is UTF-8"),
        "--check-config",
    ]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("bridge.instance_label"), "{stderr}");
    assert!(!stderr.contains(secret_label), "{stderr}");
    assert!(!state_dir.exists());
}

#[test]
fn non_check_run_creates_state_dir_and_fails_cleanly_without_token() {
    let project_dir = tempdir().expect("create project tempdir");
    let (_config_dir, config_path) = write_config(project_dir.path(), "http://127.0.0.1:4096");
    let state_parent = tempdir().expect("create state parent tempdir");
    let state_dir = state_parent.path().join("state");

    let output = run_cli(&[
        "--config",
        config_path.to_str().expect("config path is UTF-8"),
        "--state-dir",
        state_dir.to_str().expect("state dir path is UTF-8"),
    ]);

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("daemon stopped with error"), "{stderr}");
    assert!(stderr.contains("TELEGRAM_BOT_TOKEN"), "{stderr}");
    assert!(stderr.contains("not set or empty"), "{stderr}");
    assert!(!stderr.contains("test-token"), "{stderr}");

    assert!(state_dir.is_dir(), "state directory should be created");
    assert!(state_dir.join("ghost-link.db").is_file());
    assert!(state_dir.join("ghost-link.lock").is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&state_dir)
            .expect("stat state directory")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700);
    }
}

#[test]
fn second_instance_exits_cleanly_when_lock_is_held() {
    let project_dir = tempdir().expect("create project tempdir");
    let (_config_dir, config_path) = write_config(project_dir.path(), "http://127.0.0.1:4096");
    let state_parent = tempdir().expect("create state parent tempdir");
    let state_dir = state_parent.path().join("state");
    fs::create_dir(&state_dir).expect("create state dir");
    let lock_path = state_dir.join("ghost-link.lock");
    let lock_file = fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .expect("open lock file");
    fs4::FileExt::try_lock(&lock_file).expect("hold instance lock");

    let output = run_cli(&[
        "--config",
        config_path.to_str().expect("config path is UTF-8"),
        "--state-dir",
        state_dir.to_str().expect("state dir path is UTF-8"),
    ]);

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("another ghost-linkd instance is already running"),
        "{stderr}"
    );
    assert!(
        !state_dir.join("ghost-link.db").exists(),
        "second instance must stop before opening the database"
    );
}

#[test]
fn state_dir_env_fallback_is_used_without_flag() {
    let project_dir = tempdir().expect("create project tempdir");
    let (_config_dir, config_path) = write_config(project_dir.path(), "http://127.0.0.1:4096");
    let state_parent = tempdir().expect("create state parent tempdir");
    let state_dir = state_parent.path().join("env-state");

    let output = command(&[
        "--config",
        config_path.to_str().expect("config path is UTF-8"),
    ])
    .env("GHOSTLINK_STATE_DIR", &state_dir)
    .output()
    .expect("run ghost-linkd");

    assert!(!output.status.success());
    assert!(
        state_dir.is_dir(),
        "GHOSTLINK_STATE_DIR state directory should be created"
    );
    assert!(state_dir.join("ghost-link.db").is_file());
    assert!(state_dir.join("ghost-link.lock").is_file());
}

#[test]
fn non_check_run_fails_cleanly_without_opencode_password() {
    let project_dir = tempdir().expect("create project tempdir");
    let (_config_dir, config_path) = write_config(project_dir.path(), "http://127.0.0.1:4096");
    let state_parent = tempdir().expect("create state parent tempdir");
    let state_dir = state_parent.path().join("state");

    let output = command(&[
        "--config",
        config_path.to_str().expect("config path is UTF-8"),
        "--state-dir",
        state_dir.to_str().expect("state dir path is UTF-8"),
    ])
    .env("TELEGRAM_BOT_TOKEN", "test-token")
    .output()
    .expect("run ghost-linkd");

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("daemon stopped with error"), "{stderr}");
    assert!(stderr.contains("OPENCODE_PASSWORD"), "{stderr}");
    assert!(stderr.contains("not set or empty"), "{stderr}");
    assert!(!stderr.contains("test-token"), "{stderr}");

    assert!(state_dir.is_dir(), "state directory should be created");
    assert!(state_dir.join("ghost-link.db").is_file());
    assert!(state_dir.join("ghost-link.lock").is_file());
}

#[test]
fn check_config_validates_voice_model_and_logs_only_enabled_state() {
    let project_dir = tempdir().expect("create project tempdir");
    let project = project_dir.path().display().to_string();
    let config_dir = tempdir().expect("create config tempdir");
    let config_path = config_dir.path().join("ghost-link.toml");
    let valid = format!(
        r#"
[telegram]
allowed_user_ids = [123456789]

[opencode]
url = "http://127.0.0.1:4096"

[projects]
ghostlink = "{project}"

[voice]
transcription_model = "opencode-go/mimo-v2.6-flash"
"#
    );
    fs::write(&config_path, valid).expect("write valid voice config");
    let output = run_cli(&[
        "--config",
        config_path.to_str().expect("config path is UTF-8"),
        "--check-config",
    ]);
    assert!(output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("voice_enabled=true"), "{stderr}");
    assert!(!stderr.contains("mimo-v2.6-flash"), "{stderr}");
    assert!(!stderr.contains("opencode-go"), "{stderr}");
    assert!(!stderr.contains(&project), "{stderr}");

    let invalid = format!(
        r#"
[telegram]
allowed_user_ids = [123456789]

[opencode]
url = "http://127.0.0.1:4096"

[projects]
ghostlink = "{project}"

[voice]
transcription_model = "provider/model#variant"
"#
    );
    fs::write(&config_path, invalid).expect("write invalid voice config");
    let output = run_cli(&[
        "--config",
        config_path.to_str().expect("config path is UTF-8"),
        "--check-config",
    ]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("failed to load configuration"), "{stderr}");
    assert!(stderr.contains("voice.transcription_model"), "{stderr}");
    assert!(!stderr.contains("provider/model#variant"), "{stderr}");
}

#[test]
fn check_config_validates_rate_limits_and_logs_safe_summary() {
    let project_dir = tempdir().expect("create project tempdir");
    let project = project_dir.path().display().to_string();
    let config_dir = tempdir().expect("create config tempdir");
    let config_path = config_dir.path().join("ghost-link.toml");
    let valid = format!(
        r#"
[telegram]
allowed_user_ids = [123456789]

[opencode]
url = "http://127.0.0.1:4096"

[projects]
ghostlink = "{project}"

[rate_limits]
enabled = false
message_capacity = 7
message_refill_per_min = 8
callback_capacity = 9
callback_refill_per_min = 10
emergency_capacity = 11
emergency_refill_per_min = 12
"#
    );
    fs::write(&config_path, valid).expect("write valid rate-limit config");
    let output = run_cli(&[
        "--config",
        config_path.to_str().expect("config path is UTF-8"),
        "--check-config",
    ]);
    assert!(output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("configuration loaded"), "{stderr}");
    assert!(stderr.contains("rate_limits_enabled=false"), "{stderr}");
    assert!(stderr.contains("rate_limit_message_capacity=7"), "{stderr}");
    assert!(
        stderr.contains("rate_limit_message_refill_per_min=8"),
        "{stderr}"
    );
    assert!(
        stderr.contains("rate_limit_callback_capacity=9"),
        "{stderr}"
    );
    assert!(
        stderr.contains("rate_limit_callback_refill_per_min=10"),
        "{stderr}"
    );
    assert!(
        stderr.contains("rate_limit_emergency_capacity=11"),
        "{stderr}"
    );
    assert!(
        stderr.contains("rate_limit_emergency_refill_per_min=12"),
        "{stderr}"
    );
    assert!(!stderr.contains(&project), "{stderr}");
    assert!(!stderr.contains("123456789"), "{stderr}");

    let invalid = format!(
        r#"
[telegram]
allowed_user_ids = [123456789]

[opencode]
url = "http://127.0.0.1:4096"

[projects]
ghostlink = "{project}"

[rate_limits]
message_capacity = 1001
"#
    );
    fs::write(&config_path, invalid).expect("write invalid rate-limit config");
    let output = run_cli(&[
        "--config",
        config_path.to_str().expect("config path is UTF-8"),
        "--check-config",
    ]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("failed to load configuration"), "{stderr}");
    assert!(stderr.contains("rate_limits.message_capacity"), "{stderr}");
    assert!(stderr.contains("between 1 and 1000"), "{stderr}");
    assert!(!stderr.contains("1001"), "{stderr}");
    assert!(!stderr.contains(&project), "{stderr}");

    let unknown = format!(
        r#"
[telegram]
allowed_user_ids = [123456789]

[opencode]
url = "http://127.0.0.1:4096"

[projects]
ghostlink = "{project}"

[rate_limits]
unknown_rate_limit = "SECRET_UNKNOWN_RATE_VALUE"
"#
    );
    fs::write(&config_path, unknown).expect("write unknown rate-limit config");
    let output = run_cli(&[
        "--config",
        config_path.to_str().expect("config path is UTF-8"),
        "--check-config",
    ]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("failed to load configuration"), "{stderr}");
    assert!(stderr.contains("unknown field"), "{stderr}");
    assert!(!stderr.contains("SECRET_UNKNOWN_RATE_VALUE"), "{stderr}");
    assert!(!stderr.contains("unknown_rate_limit"), "{stderr}");
    assert!(!stderr.contains(&project), "{stderr}");
}
