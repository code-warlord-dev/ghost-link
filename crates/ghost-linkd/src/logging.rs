//! Structured logging setup and safe configuration summaries.
//!
//! Production logs record identifiers, statuses, and counts only. They never
//! include message text, prompts, tool output, tokens, project paths,
//! allowlist IDs, or raw URLs with credentials. `RUST_LOG` enables debug
//! verbosity explicitly; even at debug level, secrets and message content
//! must never be logged.

use std::io;

use tracing_subscriber::EnvFilter;

use crate::config::Config;

/// Default log filter when `RUST_LOG` is unset or invalid.
const DEFAULT_LOG_FILTER: &str = "info";

/// Initializes the global `tracing` subscriber.
///
/// Logs are written to stderr without ANSI escapes so they stay readable in
/// journals and service logs. The filter comes from `RUST_LOG` when valid and
/// falls back to `info` otherwise.
///
/// # Errors
///
/// Returns an error if a global subscriber was already installed or the
/// subscriber cannot be initialized.
pub fn init_logging() -> Result<(), Box<dyn std::error::Error>> {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_LOG_FILTER));
    tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .with_ansi(false)
        .with_env_filter(filter)
        .try_init()
        .map_err(io::Error::other)?;
    Ok(())
}

/// Logs a safe summary of the validated configuration.
///
/// The summary includes counts, the normalized backend host and port, and
/// timeout values. It intentionally omits allowlist IDs, project names and
/// paths, and the full backend URL.
pub fn log_loaded_config(config: &Config) {
    let backend_host = config.opencode.url.host_str().unwrap_or("unknown");
    let backend_port = config.opencode.url.port_or_known_default().unwrap_or(0);

    tracing::info!(
        allowed_users = config.telegram.allowed_user_ids.len(),
        projects = config.projects.len(),
        backend_host = %backend_host,
        backend_port,
        http_request_secs = config.timeouts.http_request_secs,
        confirmation_ttl_secs = config.timeouts.confirmation_ttl_secs,
        stale_message_secs = config.timeouts.stale_message_secs,
        rate_limits_enabled = config.rate_limits.enabled,
        rate_limit_message_capacity = config.rate_limits.message_capacity,
        rate_limit_message_refill_per_min = config.rate_limits.message_refill_per_min,
        rate_limit_callback_capacity = config.rate_limits.callback_capacity,
        rate_limit_callback_refill_per_min = config.rate_limits.callback_refill_per_min,
        rate_limit_emergency_capacity = config.rate_limits.emergency_capacity,
        rate_limit_emergency_refill_per_min = config.rate_limits.emergency_refill_per_min,
        voice_enabled = config.voice.transcription_model.is_some(),
        mirror_poll_ms = config.bridge.mirror_poll_ms,
        max_concurrent_mirrors = config.bridge.max_concurrent_mirrors,
        instance_label = %config.bridge.instance_label,
        "configuration loaded"
    );
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use ghost_link_core::Redacted;
    use tempfile::tempdir;
    use tracing_subscriber::fmt::MakeWriter;

    use super::*;

    #[derive(Clone, Default)]
    struct SharedBuffer(Arc<Mutex<Vec<u8>>>);

    impl SharedBuffer {
        fn contents(&self) -> String {
            let bytes = self.0.lock().expect("shared buffer lock poisoned").clone();
            String::from_utf8(bytes).expect("log output must be UTF-8")
        }
    }

    struct BufferWriter(Arc<Mutex<Vec<u8>>>);

    impl io::Write for BufferWriter {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            self.0
                .lock()
                .expect("shared buffer lock poisoned")
                .extend_from_slice(buffer);
            Ok(buffer.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for SharedBuffer {
        type Writer = BufferWriter;

        fn make_writer(&'a self) -> Self::Writer {
            BufferWriter(Arc::clone(&self.0))
        }
    }

    fn capture_logs(run: impl FnOnce()) -> String {
        let buffer = SharedBuffer::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(buffer.clone())
            .with_ansi(false)
            .with_max_level(tracing::Level::DEBUG)
            .finish();

        tracing::subscriber::with_default(subscriber, run);
        buffer.contents()
    }

    #[test]
    fn loaded_config_summary_logs_only_safe_fields() {
        let dir = tempdir().expect("create tempdir");
        let project_path = dir.path().display().to_string();
        let input = format!(
            r#"
[telegram]
allowed_user_ids = [987654321]

[opencode]
url = "http://127.0.0.1:4096"

[projects]
ghostlink = "{project_path}"

[timeouts]
http_request_secs = 12
confirmation_ttl_secs = 240
stale_message_secs = 180
"#
        );
        let config = Config::from_toml_str(&input).expect("valid config");

        let output = capture_logs(|| log_loaded_config(&config));

        assert!(output.contains("configuration loaded"), "{output}");
        assert!(output.contains("allowed_users=1"), "{output}");
        assert!(output.contains("projects=1"), "{output}");
        assert!(output.contains("backend_host=127.0.0.1"), "{output}");
        assert!(output.contains("backend_port=4096"), "{output}");
        assert!(output.contains("http_request_secs=12"), "{output}");
        assert!(output.contains("confirmation_ttl_secs=240"), "{output}");
        assert!(output.contains("stale_message_secs=180"), "{output}");
        assert!(output.contains("rate_limits_enabled=true"), "{output}");
        assert!(
            output.contains("rate_limit_message_capacity=20"),
            "{output}"
        );
        assert!(
            output.contains("rate_limit_message_refill_per_min=30"),
            "{output}"
        );
        assert!(
            output.contains("rate_limit_callback_capacity=12"),
            "{output}"
        );
        assert!(
            output.contains("rate_limit_callback_refill_per_min=12"),
            "{output}"
        );
        assert!(
            output.contains("rate_limit_emergency_capacity=5"),
            "{output}"
        );
        assert!(
            output.contains("rate_limit_emergency_refill_per_min=5"),
            "{output}"
        );

        assert!(!output.contains(&project_path), "{output}");
        assert!(!output.contains("ghostlink"), "{output}");
        assert!(!output.contains("987654321"), "{output}");
        assert!(!output.contains("http://"), "{output}");
        assert!(output.contains("voice_enabled=false"), "{output}");
        assert!(output.contains("mirror_poll_ms=1000"), "{output}");
        assert!(output.contains("max_concurrent_mirrors=4"), "{output}");
        assert!(output.contains("instance_label=GhostLink"), "{output}");
    }

    #[test]
    fn loaded_config_summary_logs_custom_bridge_values_safely() {
        let dir = tempdir().expect("create tempdir");
        let project_path = dir.path().display().to_string();
        let input = format!(
            r#"
[telegram]
allowed_user_ids = [987654321]

[opencode]
url = "http://127.0.0.1:4096"

[projects]
ghostlink = "{project_path}"

[bridge]
mirror_poll_ms = 2500
max_concurrent_mirrors = 7
instance_label = "Owner-Desk_1"
"#
        );
        let config = Config::from_toml_str(&input).expect("valid config");
        let output = capture_logs(|| log_loaded_config(&config));
        assert!(output.contains("mirror_poll_ms=2500"), "{output}");
        assert!(output.contains("max_concurrent_mirrors=7"), "{output}");
        assert!(output.contains("instance_label=Owner-Desk_1"), "{output}");
        assert!(!output.contains(&project_path), "{output}");
        assert!(!output.contains("987654321"), "{output}");
    }

    #[test]
    fn loaded_config_summary_logs_voice_enabled_without_model_value() {
        let dir = tempdir().expect("create tempdir");
        let project_path = dir.path().display().to_string();
        let input = format!(
            r#"
[telegram]
allowed_user_ids = [987654321]

[opencode]
url = "http://127.0.0.1:4096"

[projects]
ghostlink = "{project_path}"

[voice]
transcription_model = "opencode-go/example-voice-model"
"#
        );
        let config = Config::from_toml_str(&input).expect("valid config");
        let output = capture_logs(|| log_loaded_config(&config));
        assert!(output.contains("voice_enabled=true"), "{output}");
        assert!(!output.contains("example-voice-model"), "{output}");
        assert!(!output.contains("opencode-go"), "{output}");
    }

    #[test]
    fn loaded_config_summary_logs_custom_rate_limits_and_disabled_flag() {
        let dir = tempdir().expect("create tempdir");
        let project_path = dir.path().display().to_string();
        let input = format!(
            r#"
[telegram]
allowed_user_ids = [987654321]

[opencode]
url = "http://127.0.0.1:4096"

[projects]
ghostlink = "{project_path}"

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
        let config = Config::from_toml_str(&input).expect("valid config");
        let output = capture_logs(|| log_loaded_config(&config));
        assert!(output.contains("rate_limits_enabled=false"), "{output}");
        assert!(output.contains("rate_limit_message_capacity=7"), "{output}");
        assert!(
            output.contains("rate_limit_message_refill_per_min=8"),
            "{output}"
        );
        assert!(
            output.contains("rate_limit_callback_capacity=9"),
            "{output}"
        );
        assert!(
            output.contains("rate_limit_callback_refill_per_min=10"),
            "{output}"
        );
        assert!(
            output.contains("rate_limit_emergency_capacity=11"),
            "{output}"
        );
        assert!(
            output.contains("rate_limit_emergency_refill_per_min=12"),
            "{output}"
        );
        assert!(!output.contains(&project_path), "{output}");
        assert!(!output.contains("987654321"), "{output}");
    }

    #[test]
    fn debug_logging_redacts_redacted_values() {
        const FAKE_SECRET: &str = "not-a-real-secret-value";

        let output = capture_logs(|| {
            tracing::debug!(
                secret = ?Redacted::new(FAKE_SECRET),
                "redaction check"
            );
        });

        assert!(output.contains("[REDACTED]"), "{output}");
        assert!(output.contains("redaction check"), "{output}");
        assert!(!output.contains(FAKE_SECRET), "{output}");
    }
}
